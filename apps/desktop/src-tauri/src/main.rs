#![forbid(unsafe_code)]
mod auth;
mod direct;
mod gateway;
mod memory;
mod options;
mod phone;
mod provider;

use direct::ddns;

use auth::Vault;
use serde::Serialize;
use std::{
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tauri::{
    Manager, State,
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
};
use tokio::sync::{Mutex, Semaphore, oneshot};

type Result<T> = std::result::Result<T, String>;
type Service = Arc<Hub>;
type Host<'a> = State<'a, Service>;
const PORT: u16 = 17841;
const BUSY: &str = "正在处理另一个请求，请稍后重试。";

struct Hub {
    http: reqwest::Client,
    state: Mutex<Live>,
    access: Semaphore,
    listening: AtomicBool,
    instance: String,
    ui: Option<tauri::AppHandle>,
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct ValidationStamp {
    identity: String,
    model: String,
    images: bool,
}
impl ValidationStamp {
    fn for_vault(v: &Vault, images: bool) -> Option<Self> {
        if let Some(p) = v.config.active().ok()? {
            return Some(Self {
                identity: p.endpoint.id.clone(),
                model: p.endpoint.model.clone(),
                images: p.endpoint.images,
            });
        }
        let reg = v.current()?;
        if !v.credentials()?.allowed() || v.model.is_empty() {
            return None;
        }
        Some(Self {
            identity: reg.id.clone(),
            model: v.model.clone(),
            images,
        })
    }
}

#[derive(Default)]
struct Live {
    vault: Vault,
    vault_error: Option<String>,
    login: Option<oneshot::Sender<()>>,
    models: Vec<provider::Model>,
    verified: bool,
    latency: Option<u64>,
    count: u32,
    phone: phone::Pairing,
    direct: direct::Runtime,
    ddns: ddns::Runtime,
}
impl Live {
    fn restore(&mut self) {
        let Some(saved) = &self.vault.validated else {
            return;
        };
        let Some(current) = ValidationStamp::for_vault(&self.vault, saved.images) else {
            return;
        };
        if current.identity != saved.identity || current.model != saved.model {
            return;
        }
        self.verified = true;
        if self.vault.config.settings.route.is_empty() {
            self.models = vec![provider::Model {
                id: saved.model.clone(),
                name: saved.model.clone(),
                images: saved.images,
            }];
        }
    }
    fn store(&mut self, next: Vault) -> Result<()> {
        if let Some(e) = &self.vault_error {
            return Err(e.clone());
        }
        next.save()?;
        self.vault = next;
        Ok(())
    }
    fn reset_runtime(&mut self) {
        self.verified = false;
        self.models.clear();
        self.latency = None;
        self.count = 0;
        self.phone = phone::Pairing::default();
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    error: Option<String>,
    accounts: Vec<String>,
    active: Option<usize>,
    signed_in: bool,
    external: bool,
    route_label: String,
    plan: bool,
    waiting: bool,
    verified: bool,
    welcome: bool,
    models: Vec<provider::Model>,
    model: String,
    latency: Option<u64>,
    count: u32,
    phone: phone::Info,
    direct: direct::Status,
    ddns: ddns::Status,
}
#[tauri::command]
async fn status(h: Host<'_>) -> Result<Snapshot> {
    let s = h.state.lock().await;
    let vault = &s.vault;
    let accounts = vault
        .accounts
        .iter()
        .enumerate()
        .map(|(i, r)| format!("{} · {}", r.label, i + 1))
        .collect();
    Ok(Snapshot {
        error: s.vault_error.clone(),
        accounts,
        active: vault.active,
        signed_in: vault.credentials().is_some(),
        external: !vault.config.settings.route.is_empty(),
        route_label: vault.config.label(),
        plan: vault.credentials().is_some_and(|s| s.allowed()),
        waiting: s.login.is_some(),
        verified: s.verified,
        welcome: vault.credentials().is_some_and(|s| s.allowed()) && !vault.welcomed,
        models: s.models.clone(),
        model: vault.model.clone(),
        latency: s.latency,
        count: s.count,
        direct: direct::status(&s),
        ddns: ddns::status(&s),
        phone: phone::info(&s, h.listening.load(Ordering::Relaxed)),
    })
}

pub(crate) fn browse(url: &str) -> Result<()> {
    let ok = Command::new("/usr/bin/open")
        .arg(url)
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        Ok(())
    } else {
        Err("无法打开系统浏览器".into())
    }
}

#[tauri::command]
fn usage() -> Result<()> {
    browse("https://chatgpt.com/settings/usage")
}

#[tauri::command]
async fn welcome_seen(h: Host<'_>) -> Result<()> {
    let mut s = h.state.lock().await;
    let mut v = s.vault.clone();
    v.welcomed = true;
    s.store(v)
}

#[tauri::command]
async fn cancel_login(h: Host<'_>) -> Result<()> {
    let mut s = h.state.lock().await;
    if let Some(stop) = s.login.take() {
        let _ = stop.send(());
    }
    Ok(())
}

#[tauri::command]
async fn connect(h: Host<'_>, account: Option<usize>) -> Result<()> {
    let _gate = h.access.try_acquire().map_err(|_| BUSY)?;
    let (stop, canceled) = oneshot::channel();
    let (host, previous, consent) = {
        let mut s = h.state.lock().await;
        let v = s.vault.clone();
        let previous = match account {
            Some(i) => {
                let reg = v.accounts.get(i).ok_or("未找到此账号")?;
                Some((reg.id.clone(), reg.sub.clone()))
            }
            None => None,
        };
        let consent = account.is_some()
            && v.active == account
            && v.credentials().is_some_and(|s| !s.allowed());
        let host = v.host.clone();
        s.store(v)?;
        s.login = Some(stop);
        (host, previous, consent)
    };
    let result = tokio::select! {
        _ = canceled=>Err("登录已取消。".into()),
        r=auth::login(&h.http,&host,previous,consent)=>r
    };
    {
        let mut s = h.state.lock().await;
        if s.login.take().is_none() {
            return Err("登录已取消。".into());
        }
        let mut v = s.vault.clone();
        v.install(result?)?;
        s.store(v)?;
        s.reset_runtime();
        if !s.vault.credentials().is_some_and(|c| c.allowed()) {
            return Ok(());
        }
    }
    load_models(&h).await
}

async fn load_models(h: &Hub) -> Result<()> {
    let access = h.state.lock().await.vault.access(&h.http).await?;
    let models = provider::models(&h.http, &access).await?;
    let mut s = h.state.lock().await;
    if !models.iter().any(|m| m.id == s.vault.model) {
        let mut v = s.vault.clone();
        v.model = models[0].id.clone();
        if v.config.settings.route.is_empty() {
            v.validated = None;
            s.verified = false;
            s.phone.clear();
        }
        s.store(v)?;
    }
    s.models = models;
    Ok(())
}
#[tauri::command]
async fn refresh_models(h: Host<'_>) -> Result<()> {
    let _gate = h.access.try_acquire().map_err(|_| BUSY)?;
    load_models(&h).await
}
#[tauri::command]
async fn select_model(h: Host<'_>, model: String) -> Result<()> {
    let _gate = h.access.try_acquire().map_err(|_| BUSY)?;
    let mut s = h.state.lock().await;
    if !s.models.iter().any(|m| m.id == model) {
        return Err("模型不在当前账号列表中。".into());
    }
    let mut v = s.vault.clone();
    v.model = model;
    v.validated = None;
    s.store(v)?;
    s.phone.clear();
    s.verified = false;
    s.latency = None;
    Ok(())
}

#[tauri::command]
async fn test_plan(h: Host<'_>) -> Result<String> {
    let _gate = h.access.try_acquire().map_err(|_| BUSY)?;
    let external = h.state.lock().await.vault.config.active()?.cloned();
    if external.is_none() && h.state.lock().await.models.is_empty() {
        load_models(&h).await?
    }
    {
        let mut s = h.state.lock().await;
        s.verified = false;
        if s.vault.validated.is_some() {
            let mut v = s.vault.clone();
            v.validated = None;
            s.store(v)?;
        }
    }
    let start = Instant::now();
    let defaults = options::Settings::default();
    let probe = provider::Question::probe(&defaults);
    let reply = if let Some(p) = &external {
        gateway::ask(&h.http, p, &probe).await?
    } else {
        let (access, model) = {
            let mut s = h.state.lock().await;
            (s.vault.access(&h.http).await?, s.vault.model.clone())
        };
        provider::ask(&h.http, &access, &model, &probe).await?
    };
    let mut s = h.state.lock().await;
    let mut v = s.vault.clone();
    let images = s.models.iter().any(|m| m.id == v.model && m.images);
    v.validated = ValidationStamp::for_vault(&v, images);
    s.store(v)?;
    s.verified = true;
    s.latency = Some(start.elapsed().as_millis() as u64);
    s.count += 1;
    Ok(reply.answer.chars().take(160).collect())
}

#[tauri::command]
async fn disconnect(h: Host<'_>) -> Result<()> {
    let _gate = h.access.try_acquire().map_err(|_| BUSY)?;
    let mut s = h.state.lock().await;
    let mut v = s.vault.clone();
    let Some(i) = v.active else { return Ok(()) };
    let revoked = auth::revoke(&h.http, &v.accounts[i]).await;
    v.accounts[i].session = None;
    v.active = None;
    v.forget_devices();
    v.model.clear();
    v.validated = None;
    s.reset_runtime();
    s.store(v)?;
    if !revoked {
        return Err("已清除本地凭证。未能确认远端撤销，请在 ChatGPT 安全设置中断开应用。".into());
    }
    Ok(())
}

fn present(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}
fn main() {
    let app = tauri::Builder::default()
        .setup(|app| {
            let mut live = Live::default();
            match Vault::load() {
                Ok(v) => live.vault = v,
                Err(e) => live.vault_error = Some(e),
            }
            live.restore();
            let h = Arc::new(Hub {
                http: reqwest::Client::builder()
                    .user_agent(concat!("SiriBridge/", env!("CARGO_PKG_VERSION")))
                    .redirect(reqwest::redirect::Policy::none())
                    .connect_timeout(Duration::from_secs(12))
                    .timeout(Duration::from_secs(65))
                    .build()?,
                state: Mutex::new(live),
                access: Semaphore::new(1),
                listening: AtomicBool::new(false),
                instance: uuid::Uuid::new_v4().to_string(),
                ui: Some(app.handle().clone()),
            });
            app.manage(h.clone());
            tauri::async_runtime::spawn(direct::run(h.clone()));
            tauri::async_runtime::spawn(ddns::run(h.clone()));
            tauri::async_runtime::spawn(phone::serve(h));
            let show = MenuItem::with_id(app, "show", "打开 SiriBridge", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "退出并停止服务", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &quit])?;
            TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .menu(&menu)
                .tooltip("SiriBridge")
                .on_menu_event(|app, e| match e.id.as_ref() {
                    "show" => present(app),
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app)?;
            Ok(())
        })
        .on_window_event(|w, e| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close();
                let _ = w.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            status,
            connect,
            cancel_login,
            disconnect,
            usage,
            welcome_seen,
            refresh_models,
            select_model,
            test_plan,
            ddns::ddns_probe,
            ddns::ddns_preview,
            ddns::ddns_enable,
            ddns::ddns_sync,
            ddns::ddns_stop,
            direct::lan_targets,
            direct::direct_preview,
            direct::direct_enable,
            direct::direct_disable,
            direct::subscriber_agreement,
            phone::configure,
            phone::pair,
            phone::network_qr,
            phone::decide,
            phone::unpair,
            phone::check_only,
            phone::clear_sessions,
            options::settings,
            options::save_settings,
            options::put_profile,
            options::delete_profile,
            options::profile_models,
            options::balance,
            phone::check_address
        ])
        .build(tauri::generate_context!())
        .expect("SiriBridge failed to start");
    app.run(|handle, event| {
        if let tauri::RunEvent::Reopen { .. } = event {
            present(handle)
        }
    });
}
