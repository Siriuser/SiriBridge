//! Dedicated, loopback-only companion routes. The public TS URL never carries a credential.
use crate::{Host, Live, PORT, Result, Service, auth, provider};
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
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::{net::TcpListener, sync::oneshot, time::timeout};

#[cfg(test)]
mod tests;

const SCRIPT: &str = include_str!("../../../../modules/shadowrocket/request.js");
const SYNC: &str = "先在 Mac 上完成 ChatGPT 订阅验证。";
const EXPIRED: &str = "配对已过期，请重新开始。";
const NO_PHOTO: &str =
    "这条消息没有收到照片。SiriBridge 不保留原图，请重新拍摄并点「询问」，等待首次回答。";

#[derive(Default)]
pub struct Pairing {
    until: u64,
    pending: Option<(String, String)>,
    approval: Option<(String, oneshot::Sender<bool>)>,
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
    paired: bool,
    until: u64,
    code: Option<String>,
    image: Option<String>,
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
    Info {
        port: PORT,
        running,
        address: s.vault.address.clone(),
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
        .map_err(|_| "无法创建私网连接。".into())
}

#[tauri::command]
pub async fn check_address(h: Host<'_>) -> Result<()> {
    let addr = {
        let mut s = h.state.lock().await;
        s.phone.ready = false;
        normalize(&s.vault.address)?
    };
    let response = tailnet_client(reqwest::Client::builder().https_only(true))?
        .get(format!("{addr}/health"))
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                "私网连接超时。首次签发 HTTPS 证书可能较慢，请稍后再试。"
            } else {
                "无法直连私网。请检查 Tailscale、MagicDNS 和 HTTPS 证书。"
            }
        })?;
    if !response.status().is_success() {
        return Err(format!(
            "私网返回 HTTP {}。请核对 Serve 转发端口。",
            response.status().as_u16()
        ));
    }
    let resp = response
        .json::<Value>()
        .await
        .map_err(|_| "私网回复格式异常，请检查 Serve 目标是否为 SiriBridge。")?;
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
    if !h.listening.load(Ordering::Relaxed) {
        return Err("本机端口未就绪".into());
    }
    if !s.phone.ready {
        return Err("请先检查私网连接。".into());
    }
    let addr = normalize(&s.vault.address)?;
    let link = format!("{addr}/SiriBridge.sgmodule");
    let code = QrCode::new(link.as_bytes()).map_err(|_| "生成二维码失败")?;
    let svg = code.render::<svg::Color>().min_dimensions(200, 200).build();
    s.phone.until = auth::now() + 300;
    s.phone.pending = None;
    Ok(format!(
        "data:image/svg+xml;base64,{}",
        STANDARD.encode(svg)
    ))
}

#[tauri::command]
pub async fn decide(h: Host<'_>, kind: String, id: String, yes: bool) -> Result<()> {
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
            let _ = tx.send(yes);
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
    v.paired = None;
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
            if s.phone.check_only {
                return (
                    StatusCode::OK,
                    Json(json!({"paired":true,"checkOnly":true})),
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
    let task = match input.kind.as_str() {
        "ask" => Task::Ask,
        "compose" => Task::Compose,
        "vision" => Task::AnalyzeImage,
        _ => return error(StatusCode::BAD_REQUEST, "不支持该任务。"),
    };
    if input.text.len() > 32_000
        || (input.text.trim().is_empty() && input.image.is_none())
        || input.image.as_deref().is_some_and(|s| !validate_image(s))
    {
        return error(
            StatusCode::BAD_REQUEST,
            "问题太长、内容为空或图片格式不支持。",
        );
    }
    // Handle a text-only visual follow-up before rate limiting. It must not displace
    // the timing of the preceding photo or suggest that the account needs reauthorization.
    if task == Task::AnalyzeImage && input.image.is_none() {
        return error(StatusCode::UNPROCESSABLE_ENTITY, NO_PHOTO);
    }
    let mut s = h.state.lock().await;
    if !authorized(&s, &proof) {
        return denied();
    }
    if !s.verified {
        return error(StatusCode::FORBIDDEN, SYNC);
    }
    if auth::now() < s.phone.next_allowed {
        return error(StatusCode::TOO_MANY_REQUESTS, "请稍后再试。");
    }
    s.phone.next_allowed = auth::now() + 2;
    s.phone.last_seen = Some(auth::now());
    s.phone.approval_ms = None;
    s.phone.model_ms = None;
    let supports = s.models.iter().any(|m| m.id == s.vault.model && m.images);
    let images = input.image.is_some();
    if images {
        if !supports {
            return error(StatusCode::UNPROCESSABLE_ENTITY, "当前模型未声明支持图片。");
        }
        let (tx, rx) = oneshot::channel();
        let waiting = Instant::now();
        s.phone.approval = Some((uuid::Uuid::new_v4().to_string(), tx));
        drop(s);
        if let Some(handle) = h.ui.as_ref() {
            crate::present(handle)
        }
        let accepted = timeout(Duration::from_secs(25), rx)
            .await
            .is_ok_and(|r| r.unwrap_or(false));
        s = h.state.lock().await;
        if !authorized(&s, &proof) {
            return denied();
        }
        s.phone.approval_ms = Some(waiting.elapsed().as_millis() as u64);
        s.phone.approval = None;
        if !accepted {
            return error(StatusCode::FORBIDDEN, "未确认图片发送，本次已取消。");
        }
    }
    let plan = if s.vault.credentials().is_some_and(|c| c.allowed()) {
        Plan::Authorized
    } else {
        Plan::Unavailable
    };
    let ctx = Context {
        paired_to_owner: authorized(&s, &proof),
        plan,
        accepts_images: supports,
        approved_images: images,
    };
    if let Err(reason) = siribridge_policy::check(task, images, ctx) {
        return match reason {
            Block::MissingImage => error(StatusCode::UNPROCESSABLE_ENTITY, NO_PHOTO),
            Block::Unpaired => denied(),
            Block::PlanUnavailable | Block::ConsentRequired => error(StatusCode::FORBIDDEN, SYNC),
            Block::LimitReached => error(StatusCode::TOO_MANY_REQUESTS, "已达到订阅用量限制。"),
            Block::UnsupportedTask => error(StatusCode::BAD_REQUEST, "不支持该任务。"),
            Block::ImageConsentRequired => {
                error(StatusCode::FORBIDDEN, "请先在 Mac 确认本次图片发送。")
            }
            Block::ImagesUnsupported => {
                error(StatusCode::UNPROCESSABLE_ENTITY, "当前模型未声明支持图片。")
            }
        };
    }
    let model = s.vault.model.clone();
    let Ok(access) = s.vault.access(&h.http).await else {
        return error(StatusCode::FORBIDDEN, SYNC);
    };
    drop(s);
    let question = provider::Question {
        text: if input.text.trim().is_empty() {
            "简要识别画面主要内容，保留关键文字或编号，看不清的部分请说明。用一两句话回答，不要使用 Markdown。"
        } else {
            &input.text
        },
        image: input.image.as_deref(),
        compose: task == Task::Compose,
    };
    let modeling = Instant::now();
    let result = provider::ask(&h.http, &access, &model, question).await;
    let duration = modeling.elapsed().as_millis() as u64;
    let mut s = h.state.lock().await;
    if !authorized(&s, &proof) {
        return denied();
    }
    s.phone.model_ms = Some(duration);
    match result {
        Ok(text) => {
            s.count += 1;
            s.phone.last_success = Some(auth::now());
            (StatusCode::OK, Json(json!({"answer":text})))
        }
        Err(e) => error(StatusCode::BAD_GATEWAY, &e),
    }
}

async fn health(State(h): State<Service>) -> Json<Value> {
    Json(json!({"service":"SiriBridge","instance":h.instance}))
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
    (StatusCode::OK, config)
}
async fn script(State(h): State<Service>) -> impl IntoResponse {
    let s = h.state.lock().await;
    let addr = &s.vault.address;
    if addr.is_empty() {
        return (StatusCode::NOT_FOUND, String::new());
    }
    (StatusCode::OK, SCRIPT.replace("__BRIDGE__", addr))
}
fn routes(h: Service) -> Router {
    Router::new()
        .route("/health", get(health))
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
    let Ok(socket) = TcpListener::bind(("127.0.0.1", PORT)).await else {
        return;
    };
    h.listening.store(true, Ordering::Relaxed);
    let _ = axum::serve(socket, routes(h.clone())).await;
    h.listening.store(false, Ordering::Relaxed);
}
