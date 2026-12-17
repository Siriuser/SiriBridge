//! OAuth and OIDC for Sign in with ChatGPT. Only the Rust host can see tokens.
use crate::Result;
use axum::{
    Router,
    extract::RawQuery,
    http::{HeaderMap, StatusCode},
    response::Html,
    routing::get,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header, jwk::JwkSet};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;
use tokio::{
    net::TcpListener,
    sync::oneshot,
    time::{sleep, timeout},
};
use url::Url;
use zeroize::Zeroizing;

#[cfg(test)]
mod tests;

const ISSUER: &str = "https://auth.openai.com";
const AUTHORIZE: &str = "https://auth.openai.com/api/accounts/authorize";
const TOKEN: &str = "https://auth.openai.com/api/accounts/oauth/token";
const REVOKE: &str = "https://auth.openai.com/api/accounts/oauth/revoke";
const KEYS: &str = "https://auth.openai.com/.well-known/jwks.json";
const REGISTER: &str = "dynamic_agent_client";
const RESOURCE: &str = "https://api.openai.com/v1";
const SCOPE: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const KEYCHAIN: &str = "io.github.siriuser.siribridge";
const CREDENTIAL_ERROR: &str = "无法访问 SiriBridge 的登录钥匙串，请解锁 Mac 后重试。";
const IDENTITY_ERROR: &str = "未通过 OpenAI 身份校验，未保存这次登录。";
const TOKEN_ERROR: &str = "登录凭证无效或已过期，请重新授权。";

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn random() -> Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| "安全随机数不可用")?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Credentials {
    pub access: String,
    pub refresh: Option<String>,
    pub scope: String,
    pub expires: u64,
}
impl Credentials {
    pub fn allowed(&self) -> bool {
        self.scope
            .split_ascii_whitespace()
            .any(|s| s == "chatgpt.tokens.use.direct")
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Registration {
    pub id: String,
    pub sub: String,
    pub label: String,
    pub session: Option<Credentials>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Vault {
    pub host: String,
    pub accounts: Vec<Registration>,
    pub active: Option<usize>,
    pub paired: Option<String>,
    pub address: String,
    pub model: String,
    #[serde(default)]
    pub welcomed: bool,
    #[serde(default)]
    pub config: crate::options::Config,
    #[serde(default)]
    pub direct: Option<crate::direct::Config>,
    #[serde(default)]
    pub other: crate::direct::Other,
    #[serde(default)]
    pub ddns: Option<crate::direct::ddns::Config>,
    #[serde(default)]
    pub validated: Option<crate::ValidationStamp>,
}

impl Default for Vault {
    fn default() -> Self {
        Self {
            host: uuid::Uuid::new_v4().urn().to_string(),
            accounts: vec![],
            active: None,
            paired: None,
            address: String::new(),
            model: String::new(),
            welcomed: false,
            config: Default::default(),
            direct: None,
            ddns: None,
            other: Default::default(),
            validated: None,
        }
    }
}

impl Vault {
    pub fn current(&self) -> Option<&Registration> {
        self.active.and_then(|i| self.accounts.get(i))
    }
    pub fn credentials(&self) -> Option<&Credentials> {
        self.current()?.session.as_ref()
    }
    // Reserialize legacy 0.3.0 network data once to drop obsolete DNS
    // credentials. Keep the issued certificate, ACME account and paired devices.
    pub(crate) fn decode(bytes: &[u8]) -> Result<(Self, bool)> {
        let data: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|_| CREDENTIAL_ERROR)?;
        let upgraded = data.pointer("/direct/record").is_some()
            || data.pointer("/direct/form/secret").is_some();
        let vault = serde_json::from_value(data).map_err(|_| CREDENTIAL_ERROR)?;
        Ok((vault, upgraded))
    }
    pub fn load() -> Result<Self> {
        match security_framework::passwords::get_generic_password(KEYCHAIN, "private-state-v1") {
            Ok(bytes) => {
                let bytes = Zeroizing::new(bytes);
                let (vault, upgraded) = Self::decode(&bytes)?;
                if upgraded {
                    vault.save()?;
                }
                Ok(vault)
            }
            Err(err) if err.code() == -25300 => Ok(Self::default()),
            Err(_) => Err(CREDENTIAL_ERROR.into()),
        }
    }
    pub fn save(&self) -> Result<()> {
        let bytes = Zeroizing::new(serde_json::to_vec(self).map_err(|_| CREDENTIAL_ERROR)?);
        #[cfg(not(test))]
        security_framework::passwords::set_generic_password(KEYCHAIN, "private-state-v1", &bytes)
            .map_err(|_| CREDENTIAL_ERROR)?;
        #[cfg(test)]
        let _ = (KEYCHAIN, bytes);
        Ok(())
    }
    pub fn install(&mut self, registration: Registration) -> Result<()> {
        let index = self
            .accounts
            .iter()
            .position(|r| r.id == registration.id)
            .unwrap_or(self.accounts.len());
        let changed = self.active != Some(index);
        if let Some(old) = self.accounts.get_mut(index) {
            if old.sub != registration.sub {
                return Err(IDENTITY_ERROR.into());
            }
            *old = registration;
        } else {
            self.accounts.push(registration);
        }
        if changed {
            self.forget_devices();
            self.model.clear();
            self.welcomed = false;
        }
        self.validated = None;
        self.active = Some(index);
        Ok(())
    }

    // The caller holds the session lock through rotation, including the Keychain write.
    pub async fn access(&mut self, http: &Client) -> Result<String> {
        let reg = self.current().ok_or(TOKEN_ERROR)?;
        let session = reg.session.as_ref().ok_or(TOKEN_ERROR)?;
        if !session.allowed() {
            return Err("请在 ChatGPT 授权页勾选允许使用订阅额度。".into());
        }
        if session.expires > now() + 90 {
            return Ok(session.access.clone());
        }
        let reply = exchange(
            http,
            &[
                ("grant_type", "refresh_token"),
                ("client_id", &reg.id),
                (
                    "refresh_token",
                    session.refresh.as_deref().ok_or(TOKEN_ERROR)?,
                ),
                ("resource", RESOURCE),
            ],
        )
        .await?;
        let next = reply.session(Some(session))?;
        let allowed = next.allowed();
        let access = next.access.clone();
        let index = self.active.ok_or(TOKEN_ERROR)?;
        self.accounts[index].session = Some(next);
        self.save()?;
        if !allowed {
            return Err("订阅权限已变更，请重新授权。".into());
        }
        Ok(access)
    }
}

pub async fn revoke(http: &Client, reg: &Registration) -> bool {
    let Some(value) = reg.session.as_ref().and_then(|s| s.refresh.as_deref()) else {
        return true;
    };
    for attempt in 0..2 {
        if attempt != 0 {
            sleep(Duration::from_millis(600)).await
        }
        let result = http
            .post(REVOKE)
            .timeout(Duration::from_secs(6))
            .form(&[
                ("token", value),
                ("token_type_hint", "refresh_token"),
                ("client_id", reg.id.as_str()),
            ])
            .send()
            .await;
        if let Ok(resp) = result {
            if resp.status().is_success() {
                return true;
            }
            if !resp.status().is_server_error() {
                break;
            }
        }
    }
    false
}

struct Attempt {
    state: String,
    nonce: String,
    verifier: String,
    callback: String,
    previous: Option<(String, String)>,
}
impl Attempt {
    fn new(port: u16, previous: Option<(String, String)>) -> Result<Self> {
        Ok(Self {
            state: random()?,
            nonce: random()?,
            verifier: random()?,
            callback: format!("http://127.0.0.1:{port}/auth/callback"),
            previous,
        })
    }
    fn url(&self, host: &str, consent: bool) -> Url {
        let mut url = Url::parse(AUTHORIZE).expect("static authorization endpoint");
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(self.verifier.as_bytes()));
        let mut q = url.query_pairs_mut();
        match &self.previous {
            Some((id, _)) => {
                q.append_pair("client_id", id);
                if consent {
                    q.append_pair("prompt", "consent");
                }
            }
            None => {
                q.append_pair("client_id", REGISTER)
                    .append_pair("agent_name_hint", "SiriBridge");
            }
        }
        q.append_pair("ext_agent_host_id", host)
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", &self.callback)
            .append_pair("resource", RESOURCE)
            .append_pair("scope", SCOPE)
            .append_pair("state", &self.state)
            .append_pair("nonce", &self.nonce)
            .append_pair("code_challenge_method", "S256")
            .append_pair("code_challenge", &challenge);
        drop(q);
        url
    }
    // Ignore unrelated requests instead of burning the owner's sign-in attempt.
    fn parse(&self, query: &str) -> Option<Result<(String, String)>> {
        let mut fields = std::collections::HashMap::new();
        for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
            if fields.insert(k, v).is_some() {
                return None;
            }
        }
        if !bool::from(fields.get("state")?.as_bytes().ct_eq(self.state.as_bytes())) {
            return None;
        }
        if let Some(issuer) = fields.get("iss")
            && issuer != ISSUER
        {
            return Some(Err(IDENTITY_ERROR.into()));
        }
        if let Some(err) = fields.get("error") {
            return Some(Err(match err.as_ref() {
                "access_denied" => "已取消 ChatGPT 授权。",
                _ => "OpenAI 未完成授权。请检查当前账号与订阅资格后重试。",
            }
            .into()));
        }
        let supplied = fields.get("client_id").map(|v| v.as_ref());
        let id = match (&self.previous, supplied) {
            (Some((expected, _)), other) if other.is_none_or(|v| v == expected) => expected.clone(),
            (None, Some(id)) if !id.is_empty() && id != REGISTER && id.len() <= 256 => {
                id.to_owned()
            }
            _ => return Some(Err("登录回调的应用标识不匹配，请重新登录。".into())),
        };
        let code = fields.get("code")?.to_string();
        if code.is_empty() {
            return None;
        }
        Some(Ok((id, code)))
    }
}

#[derive(Deserialize)]
struct TokenReply {
    access_token: String,
    token_type: String,
    expires_in: u64,
    refresh_token: Option<String>,
    id_token: Option<String>,
    scope: Option<String>,
}
impl TokenReply {
    fn session(self, previous: Option<&Credentials>) -> Result<Credentials> {
        if !self.token_type.eq_ignore_ascii_case("bearer")
            || self.access_token.is_empty()
            || self.expires_in == 0
            || self.expires_in > 86400
        {
            return Err(TOKEN_ERROR.into());
        }
        Ok(Credentials {
            access: self.access_token,
            expires: now() + self.expires_in,
            refresh: self
                .refresh_token
                .or_else(|| previous.and_then(|s| s.refresh.clone())),
            scope: self
                .scope
                .or_else(|| previous.map(|s| s.scope.clone()))
                .unwrap_or_default(),
        })
    }
}
async fn exchange(http: &Client, form: &[(&str, &str)]) -> Result<TokenReply> {
    let r = http
        .post(TOKEN)
        .form(form)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|_| "无法连接 OpenAI 授权服务，请检查网络。")?;
    if !r.status().is_success() {
        return Err(format!(
            "授权服务返回 HTTP {}。请重新授权。",
            r.status().as_u16()
        ));
    }
    r.json().await.map_err(|_| TOKEN_ERROR.into())
}

#[derive(Deserialize)]
struct Identity {
    sub: String,
    email: Option<String>,
    nonce: String,
    iat: u64,
    azp: Option<String>,
    sid: Option<String>,
}
fn verify(jwt: &str, id: &str, nonce: &str, jwks: &JwkSet) -> Result<Identity> {
    let h = decode_header(jwt).map_err(|_| IDENTITY_ERROR)?;
    if h.alg != Algorithm::RS256 {
        return Err(IDENTITY_ERROR.into());
    }
    let kid = h.kid.filter(|k| !k.is_empty()).ok_or(IDENTITY_ERROR)?;
    let jwk = jwks.find(&kid).ok_or(IDENTITY_ERROR)?;
    let key = DecodingKey::from_jwk(jwk).map_err(|_| IDENTITY_ERROR)?;
    let mut v = Validation::new(Algorithm::RS256);
    v.set_issuer(&[ISSUER]);
    v.set_audience(&[id]);
    v.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    v.validate_nbf = true;
    v.leeway = 5;
    let ident = decode::<Identity>(jwt, &key, &v)
        .map_err(|_| IDENTITY_ERROR)?
        .claims;
    if ident.sub.trim().is_empty()
        || ident.iat > now() + 5
        || ident.sid.as_ref().is_some_and(|s| s.trim().is_empty())
        || ident.azp.as_ref().is_some_and(|a| a != id)
        || !bool::from(ident.nonce.as_bytes().ct_eq(nonce.as_bytes()))
    {
        return Err(IDENTITY_ERROR.into());
    }
    Ok(ident)
}

async fn handler(
    listener: TcpListener,
    attempt: Arc<Attempt>,
    launch: impl FnOnce() -> Result<()>,
) -> Result<(String, String)> {
    let host = listener
        .local_addr()
        .map_err(|_| "无法获取回调端口")?
        .to_string();
    let (tx, rx) = oneshot::channel();
    let send = Arc::new(Mutex::new(Some(tx)));
    let route=Router::new().route("/auth/callback",get(move |headers:HeaderMap,RawQuery(q):RawQuery|{
        let (attempt,send,host)=(attempt.clone(),send.clone(),host.clone());
        async move {
            let ok=headers.get("host").and_then(|h|h.to_str().ok())==Some(&host);
            let result=q.as_deref().filter(|_|ok).and_then(|query|attempt.parse(query));
            let accepted=result.is_some_and(|v|send.lock().unwrap().take().is_some_and(|tx|tx.send(v).is_ok()));
            let (status,msg)=if accepted {(StatusCode::OK,"已收到授权结果，请返回 SiriBridge 查看连接状态。")}else{(StatusCode::BAD_REQUEST,"链接已过期或无效。请返回 SiriBridge 重新登录。")};
            (status,[("cache-control","no-store"),("referrer-policy","no-referrer"),("content-security-policy","default-src 'none'")],
            Html(format!("<!doctype html><html lang='zh'><meta charset='utf-8'><title>SiriBridge</title><h1>SiriBridge</h1><p>{msg}</p></html>")))
        }
    }));
    launch()?;
    let (stop, stopped) = oneshot::channel::<()>();
    let active = axum::serve(listener, route).with_graceful_shutdown(async {
        let _ = stopped.await;
    });
    let mut serving = std::future::IntoFuture::into_future(active);
    let result = tokio::select! {
        _ = &mut serving =>return Err("回调服务意外中断".into()),
        reply = timeout(Duration::from_secs(300),rx) => reply.map_err(|_|"登录超时，请重新连接。")?.map_err(|_|"已取消登录")?
    };
    let _ = stop.send(());
    let _ = timeout(Duration::from_secs(1), serving).await;
    result
}

pub async fn login(
    http: &Client,
    host: &str,
    previous: Option<(String, String)>,
    consent: bool,
) -> Result<Registration> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|_| "无法启动本机登录回调")?;
    let port = listener
        .local_addr()
        .map_err(|_| "无法获取本机端口")?
        .port();
    let attempt = Arc::new(Attempt::new(port, previous)?);
    let url = attempt.url(host, consent);
    let (id, code) = handler(listener, attempt.clone(), || crate::browse(url.as_str())).await?;
    let reply = exchange(
        http,
        &[
            ("client_id", &id),
            ("code", &code),
            ("code_verifier", &attempt.verifier),
            ("redirect_uri", &attempt.callback),
            ("grant_type", "authorization_code"),
            ("resource", RESOURCE),
        ],
    )
    .await?;
    let keys = http
        .get(KEYS)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|_| "无法读取 OpenAI 公开签名密钥。")?
        .json::<JwkSet>()
        .await
        .map_err(|_| IDENTITY_ERROR)?;
    let claims = verify(
        reply.id_token.as_deref().ok_or(IDENTITY_ERROR)?,
        &id,
        &attempt.nonce,
        &keys,
    )?;
    if attempt
        .previous
        .as_ref()
        .is_some_and(|(_, sub)| &claims.sub != sub)
    {
        return Err(IDENTITY_ERROR.into());
    }
    let label = claims
        .email
        .filter(|s| s.contains('@'))
        .map(|s| {
            format!(
                "{}•••@{}",
                s.chars().next().unwrap_or('*'),
                s.rsplit('@').next().unwrap_or("")
            )
        })
        .unwrap_or_else(|| "ChatGPT".to_owned());
    Ok(Registration {
        id,
        sub: claims.sub,
        label,
        session: Some(reply.session(None)?),
    })
}
