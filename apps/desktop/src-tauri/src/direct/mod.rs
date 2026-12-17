//! The desktop owns the only cloud credentials. Setup begins with a read-only
//! preview. A single background job maintains one confirmed A record.
mod cert;
mod dns;
mod server;
#[cfg(test)]
mod tests;

use crate::{
    Host, Live, PORT, Result, Service,
    auth::{self, Vault},
    phone::Pairing,
};
use serde::{Deserialize, Serialize};
use std::{net::Ipv4Addr, time::Duration};
use tokio::{net::TcpListener, time::sleep};
use uuid::Uuid;

const BUSY: &str = "正在检查 DNS 或证书，请稍候。";
const BIND: &str = "HTTPS 监听端口被占用或无法绑定，请改用空闲端口。";
const STALE: &str = "配置已变化或预检已过期，请重新预检。";
const PERIOD: u64 = 300;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Form {
    zone: String,
    rr: String,
    public_port: u16,
    local_port: u16,
    key_id: String,
    secret: String,
}
impl Form {
    fn host(&self) -> String {
        format!("{}.{}", self.rr, self.zone)
    }
    fn origin(&self) -> String {
        let h = self.host();
        if self.public_port == 443 {
            format!("https://{h}")
        } else {
            format!("https://{h}:{}", self.public_port)
        }
    }
    fn normalize(mut self) -> Result<Self> {
        self.zone = self.zone.trim().trim_end_matches('.').to_ascii_lowercase();
        self.rr = self.rr.trim().to_ascii_lowercase();
        let domain = self.host();
        if !self.zone.contains('.')
            || domain.len() > 232
            || domain.ends_with(".ts.net")
            || domain.split('.').any(|s| {
                s.is_empty()
                    || s.len() > 63
                    || s.starts_with('-')
                    || s.ends_with('-')
                    || !s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            || !domain
                .rsplit('.')
                .next()
                .is_some_and(|s| s.bytes().any(|c| c.is_ascii_alphabetic()))
            || self.rr.contains('.')
        {
            return Err("请填阿里云托管的域名和一个独立主机名，例如 example.com 和 siri。".into());
        }
        if self.public_port == 0 || self.local_port < 1024 || self.local_port == PORT {
            return Err("请检查公网端口，Mac 监听端口需大于 1023 且不能占用本机控制端口。".into());
        }
        if self.key_id.len() > 128
            || self.key_id.is_empty()
            || !self
                .key_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || self.secret.is_empty()
            || self.secret.len() > 256
            || !self.secret.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err("请在 Mac 输入阿里云 RAM AccessKey ID 和 Secret。".into());
        }
        Ok(self)
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    form: Form,
    pub enabled: bool,
    pub install: String,
    record: Option<dns::Record>,
    cert: Option<cert::Bundle>,
    account: Option<String>,
    pending_txt: Option<String>,
    retry_after: u64,
}
impl Config {
    fn due(&self) -> bool {
        self.cert.as_ref().is_none_or(|b| b.renew_at <= auth::now())
    }
    pub fn host_matches(&self, host: &str) -> bool {
        self.enabled && host.eq_ignore_ascii_case(&self.form.origin()["https://".len()..])
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Other {
    address: String,
    paired: Option<String>,
}

impl Vault {
    pub fn public(&self) -> bool {
        self.direct.as_ref().is_some_and(|c| c.enabled)
    }
    pub fn forget_devices(&mut self) {
        self.paired = None;
        self.other.paired = None;
    }
    // The phone's storage is scoped by authority. Never reuse a device proof
    // from a different domain. A disabled route is not authorized for requests.
    fn switch(&mut self, enable: bool) -> Result<()> {
        if self.public() == enable {
            return Ok(());
        }
        let cfg = self.direct.as_mut().ok_or(STALE)?;
        let old = std::mem::take(&mut self.other);
        let target = if enable {
            cfg.form.origin()
        } else {
            old.address.clone()
        };
        self.other = Other {
            address: std::mem::replace(&mut self.address, target),
            paired: self.paired.take(),
        };
        if self.address == old.address && !self.address.is_empty() {
            self.paired = old.paired;
        }
        cfg.enabled = enable;
        Ok(())
    }
}

struct Plan {
    cfg: Config,
    ip: Ipv4Addr,
    until: u64,
    id: String,
}

#[derive(Default)]
pub struct Runtime {
    preview: Option<Plan>,
    listener: Option<server::Listener>,
    busy: bool,
    phase: String,
    issue: Option<String>,
    last_checked: u64,
    next_check: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    enabled: bool,
    configured: bool,
    listening: bool,
    busy: bool,
    phase: String,
    issue: Option<String>,
    last_checked: u64,
    zone: String,
    rr: String,
    public_port: u16,
    local_port: u16,
    ipv4: Option<Ipv4Addr>,
    expires: u64,
    renew_at: u64,
}

pub fn status(s: &Live) -> Status {
    let d = &s.direct;
    let c = s.vault.direct.as_ref();
    Status {
        enabled: s.vault.public(),
        configured: c.is_some(),
        listening: d.listener.as_ref().is_some_and(server::Listener::running),
        busy: d.busy,
        phase: d.phase.clone(),
        issue: d.issue.clone(),
        last_checked: d.last_checked,
        zone: c.map(|c| c.form.zone.clone()).unwrap_or_default(),
        rr: c.map_or_else(|| "siri".to_owned(), |c| c.form.rr.clone()),
        local_port: c.map_or(8443, |c| c.form.local_port),
        public_port: c.map_or(8443, |c| c.form.public_port),
        ipv4: c.and_then(|c| c.record.as_ref()).map(|r| r.ip),
        expires: c.and_then(|c| c.cert.as_ref()).map_or(0, |b| b.expires),
        renew_at: c.and_then(|c| c.cert.as_ref()).map_or(0, |b| b.renew_at),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    id: String,
    address: String,
    ip: Ipv4Addr,
    before: Option<Ipv4Addr>,
    certificate_needed: bool,
}
async fn reserve(port: u16) -> Result<TcpListener> {
    let ip = if cfg!(test) {
        Ipv4Addr::LOCALHOST
    } else {
        Ipv4Addr::UNSPECIFIED
    };
    TcpListener::bind((ip, port)).await.map_err(|_| BIND.into())
}
async fn prepare(h: &Service, mut form: Form) -> Result<Preview> {
    let previous = h.state.lock().await.vault.direct.clone();
    if let Some(c) = &previous {
        if c.enabled {
            return Err("请先关闭 HTTPS 直连，再更换配置。".into());
        }
        if form.key_id.is_empty() && form.secret.is_empty() {
            if form.zone.trim().to_ascii_lowercase() != c.form.zone {
                return Err("更换托管域名时请重新输入对应 RAM 密钥。".into());
            }
            form.key_id = c.form.key_id.clone();
            form.secret = c.form.secret.clone();
        }
        if c.pending_txt.is_some() && (form.zone != c.form.zone || form.rr != c.form.rr) {
            return Err("旧证书的 TXT 还未清理，请先用原域名完成清理。".into());
        }
    }
    let f = form.normalize()?;
    let http = dns::client()?;
    let (ip, record) = tokio::try_join!(dns::public_ip(&http), dns::read(&http, &f))?;
    let mut cfg = Config {
        form: f,
        enabled: false,
        install: auth::random()?,
        record,
        cert: None,
        account: None,
        pending_txt: None,
        retry_after: 0,
    };
    if let Some(c) = previous {
        cfg.account = c.account;
        if cfg.form.host() == c.form.host() {
            cfg.install = c.install;
            cfg.cert = c.cert;
            cfg.pending_txt = c.pending_txt;
        }
    }
    let id = Uuid::new_v4().to_string();
    let preview = Preview {
        id: id.clone(),
        address: cfg.form.origin(),
        ip,
        before: cfg.record.as_ref().map(|r| r.ip),
        certificate_needed: cfg.due(),
    };
    h.state.lock().await.direct.preview = Some(Plan {
        cfg,
        ip,
        until: auth::now() + 900,
        id,
    });
    Ok(preview)
}

async fn report(h: &Service, phase: &str) {
    h.state.lock().await.direct.phase = phase.into();
}
async fn checkpoint(h: &Service, c: &Config) -> Result<()> {
    let mut s = h.state.lock().await;
    let mut v = s.vault.clone();
    v.direct = Some(c.clone());
    s.store(v)
}
async fn begin(h: &Service, phase: &str) -> Result<()> {
    let mut s = h.state.lock().await;
    if s.direct.busy {
        return Err(BUSY.into());
    }
    s.direct.busy = true;
    s.direct.phase = phase.into();
    s.direct.issue = None;
    Ok(())
}
async fn end<T>(h: &Service, result: Result<T>) -> Result<T> {
    let mut s = h.state.lock().await;
    s.direct.busy = false;
    s.direct.phase.clear();
    s.direct.issue = result.as_ref().err().cloned();
    if s.vault.public() {
        s.direct.next_check = auth::now() + PERIOD;
    }
    result
}
#[tauri::command]
pub async fn direct_preview(h: Host<'_>, form: Form, consent: bool) -> Result<Preview> {
    if !consent {
        return Err("请确认公网地址检测范围。".into());
    }
    begin(&h, "正在核对公网 IPv4 和 DNS 记录").await?;
    h.state.lock().await.direct.preview = None;
    let result = prepare(&h, form).await;
    end(&h, result).await
}

async fn activate(h: &Service, id: &str) -> Result<()> {
    let plan = h.state.lock().await.direct.preview.take().ok_or(STALE)?;
    if plan.id != id || plan.until <= auth::now() {
        return Err(STALE.into());
    }
    let mut c = plan.cfg;
    // Fail before any cloud write if the selected port is already occupied.
    drop(
        TcpListener::bind((Ipv4Addr::LOCALHOST, c.form.local_port))
            .await
            .map_err(|_| BIND)?,
    );
    let http = dns::client()?;
    if dns::read(&http, &c.form).await? != c.record {
        return Err(dns::CHANGED.into());
    }
    checkpoint(h, &c).await?;
    cert::ensure(h, &http, &mut c).await?;
    let host = c.form.host();
    let tls = c.cert.as_ref().ok_or(STALE)?.acceptor(&host)?;
    report(h, "正在启用 HTTPS 并同步 A 记录").await;
    if dns::public_ip(&http).await? != plan.ip {
        return Err("公网 IPv4 在配置期间发生变化，请重新预检。".into());
    }
    let sock = reserve(c.form.local_port).await?;
    let _gate = h.access.try_acquire().map_err(|_| crate::BUSY)?;
    c.record = Some(dns::sync(&http, &c.form, c.record.as_ref(), plan.ip).await?);
    let mut s = h.state.lock().await;
    let mut v = s.vault.clone();
    v.direct = Some(c);
    v.switch(true)?;
    s.store(v)?;
    s.phone = Pairing::default();
    s.direct.listener = Some(server::Listener::start(sock, h.clone(), tls, host));
    s.direct.last_checked = auth::now();
    Ok(())
}
#[tauri::command]
pub async fn direct_enable(h: Host<'_>, id: String, agree: bool) -> Result<()> {
    if !agree {
        return Err("请先确认域名、发布地址和 Let's Encrypt 订户协议。".into());
    }
    begin(&h, "正在检查域名").await?;
    let result = activate(&h, &id).await;
    end(&h, result).await
}
#[tauri::command]
pub async fn direct_disable(h: Host<'_>, forget: bool) -> Result<()> {
    disable(&h, forget).await
}
async fn disable(h: &Service, forget: bool) -> Result<()> {
    let _gate = h.access.try_acquire().map_err(|_| crate::BUSY)?;
    let mut s = h.state.lock().await;
    if s.direct.busy {
        return Err(BUSY.into());
    }
    let mut v = s.vault.clone();
    let was = v.public();
    if was {
        v.switch(false)?;
    }
    if forget {
        if v.direct.as_ref().is_some_and(|c| c.pending_txt.is_some()) {
            return Err("仍有临时 TXT 待清理，请先恢复删除权限并重试。".into());
        }
        v.direct = None;
        v.other = Other::default();
    }
    s.store(v)?;
    s.direct = Runtime::default();
    if was {
        s.phone = Pairing::default();
    }
    Ok(())
}
#[tauri::command]
pub fn subscriber_agreement() -> Result<()> {
    crate::browse("https://letsencrypt.org/repository/")
}

async fn install_tls(h: &Service, c: &Config) -> Result<()> {
    let host = c.form.host();
    let tls = c.cert.as_ref().ok_or("尚未签发证书。")?.acceptor(&host)?;
    let mut s = h.state.lock().await;
    if let Some(current) = &s.direct.listener
        && current.running()
    {
        current.reload(tls);
    } else {
        let socket = reserve(c.form.local_port).await?;
        s.direct.listener = Some(server::Listener::start(socket, h.clone(), tls, host));
    }
    Ok(())
}

async fn maintain(h: &Service, mut c: Config) -> Result<()> {
    let http = dns::client()?;
    // Do not couple DNS errors to renewal or take down a valid listener.
    let ddns = async {
        let ip = dns::public_ip(&http).await?;
        if c.record.as_ref().is_none_or(|r| r.ip != ip) {
            c.record = Some(dns::sync(&http, &c.form, c.record.as_ref(), ip).await?);
            checkpoint(h, &c).await?;
        } else if dns::read(&http, &c.form).await? != c.record {
            return Err::<(), String>(dns::CHANGED.into());
        }
        h.state.lock().await.direct.last_checked = auth::now();
        Ok(())
    }
    .await;
    let renewal = cert::ensure(h, &http, &mut c).await;
    if c.cert.as_ref().is_none_or(|b| b.expires <= auth::now()) {
        h.state.lock().await.direct.listener = None;
    } else {
        install_tls(h, &c).await?;
    }
    renewal?;
    ddns
}

async fn tick(h: &Service, manual: bool) -> Result<()> {
    let c = {
        let mut s = h.state.lock().await;
        let now = auth::now();
        if s.direct.preview.as_ref().is_some_and(|p| p.until <= now) {
            s.direct.preview = None;
        }
        if !manual && (s.direct.busy || !s.vault.public() || s.direct.next_check > now) {
            return Ok(());
        }
        if s.direct.busy {
            return Err(BUSY.into());
        }
        let c = s
            .vault
            .direct
            .as_ref()
            .filter(|c| c.enabled)
            .ok_or("直连还未启用。")?
            .clone();
        s.direct.busy = true;
        s.direct.phase = "正在检查公网地址和续期时间".into();
        c
    };
    let result = maintain(h, c).await;
    end(h, result).await
}
#[tauri::command]
pub async fn direct_sync(h: Host<'_>) -> Result<()> {
    tick(&h, true).await
}

// A local hint for the router's forwarding target. Ignore VPN/tunnel devices.
#[tauri::command]
pub fn lan_targets() -> Vec<Ipv4Addr> {
    let Ok(data) = std::process::Command::new("/sbin/ifconfig")
        .arg("-a")
        .output()
    else {
        return vec![];
    };
    interface_targets(&String::from_utf8_lossy(&data.stdout))
}
fn interface_targets(s: &str) -> Vec<Ipv4Addr> {
    let mut targets = Vec::new();
    let mut lan = false;
    for line in s.lines() {
        if !line.starts_with(char::is_whitespace) {
            lan = line.split_once(':').is_some_and(|(name, _)| {
                name.strip_prefix("en")
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|v| v.is_ascii_digit()))
            });
        } else if lan
            && let Some(ip) = line
                .trim_start()
                .strip_prefix("inet ")
                .and_then(|s| s.split_whitespace().next())
                .and_then(|v| v.parse::<Ipv4Addr>().ok())
            && ip.is_private()
            && !targets.contains(&ip)
        {
            targets.push(ip);
        }
    }
    targets
}

pub async fn run(h: Service) {
    let existing = h.state.lock().await.vault.direct.clone();
    if let Some(c) = existing.filter(|c| c.enabled)
        && let Err(e) = install_tls(&h, &c).await
    {
        h.state.lock().await.direct.issue = Some(e);
    }
    loop {
        let _ = tick(&h, false).await;
        sleep(Duration::from_secs(15)).await;
    }
}
