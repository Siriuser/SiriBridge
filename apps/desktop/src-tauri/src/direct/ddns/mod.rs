//! Optional DDNS. The user approves an exact A record and sees the proposed
//! address first. No credentials or configuration are exposed to the phone.
mod aliyun;
#[cfg(test)]
mod tests;

use super::{Form, physical::Path};
use crate::{Host, Live, Result, Service, auth};
use serde::{Deserialize, Serialize};
use std::{
    net::Ipv4Addr,
    time::{Duration, Instant},
};
use zeroize::Zeroize;

const BUSY: &str = "正在检查动态解析，请稍候。";
const CHANGED: &str = "别名、目标记录或地址已变化。请检查其他更新器，暂停后重新预检。";
const DISABLED: &str = "DDNS 未启用。";
const PERIOD: Duration = Duration::from_secs(300);

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Keys {
    key_id: String,
    secret: String,
}
impl Drop for Keys {
    fn drop(&mut self) {
        self.key_id.zeroize();
        self.secret.zeroize();
    }
}
impl Keys {
    fn validate(&self) -> Result<()> {
        if self.key_id.is_empty()
            || self.key_id.len() > 128
            || !self
                .key_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || self.secret.is_empty()
            || self.secret.len() > 256
            || !self.secret.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err("请填写阿里云 AccessKey ID 和 AccessKey Secret。".into());
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    enabled: bool,
    service: String,
    keys: Keys,
    record: aliyun::Record,
    updated_at: u64,
}

#[derive(Default)]
pub struct Runtime {
    busy: bool,
    checked_at: u64,
    attempted: Option<Instant>,
    interface: Option<String>,
    issue: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    enabled: bool,
    service: String,
    target: String,
    ip: Option<Ipv4Addr>,
    interface: Option<String>,
    checked_at: u64,
    updated_at: u64,
    issue: Option<String>,
    busy: bool,
}
pub fn status(s: &Live) -> Status {
    let c = s.vault.ddns.as_ref();
    Status {
        enabled: c.is_some_and(|v| v.enabled),
        service: c.map(|v| v.service.clone()).unwrap_or_default(),
        target: c.map(|v| v.record.host.clone()).unwrap_or_default(),
        ip: c.map(|v| v.record.ip),
        interface: s.ddns.interface.clone(),
        checked_at: s.ddns.checked_at,
        updated_at: c.map_or(0, |v| v.updated_at),
        issue: s.ddns.issue.clone(),
        busy: s.ddns.busy,
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    interface: String,
    service: String,
    target: String,
    record_id: String,
    current_ip: Ipv4Addr,
    public_ip: Ipv4Addr,
}

struct Link {
    path: Path,
    http: reqwest::Client,
}

async fn path() -> Result<Path> {
    #[cfg(test)]
    {
        Ok(Path::loopback())
    }
    #[cfg(not(test))]
    {
        Path::current().await
    }
}

impl Link {
    async fn open() -> Result<Self> {
        let path = path().await?;
        let http = path.client()?;
        Ok(Self { path, http })
    }
    async fn check(&self) -> Result<()> {
        self.path.confirm(&path().await?)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Probe {
    interface: String,
    public_ip: Ipv4Addr,
}

// Does not use the keychain or contact AliDNS.
#[tauri::command]
pub async fn ddns_probe() -> Result<Probe> {
    let link = Link::open().await?;
    let public_ip = aliyun::public_ip(&link.http).await?;
    link.check().await?;
    Ok(Probe {
        interface: link.path.name,
        public_ip,
    })
}
async fn inspect(service: &str, keys: &Keys) -> Result<(Link, aliyun::Record, Ipv4Addr)> {
    let link = Link::open().await?;
    let ip = aliyun::public_ip(&link.http).await?;
    let record = aliyun::read(&link.http, keys, service).await?;
    link.check().await?;
    Ok((link, record, ip))
}
async fn prepare(
    h: &Service,
    address: &str,
    keys: Option<Keys>,
) -> Result<(Preview, Config, Link)> {
    let service = Form::parse(address)?.host();
    let (keys, previous) = {
        let s = h.state.lock().await;
        if let Some(e) = &s.vault_error {
            return Err(e.clone());
        }
        let saved = s.vault.ddns.as_ref();
        if saved.is_some_and(|c| c.enabled) {
            return Err("请先暂停正在运行的 DDNS。".into());
        }
        let keys = keys
            .or_else(|| saved.map(|c| c.keys.clone()))
            .ok_or("请填写阿里云密钥。")?;
        (keys, saved.map(|c| (c.record.id.clone(), c.updated_at)))
    };
    keys.validate()?;
    let (link, record, public_ip) = inspect(&service, &keys).await?;
    let preview = Preview {
        interface: link.path.name.clone(),
        service: service.clone(),
        target: record.host.clone(),
        record_id: record.id.clone(),
        current_ip: record.ip,
        public_ip,
    };
    let updated_at = previous
        .filter(|(id, _)| id == &record.id)
        .map_or(0, |(_, at)| at);
    Ok((
        preview,
        Config {
            enabled: true,
            service,
            keys,
            record,
            updated_at,
        },
        link,
    ))
}

#[tauri::command]
pub async fn ddns_preview(h: Host<'_>, address: String, keys: Option<Keys>) -> Result<Preview> {
    Ok(prepare(&h, &address, keys).await?.0)
}

fn save(s: &mut Live, c: Option<Config>) -> Result<()> {
    let mut v = s.vault.clone();
    v.ddns = c;
    s.store(v)
}

async fn apply(h: &Service, mut c: Config, ip: Ipv4Addr, link: Link) -> Result<()> {
    if c.record.ip != ip {
        link.check().await?;
        aliyun::update(&link.http, &c.keys, &c.record, ip).await?;
        c.record.ip = ip;
        c.updated_at = auth::now();
    }
    let mut s = h.state.lock().await;
    if s.vault
        .ddns
        .as_ref()
        .is_none_or(|saved| saved.record != c.record)
    {
        save(&mut s, Some(c))?;
    }
    s.ddns.interface = Some(link.path.name);
    s.ddns.checked_at = auth::now();
    Ok(())
}

async fn enable(h: &Service, address: &str, keys: Option<Keys>, expected: Preview) -> Result<()> {
    let (fresh, c, link) = prepare(h, address, keys).await?;
    if fresh != expected {
        return Err("预检结果已变化，请重新检查后再启用。".into());
    }
    // Persist consent before any write, so a locked Keychain cannot
    // cause a one-off remote update without a saved updater.
    save(&mut *h.state.lock().await, Some(c.clone()))?;
    apply(h, c, fresh.public_ip, link).await
}

async fn refresh(h: &Service, mut c: Config) -> Result<()> {
    let (link, now, ip) = inspect(&c.service, &c.keys).await?;
    // A different alias target, a replaced record or an unexpected external
    // update must never silently transfer write permission to another record.
    if now.host != c.record.host || now.id != c.record.id || (now.ip != c.record.ip && now.ip != ip)
    {
        return Err(CHANGED.into());
    }
    c.record = now;
    apply(h, c, ip, link).await
}

// Reserve only the DDNS job, never block Siri or certificate renewal on HTTP.
async fn finish(h: &Service, result: Result<()>) -> Result<()> {
    let mut s = h.state.lock().await;
    s.ddns.busy = false;
    if s.vault.ddns.as_ref().is_some_and(|c| c.enabled) {
        s.ddns.attempted = Some(Instant::now());
        s.ddns.issue = result.as_ref().err().cloned();
    }
    result
}
async fn start(h: &Service, address: &str, keys: Option<Keys>, expected: Preview) -> Result<()> {
    {
        let mut s = h.state.lock().await;
        if s.ddns.busy {
            return Err(BUSY.into());
        }
        s.ddns.busy = true;
    }
    let result = enable(h, address, keys, expected).await;
    finish(h, result).await
}
#[tauri::command]
pub async fn ddns_enable(
    h: Host<'_>,
    address: String,
    keys: Option<Keys>,
    expected: Preview,
) -> Result<()> {
    start(&h, &address, keys, expected).await
}

async fn sync(h: &Service, manual: bool) -> Result<()> {
    let c = {
        let mut s = h.state.lock().await;
        if s.ddns.busy {
            return Err(BUSY.into());
        }
        let Some(c) = s.vault.ddns.as_ref().filter(|c| c.enabled) else {
            return if manual { Err(DISABLED.into()) } else { Ok(()) };
        };
        if !manual && s.ddns.attempted.is_some_and(|t| t.elapsed() < PERIOD) {
            return Ok(());
        }
        let c = c.clone();
        s.ddns.busy = true;
        c
    };
    let result = refresh(h, c).await;
    finish(h, result).await
}

#[tauri::command]
pub async fn ddns_sync(h: Host<'_>) -> Result<()> {
    sync(&h, true).await
}

async fn stop(h: &Service, forget: bool) -> Result<()> {
    let mut s = h.state.lock().await;
    if s.ddns.busy {
        return Err(BUSY.into());
    }
    let next = if forget {
        None
    } else {
        s.vault.ddns.clone().map(|mut c| {
            c.enabled = false;
            c
        })
    };
    save(&mut s, next)?;
    s.ddns = Runtime::default();
    Ok(())
}

#[tauri::command]
pub async fn ddns_stop(h: Host<'_>, forget: bool) -> Result<()> {
    stop(&h, forget).await
}

pub async fn run(h: Service) {
    loop {
        let _ = sync(&h, false).await;
        tokio::time::sleep(Duration::from_secs(15)).await;
    }
}
