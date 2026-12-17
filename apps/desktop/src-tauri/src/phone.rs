//! Dedicated, loopback-only companion routes. The public TS URL never carries a credential.
use crate::{
    Host, Live, PORT, Result, Service, auth, gateway,
    memory::{self, Chat, Memory},
    provider,
};
use axum::extract::Path;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use qrcode::{QrCode, render::svg};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use siribridge_policy::{Block, Context, Plan, Task};
use std::{collections::VecDeque, sync::Arc};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::{net::TcpListener, sync::oneshot, time::timeout};
use zeroize::Zeroizing;

#[cfg(test)]
pub(crate) mod roundtrip;
#[cfg(test)]
pub(crate) mod tests;

#[derive(Clone, Copy, PartialEq)]
enum Grant {
    Refuse,
    Once,
    Conversation,
}
struct Artifact {
    key: String,
    expires: u64,
    picture: gateway::Picture,
}
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Event {
    at: u64,
    kind: String,
    ms: u64,
    ok: bool,
    turn: u32,
}
impl Pairing {
    pub fn clear(&mut self) {
        self.memory.clear();
        self.art.clear();
        self.events.clear();
        self.approval = None;
    }
    fn prune(&mut self, now: u64) {
        self.memory.prune(now);
        self.art.retain(|a| a.expires > now);
    }
    fn record(&mut self, kind: &str, ms: u64, ok: bool, turn: u32) {
        self.events.push_front(Event {
            at: auth::now(),
            kind: kind.to_owned(),
            ms,
            ok,
            turn,
        });
        self.events.truncate(12);
    }
}

const SCRIPT: &str = include_str!("../../../../modules/shadowrocket/request.js");
const SYNC: &str = "请在 Mac 验证所选服务的连接。";
const EXPIRED: &str = "配对已过期，请重新开始。";
use memory::NO_PHOTO;

#[derive(Default)]
pub struct Pairing {
    pub(crate) until: u64,
    pending: Option<(String, String)>,
    approval: Option<(String, oneshot::Sender<Grant>)>,
    can_retain: bool,
    memory: Memory,
    art: VecDeque<Artifact>,
    events: VecDeque<Event>,
    client_version: Option<String>,
    check_only: bool,
    approval_ms: Option<u64>,
    model_ms: Option<u64>,
    last_check: Option<u64>,
    last_seen: Option<u64>,
    last_success: Option<u64>,
    next_allowed: u64,
    ready: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    port: u16,
    running: bool,
    address: String,
    module_url: String,
    paired: bool,
    until: u64,
    code: Option<String>,
    image: Option<String>,
    can_retain: bool,
    sessions: usize,
    turns: usize,
    photos_until: u64,
    events: Vec<Event>,
    client_version: Option<String>,
    photo_policy: String,
    memory: bool,
    check_only: bool,
    approval_ms: Option<u64>,
    model_ms: Option<u64>,
    last_check: Option<u64>,
    last_seen: Option<u64>,
    last_success: Option<u64>,
    ready: bool,
}
pub fn info(s: &Live, running: bool) -> Info {
    let p = &s.phone;
    let (sessions, turns, until) = p.memory.stats(auth::now());
    Info {
        sessions,
        turns,
        photos_until: if until == u64::MAX { 1 } else { until },
        events: p.events.iter().cloned().collect(),
        client_version: p.client_version.clone(),
        photo_policy: s.vault.config.settings.photo_policy.clone(),
        memory: s.vault.config.settings.memory,
        can_retain: p.can_retain,
        port: PORT,
        running,
        address: s.vault.address.clone(),
        module_url: module_url(s),
        paired: s.vault.paired.is_some(),
        until: p.until,
        code: p
            .pending
            .as_ref()
            .filter(|_| p.until > auth::now())
            .map(|(code, _)| code.clone()),
        image: p
            .approval
            .as_ref()
            .filter(|(_, tx)| !tx.is_closed())
            .map(|(id, _)| id.clone()),
        check_only: p.check_only,
        approval_ms: p.approval_ms,
        model_ms: p.model_ms,
        last_check: p.last_check,
        last_seen: p.last_seen,
        last_success: p.last_success,
        ready: p.ready,
    }
}
fn normalize(address: &str) -> Result<String> {
    let error = "请填入 Tailscale Serve 给出的完整 HTTPS 地址，例如 https://mini.example.ts.net";
    let url = url::Url::parse(address.trim()).map_err(|_| error)?;
    let host = url.host_str().ok_or(error)?;
    if url.scheme() != "https"
        || !host.ends_with(".ts.net")
        || host.split('.').count() < 4
        || url.path() != "/"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || !host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'.')
    {
        return Err(error.into());
    }
    Ok(url.origin().ascii_serialization())
}
#[tauri::command]
pub async fn configure(h: Host<'_>, address: String) -> Result<()> {
    let addr = normalize(&address)?;
    let mut s = h.state.lock().await;
    if s.vault.public() {
        return Err("请先在 Mac 关闭 HTTPS 直连。".into());
    }
    if s.vault.address != addr {
        let mut v = s.vault.clone();
        v.paired = None;
        v.address = addr;
        s.store(v)?;
        s.phone = Pairing::default()
    }
    Ok(())
}

// Keep private DNS and health requests out of the system's HTTP / SOCKS proxy.
// The provider and the login flow continue to use the regular system client.
fn tailnet_client(builder: reqwest::ClientBuilder) -> Result<reqwest::Client> {
    builder
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(25))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| "无法创建连接检查。".into())
}

#[tauri::command]
pub async fn check_address(h: Host<'_>) -> Result<()> {
    let (addr, direct) = {
        let mut s = h.state.lock().await;
        if !s.vault.public() {
            s.phone.ready = false;
        }
        (active_origin(&s)?, s.vault.public())
    };
    let response = tailnet_client(reqwest::Client::builder().https_only(true))?
        .get(format!("{addr}/health"))
        .send()
        .await
        .map_err(|e| {
            if direct {
                "未能从 Mac 访问公网入口。请核对 DNS、端口转发和证书。若路由器不支持回环，请用手机蜂窝网打开「手机网络检查」。"
            } else if e.is_timeout() {
                "私网连接超时。首次签发 HTTPS 证书可能较慢，请稍后再试。"
            } else {
                "无法直连私网。请检查 Tailscale、MagicDNS 和 HTTPS 证书。"
            }
        })?;
    if !response.status().is_success() {
        return Err(format!(
            "入口返回 HTTP {}。请核对转发端口。",
            response.status().as_u16()
        ));
    }
    let resp = response
        .json::<Value>()
        .await
        .map_err(|_| "入口回复格式异常，请检查转发目标是否为 SiriBridge。")?;
    if resp["service"] != "SiriBridge" || resp["instance"] != h.instance {
        return Err("该地址没有指向当前 SiriBridge 实例，请核对地址和转发端口。".into());
    }
    let mut s = h.state.lock().await;
    if s.vault.address != addr {
        return Err("地址已变更，请重新检查连接。".into());
    }
    s.phone.ready = true;
    Ok(())
}

#[tauri::command]
pub async fn pair(h: Host<'_>) -> Result<String> {
    let mut s = h.state.lock().await;
    if !s.verified {
        return Err(SYNC.into());
    }
    if s.vault.paired.is_some() {
        return Err("请先撤销已配对的设备。".into());
    }
    if !s.vault.public() && !h.listening.load(Ordering::Relaxed) {
        return Err("本机端口未就绪".into());
    }
    if !s.phone.ready {
        return Err("请先检查 HTTPS 入口或在手机打开网络检查页面。".into());
    }
    active_origin(&s)?;
    let link = module_url(&s);
    let qr = qr_code(&link)?;
    s.phone.until = auth::now() + 300;
    s.phone.pending = None;
    Ok(qr)
}

#[tauri::command]
pub async fn network_qr(h: Host<'_>) -> Result<String> {
    let s = h.state.lock().await;
    let addr = active_origin(&s)?;
    qr_code(&format!("{addr}/health/check"))
}

fn qr_code(link: &str) -> Result<String> {
    let code = QrCode::new(link.as_bytes()).map_err(|_| "生成二维码失败")?;
    let svg = code.render::<svg::Color>().min_dimensions(200, 200).build();
    Ok(format!(
        "data:image/svg+xml;base64,{}",
        STANDARD.encode(svg)
    ))
}

#[tauri::command]
pub async fn decide(
    h: Host<'_>,
    kind: String,
    id: String,
    yes: bool,
    conversation: Option<bool>,
) -> Result<()> {
    let mut s = h.state.lock().await;
    if kind == "image" {
        if !s
            .phone
            .approval
            .as_ref()
            .is_some_and(|(nonce, _)| *nonce == id)
        {
            return Err("本次图片请求已过期。".into());
        }
        if let Some((_, tx)) = s.phone.approval.take() {
            let grant = if !yes {
                Grant::Refuse
            } else if conversation == Some(true) && s.phone.can_retain {
                Grant::Conversation
            } else {
                Grant::Once
            };
            let _ = tx.send(grant);
        }
        return Ok(());
    }
    if !yes {
        s.phone.pending = None;
        s.phone.until = 0;
        return Ok(());
    }
    let (code, hash) = s.phone.pending.as_ref().ok_or(EXPIRED)?;
    if *code != id || auth::now() >= s.phone.until || !s.verified {
        return Err(EXPIRED.into());
    }
    let mut v = s.vault.clone();
    v.paired = Some(hash.clone());
    s.store(v)?;
    s.phone.pending = None;
    s.phone.until = 0;
    Ok(())
}

#[tauri::command]
pub async fn unpair(h: Host<'_>) -> Result<()> {
    let mut s = h.state.lock().await;
    let mut v = s.vault.clone();
    v.forget_devices();
    s.store(v)?;
    s.phone = Pairing::default();
    Ok(())
}

// No phone endpoint can change this switch. Switching is blocked during an in-flight question.
#[tauri::command]
pub async fn check_only(h: Host<'_>, enabled: bool) -> Result<()> {
    let _permit = h.access.try_acquire().map_err(|_| crate::BUSY)?;
    let mut s = h.state.lock().await;
    if s.vault.paired.is_none() {
        return Err("请先完成设备配对。".into());
    }
    s.phone.check_only = enabled;
    if enabled {
        s.phone.last_check = None;
    }
    Ok(())
}

#[tauri::command]
pub async fn clear_sessions(h: Host<'_>) -> Result<()> {
    h.state.lock().await.phone.clear();
    Ok(())
}
fn hash(key: &str) -> String {
    format!("{:x}", Sha256::digest(key.as_bytes()))
}
fn device(headers: &HeaderMap) -> Option<String> {
    if headers.contains_key("origin") || headers.get("x-siribridge")?.as_bytes() != b"1" {
        return None;
    }
    let value = headers
        .get("authorization")?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")?;
    if value.len() != 43 {
        return None;
    }
    Some(hash(value))
}
fn authorized(s: &Live, proof: &str) -> bool {
    s.vault
        .paired
        .as_ref()
        .is_some_and(|v| bool::from(v.as_bytes().ct_eq(proof.as_bytes())))
}

type Reply = (StatusCode, Json<Value>);
fn error(code: StatusCode, msg: &str) -> Reply {
    (code, Json(json!({"error":msg})))
}
async fn request_pair(State(h): State<Service>, headers: HeaderMap) -> Reply {
    let denied = error(
        StatusCode::FORBIDDEN,
        "请在 Mac 的「iPhone 接入」页开启配对。",
    );
    if headers.contains_key("origin")
        || headers.get("x-siribridge").and_then(|v| v.to_str().ok()) != Some("1")
    {
        return denied;
    }
    let mut s = h.state.lock().await;
    if !s.verified || s.vault.paired.is_some() || s.phone.until <= auth::now() {
        return denied;
    }
    if s.phone.pending.is_some() {
        return error(
            StatusCode::CONFLICT,
            "已有待确认的配对码。如未看到，请在 Mac 取消后重试。",
        );
    }
    let Ok(secret) = auth::random() else {
        return denied;
    };
    let code = format!("{:06}", (uuid::Uuid::new_v4().as_u128() % 1_000_000) as u32);
    s.phone.pending = Some((code.clone(), hash(&secret)));
    (StatusCode::OK, Json(json!({"code":code,"device":secret})))
}
async fn check_pair(State(h): State<Service>, headers: HeaderMap) -> Reply {
    if let Some(proof) = device(&headers) {
        let mut s = h.state.lock().await;
        if authorized(&s, &proof) {
            s.phone.last_check = Some(auth::now());
            let version = match headers
                .get("x-siribridge-version")
                .and_then(|v| v.to_str().ok())
            {
                Some("0.2.0") => "0.2.0",
                Some("0.2.1") => "0.2.1",
                Some("0.2.2") => "0.2.2",
                Some(env!("CARGO_PKG_VERSION")) => env!("CARGO_PKG_VERSION"),
                _ => "旧版",
            };
            s.phone.client_version = Some(version.into());
            let modern = version != "旧版";
            if s.phone.check_only {
                return (
                    StatusCode::OK,
                    Json(json!({"paired":true,"checkOnly":true})),
                );
            }
            if modern {
                let cfg = &s.vault.config.settings;
                return (
                    StatusCode::OK,
                    Json(
                        json!({"paired":true,"features":{"ask":cfg.chat,"vision":cfg.vision,"compose":cfg.compose,"draw":!cfg.draw.is_empty()},
                                "status":{"verified":s.verified,"memory":cfg.memory,"sessions":s.phone.memory.stats(auth::now()).0,"automatic":cfg.photo_policy=="auto","search":cfg.search}}),
                    ),
                );
            }
            return (StatusCode::OK, Json(json!({"paired":true})));
        }
        if let Some((code, hash)) = &s.phone.pending
            && *hash == proof
            && s.phone.until > auth::now()
        {
            return (StatusCode::OK, Json(json!({"code":code})));
        }
    }
    error(StatusCode::UNAUTHORIZED, "设备未配对。")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    text: String,
    image: Option<String>,
    kind: String,
    session: Option<String>,
    previous: Option<String>,
    clock: Option<String>,
}
fn validate_image(s: &str) -> bool {
    if s.len() > 3_950_000 {
        return false;
    }
    let Some((head, data)) = s.split_once(',') else {
        return false;
    };
    let Ok(b) = STANDARD.decode(data) else {
        return false;
    };
    match head {
        "data:image/jpeg;base64" => b.starts_with(&[255, 216, 255]),
        "data:image/png;base64" => b.starts_with(b"\x89PNG\r\n\x1a\n"),
        "data:image/webp;base64" => b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP"),
        _ => false,
    }
}
async fn siri(State(h): State<Service>, headers: HeaderMap, Json(input): Json<Input>) -> Reply {
    let denied = || error(StatusCode::UNAUTHORIZED, "请在 Mac 重新配对。");
    let Some(proof) = device(&headers) else {
        return denied();
    };
    if !authorized(&*h.state.lock().await, &proof) {
        return denied();
    }
    let Ok(_permit) = h.access.try_acquire() else {
        return error(StatusCode::TOO_MANY_REQUESTS, crate::BUSY);
    };
    {
        // Older scripts do not recognize checkOnly and still post the question.
        // Stop those requests here, before touching model state or approving any image.
        let mut s = h.state.lock().await;
        if !authorized(&s, &proof) {
            return denied();
        }
        if s.phone.check_only {
            s.phone.last_check = Some(auth::now());
            return (
                StatusCode::OK,
                Json(json!({"answer":"SiriBridge 连接正常。Mac 已开启仅测连接，未调用模型。"})),
            );
        }
    }
    let drawing = matches!(input.kind.as_str(), "draw" | "edit");
    let writing = input.kind == "compose";
    let vision = input.kind == "vision";
    if !(drawing || writing || vision || input.kind == "ask") {
        return error(StatusCode::BAD_REQUEST, "不支持该任务。");
    }
    if input.text.len() > 32_000
        || (input.text.trim().is_empty() && input.image.is_none())
        || input.image.as_deref().is_some_and(|s| !validate_image(s))
    {
        return error(
            StatusCode::BAD_REQUEST,
            "问题太长、内容为空或图片格式不支持。",
        );
    }
    let mut s = h.state.lock().await;
    if !authorized(&s, &proof) {
        return denied();
    }
    let cfg = s.vault.config.settings.clone();
    let enabled = if writing {
        cfg.compose
    } else if vision {
        cfg.vision
    } else {
        cfg.chat
    };
    if !enabled {
        return error(StatusCode::FORBIDDEN, "已在 Mac 关闭这项功能。");
    }
    let now = auth::now();
    let fresh = input.image.is_some();
    let keep = cfg.memory && input.session.is_some();
    if input.previous.as_ref().is_some_and(|v| v.len() > 64) {
        return error(StatusCode::BAD_REQUEST, "上一条回答的编号无效。");
    }
    let generation = s.phone.memory.generation;
    let mut chat = if keep {
        match s.phone.memory.begin(
            input.session.as_deref(),
            input.previous.as_deref(),
            writing,
            fresh,
            now,
        ) {
            Ok(c) => c,
            Err(e) => {
                let (active, _, _) = s.phone.memory.stats(now);
                let reason = if e != memory::GONE || active == 0 {
                    e
                } else if input.previous.is_some() {
                    "这次追问和上次回答的编号都没匹配到已保存的会话。请在原界面重新提问。"
                } else {
                    "这次追问的会话编号未匹配，手机也没有附带上一条回答编号。请确认手机模块已更新。"
                };
                return error(StatusCode::GONE, reason);
            }
        }
    } else {
        Chat::new(writing)
    };
    chat.text_minutes = cfg.text_minutes;
    if (vision && !fresh && !chat.visual)
        || (input.kind == "edit" && !fresh && chat.photo.is_none())
    {
        return error(StatusCode::UNPROCESSABLE_ENTITY, NO_PHOTO);
    }
    if !s.verified {
        return error(StatusCode::FORBIDDEN, SYNC);
    }
    let gateway = if drawing {
        let Some(p) = s.vault.config.get(&cfg.draw) else {
            return error(
                StatusCode::FORBIDDEN,
                "绘图未开启。请在 Mac 单独配置绘图网关。",
            );
        };
        Some(p.clone())
    } else {
        match s.vault.config.active() {
            Ok(p) => p.cloned(),
            Err(msg) => return error(StatusCode::FORBIDDEN, &msg),
        }
    };
    let supports = drawing
        || gateway.as_ref().map_or_else(
            || s.models.iter().any(|m| m.id == s.vault.model && m.images),
            |p| p.endpoint.images,
        );
    let reuse = !fresh && chat.photo.is_some() && input.kind != "draw";
    let images = fresh || reuse;
    if images && cfg.photo_policy == "block" {
        return error(StatusCode::FORBIDDEN, "Mac 已设置为仅处理文字。");
    }
    if images && !supports {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "当前模型没有图片能力，请换用支持图片的模型。",
        );
    }
    // Fast follow-ups in an established conversation must not race the original rate limit.
    if now < s.phone.next_allowed && chat.turns.is_empty() {
        return error(StatusCode::TOO_MANY_REQUESTS, "请稍后再试。");
    }
    s.phone.next_allowed = now + 2;
    s.phone.last_seen = Some(now);
    s.phone.approval_ms = None;
    s.phone.model_ms = None;
    if fresh {
        // Replacing a photo invalidates the previous one, even on decline or cancellation.
        s.phone.memory.forget(chat.id);
        chat.photo = None;
        let grant = match cfg.photo_policy.as_str() {
            "auto" if keep => Grant::Conversation,
            "auto" | "once" => Grant::Once,
            _ => {
                let (tx, rx) = oneshot::channel();
                s.phone.can_retain = keep;
                let waiting = Instant::now();
                s.phone.approval = Some((uuid::Uuid::new_v4().to_string(), tx));
                drop(s);
                if let Some(handle) = h.ui.as_ref() {
                    crate::present(handle)
                }
                let result = timeout(Duration::from_secs(25), rx)
                    .await
                    .ok()
                    .and_then(|r| r.ok())
                    .unwrap_or(Grant::Refuse);
                s = h.state.lock().await;
                if !authorized(&s, &proof) {
                    return denied();
                }
                s.phone.approval_ms = Some(waiting.elapsed().as_millis() as u64);
                s.phone.approval = None;
                result
            }
        };
        if grant == Grant::Refuse {
            return error(StatusCode::FORBIDDEN, "未确认图片发送，本次已取消。");
        }
        let photo = if keep && grant == Grant::Conversation {
            input
                .image
                .as_ref()
                .map(|x| Arc::new(Zeroizing::new(x.clone())))
        } else {
            None
        };
        chat.set_photo(photo, auth::now(), cfg.image_minutes);
    }
    if generation != s.phone.memory.generation {
        return error(StatusCode::GONE, memory::GONE);
    }
    let plan = if gateway.is_some() || s.vault.credentials().is_some_and(|c| c.allowed()) {
        Plan::Authorized
    } else {
        Plan::Unavailable
    };
    let task = if writing {
        Task::Compose
    } else if images {
        Task::AnalyzeImage
    } else {
        Task::Ask
    };
    let ctx = Context {
        paired_to_owner: authorized(&s, &proof),
        plan,
        accepts_images: supports,
        approved_images: fresh || (reuse && chat.photo_deadline > auth::now()),
    };
    if let Err(reason) = siribridge_policy::check(task, images, ctx) {
        return match reason {
            Block::MissingImage => error(StatusCode::UNPROCESSABLE_ENTITY, NO_PHOTO),
            Block::Unpaired => denied(),
            Block::PlanUnavailable | Block::ConsentRequired => error(StatusCode::FORBIDDEN, SYNC),
            Block::LimitReached => error(StatusCode::TOO_MANY_REQUESTS, "已达到订阅用量限制。"),
            Block::UnsupportedTask => error(StatusCode::BAD_REQUEST, "不支持该任务。"),
            Block::ImageConsentRequired => {
                error(StatusCode::FORBIDDEN, "图片授权已过期，请重新拍摄。")
            }
            Block::ImagesUnsupported => {
                error(StatusCode::UNPROCESSABLE_ENTITY, "当前模型未声明支持图片。")
            }
        };
    }
    let model = s.vault.model.clone();
    let access = if gateway.is_none() {
        match s.vault.access(&h.http).await {
            Ok(token) => Some(Zeroizing::new(token)),
            Err(_) => return error(StatusCode::FORBIDDEN, SYNC),
        }
    } else {
        None
    };
    if reuse && (auth::now() >= chat.photo_deadline || auth::now() >= chat.deadline) {
        return error(StatusCode::GONE, memory::GONE);
    }
    let address = s.vault.address.clone();
    drop(s);

    let text = if input.text.trim().is_empty() {
        "简要识别画面主要内容，保留关键文字或编号，看不清的部分请说明。用一两句话回答，不要使用 Markdown。"
    } else {
        &input.text
    };
    let original = input.image.as_deref().or_else(|| {
        if reuse {
            chat.photo.as_ref().map(|v| v.as_str())
        } else {
            None
        }
    });
    let q = provider::Question {
        text,
        image: original,
        compose: writing,
        history: Some(&chat),
        settings: &cfg,
        clock: input.clock.as_deref().filter(|x| {
            x.len() <= 36
                && x.bytes()
                    .all(|b| b.is_ascii_digit() || b"TZ+.:- ".contains(&b))
        }),
    };
    let start = Instant::now();
    let mut art = None;
    let result = match (gateway, access) {
        (Some(p), _) if drawing => gateway::draw(&h.http, &p, text, original, cfg.timeout)
            .await
            .map(|pic| {
                art = Some(pic);
                provider::Answer {
                    answer: "图片已生成。".into(),
                    ..Default::default()
                }
            }),
        (Some(p), _) => gateway::ask(&h.http, &p, &q).await,
        (None, Some(token)) => provider::ask(&h.http, &token, &model, &q).await,
        _ => Err(SYNC.into()),
    };
    let duration = start.elapsed().as_millis() as u64;
    let mut s = h.state.lock().await;
    if !authorized(&s, &proof) {
        return denied();
    }
    if generation != s.phone.memory.generation {
        return error(StatusCode::GONE, memory::GONE);
    }
    s.phone.model_ms = Some(duration);
    s.phone.record(
        &input.kind,
        duration,
        result.is_ok(),
        chat.sequence.saturating_add(1),
    );
    match result {
        Ok(answer) => {
            let now = auth::now();
            s.count += 1;
            s.phone.last_success = Some(now);
            let mut body = json!(answer);
            if let Some(picture) = art {
                let Ok(key) = auth::random() else {
                    return error(StatusCode::INTERNAL_SERVER_ERROR, "未能创建图片链接。");
                };
                body["picture"] = json!({"url":format!("{address}/media/{key}"),"width":picture.width,"height":picture.height});
                if keep && cfg.photo_policy != "block" && cfg.photo_policy != "once" {
                    let data = format!(
                        "data:{};base64,{}",
                        picture.mime,
                        STANDARD.encode(&picture.bytes)
                    );
                    chat.set_photo(Some(Arc::new(Zeroizing::new(data))), now, cfg.image_minutes);
                }
                s.phone.art.push_front(Artifact {
                    key,
                    expires: now + 120,
                    picture,
                });
                s.phone.art.truncate(3);
            }
            if keep {
                let choice = uuid::Uuid::new_v4();
                chat.last_choice = Some(choice);
                body["choice"] = json!(format!("choice_{choice}"));
                body["session"] = json!(chat.name());
                chat.push(text.to_owned(), answer.answer, now);
                s.phone.memory.commit(chat, generation, now)
            }
            (StatusCode::OK, Json(body))
        }
        Err(e) => error(StatusCode::BAD_GATEWAY, &e),
    }
}

async fn media(
    State(h): State<Service>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> axum::response::Response {
    if key.len() != 43 || headers.contains_key("origin") {
        return StatusCode::NOT_FOUND.into_response();
    }
    let mut s = h.state.lock().await;
    s.phone.prune(auth::now());
    let Some(item) = s
        .phone
        .art
        .iter()
        .find(|a| bool::from(a.key.as_bytes().ct_eq(key.as_bytes())))
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    (
        [
            ("content-type", item.picture.mime),
            ("x-content-type-options", "nosniff"),
            ("referrer-policy", "no-referrer"),
        ],
        item.picture.bytes.clone(),
    )
        .into_response()
}

async fn health(State(h): State<Service>) -> Json<Value> {
    Json(json!({"service":"SiriBridge","instance":h.instance}))
}
fn active_origin(s: &Live) -> Result<String> {
    if s.vault.public() {
        Ok(s.vault.address.clone())
    } else {
        normalize(&s.vault.address)
    }
}
fn module_url(s: &Live) -> String {
    let base = format!("{}/SiriBridge.sgmodule", s.vault.address);
    match s.vault.direct.as_ref().filter(|c| c.enabled) {
        Some(c) => format!("{base}?install={}", c.install),
        None => base,
    }
}
async fn module(State(h): State<Service>) -> impl IntoResponse {
    let s = h.state.lock().await;
    let addr = &s.vault.address;
    if addr.is_empty() {
        return (StatusCode::NOT_FOUND, String::new());
    }
    let Ok(url) = url::Url::parse(addr) else {
        return (StatusCode::NOT_FOUND, String::new());
    };
    let Some(host) = url.host_str() else {
        return (StatusCode::NOT_FOUND, String::new());
    };
    let config = include_str!("../../../../modules/shadowrocket/SiriBridge.sgmodule.in")
        .replace("__BRIDGE_HOST__", host)
        .replace("__BRIDGE__", addr);
    let config = if let Some(c) = s.vault.direct.as_ref().filter(|c| c.enabled) {
        config.replace(",TAILSCALE", ",DIRECT").replace(
            "request.js?v=0.3.0,",
            &format!("request.js?v=0.3.0&install={},", c.install),
        )
    } else {
        config
    };
    (StatusCode::OK, config)
}
async fn script(State(h): State<Service>) -> impl IntoResponse {
    let s = h.state.lock().await;
    let addr = &s.vault.address;
    if addr.is_empty() {
        return (StatusCode::NOT_FOUND, String::new());
    }
    let install = s
        .vault
        .direct
        .as_ref()
        .filter(|c| c.enabled)
        .map_or("", |c| c.install.as_str());
    (
        StatusCode::OK,
        SCRIPT
            .replace("__BRIDGE__", addr)
            .replace("__INSTALL__", install),
    )
}
fn routes(h: Service) -> Router {
    let state = h.clone();
    companion(h).layer(axum::middleware::from_fn(
        move |req: axum::extract::Request, next: axum::middleware::Next| {
            let h = state.clone();
            async move {
                if req.uri().path() != "/health" && h.state.lock().await.vault.public() {
                    return StatusCode::NOT_FOUND.into_response();
                }
                next.run(req).await
            }
        },
    ))
}

pub(crate) fn public_routes(h: Service) -> Router {
    let state = h.clone();
    companion(h).layer(axum::middleware::from_fn(
        move |req: axum::extract::Request, next: axum::middleware::Next| {
            let h = state.clone();
            async move {
                let reject = || StatusCode::NOT_FOUND.into_response();
                let host = req
                    .headers()
                    .get("host")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                let path = req.uri().path();
                let mut s = h.state.lock().await;
                let Some(c) = s.vault.direct.as_ref().filter(|c| c.host_matches(host)) else {
                    return reject();
                };
                match path {
                    "/SiriBridge.sgmodule" | "/client/v1/request.js" => {
                        let ticket = req
                            .uri()
                            .query()
                            .and_then(|q| q.split('&').find_map(|p| p.strip_prefix("install=")))
                            .unwrap_or("");
                        if !bool::from(ticket.as_bytes().ct_eq(c.install.as_bytes())) {
                            return reject();
                        }
                    }
                    "/device/pair" => {
                        let ticket = req
                            .headers()
                            .get("x-siribridge-install")
                            .map_or(&[][..], |v| v.as_bytes());
                        if !bool::from(ticket.ct_eq(c.install.as_bytes())) {
                            return reject();
                        }
                    }
                    "/siri/ask" => {
                        if !device(req.headers()).is_some_and(|d| authorized(&s, &d)) {
                            return error(StatusCode::UNAUTHORIZED, "设备未配对。").into_response();
                        }
                    }
                    "/health/check" if req.method() == "GET" => s.phone.ready = true,
                    _ => {}
                }
                drop(s);
                next.run(req).await
            }
        },
    ))
}
fn companion(h: Service) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/health/check", get(|| async {
            ([
                ("content-type", "text/html; charset=utf-8"),
                ("content-security-policy", "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"),
                ("referrer-policy", "no-referrer"),
                ("x-content-type-options", "nosniff")
            ],include_str!("../mobile/check.html"))
        }))
        .route("/health/check.js", get(|| async {
            ([
                ("content-type", "text/javascript; charset=utf-8"),
                ("x-content-type-options", "nosniff")
            ],include_str!("../mobile/check.js"))
        }))
        .route("/media/{key}", get(media))
        .route("/SiriBridge.sgmodule", get(module))
        .route("/client/v1/request.js", get(script))
        .route("/device/pair", post(request_pair))
        .route("/device/check", post(check_pair))
        .route("/siri/ask", post(siri))
        .layer(DefaultBodyLimit::max(4 * 1024 * 1024))
        .layer(axum::middleware::map_response(
            |mut r: axum::response::Response| async move {
                r.headers_mut()
                    .insert("cache-control", "no-store".parse().unwrap());
                r
            },
        ))
        .with_state(h)
}
pub async fn serve(h: Service) {
    let weak = Arc::downgrade(&h);
    tokio::spawn(async move {
        let mut beat = tokio::time::interval(Duration::from_secs(1));
        loop {
            beat.tick().await;
            let Some(hub) = weak.upgrade() else { break };
            hub.state.lock().await.phone.prune(auth::now());
        }
    });
    let Ok(socket) = TcpListener::bind(("127.0.0.1", PORT)).await else {
        return;
    };
    h.listening.store(true, Ordering::Relaxed);
    let _ = axum::serve(socket, routes(h.clone())).await;
    h.listening.store(false, Ordering::Relaxed);
}
