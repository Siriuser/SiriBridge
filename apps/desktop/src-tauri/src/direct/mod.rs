//! A domain, one HTTPS listener and automatic certificate renewal.
//! Optional AliDNS updates have a separate lifecycle from this listener.
mod cert;
pub mod ddns;
mod physical;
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
use tokio::{
    net::{TcpListener, lookup_host},
    time::{sleep, timeout},
};
const BUSY: &str = "证书操作尚未完成，请稍候。";
const STALE: &str = "请重新确认直连地址。";
const INVALID: &str =
    "请输入域名或 HTTPS 地址，例如 https://siri.example.com。请勿添加路径、账号或参数。";

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Form {
    zone: String,
    rr: String,
    public_port: u16,
    local_port: u16,
}
impl Form {
    fn host(&self) -> String {
        format!("{}.{}", self.rr, self.zone)
    }
    fn origin(&self) -> String {
        if self.public_port == 443 {
            format!("https://{}", self.host())
        } else {
            format!("https://{}:{}", self.host(), self.public_port)
        }
    }
    fn parse(input: &str) -> Result<Self> {
        let raw = input.trim();
        let addr = if raw.contains("://") {
            raw.to_owned()
        } else {
            format!("https://{raw}")
        };
        let url = url::Url::parse(&addr).map_err(|_| INVALID)?;
        let name = url.domain().ok_or(INVALID)?;
        let (rr, zone) = name.split_once('.').ok_or(INVALID)?;
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port() == Some(0)
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || addr.contains(['@', '\\', '%'])
            || addr.chars().any(char::is_whitespace)
            || name.len() > 253
            || name.ends_with(".ts.net")
            || name.ends_with(".local")
            || !name.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            return Err(INVALID.into());
        }
        Ok(Self {
            zone: zone.to_owned(),
            rr: rr.to_owned(),
            public_port: url.port().unwrap_or(443),
            local_port: 8443,
        })
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    form: Form,
    pub enabled: bool,
    pub install: String,
    cert: Option<cert::Bundle>,
    account: Option<String>,
    retry_after: u64,
}
impl Config {
    fn for_form(form: Form, saved: Option<&Config>) -> Result<Self> {
        if let Some(old) = saved.filter(|old| old.form.host() == form.host()) {
            let mut next = old.clone();
            next.form = form;
            next.retry_after = 0;
            return Ok(next);
        }
        Ok(Self {
            form,
            enabled: false,
            install: auth::random()?,
            cert: None,
            account: saved.and_then(|c| c.account.clone()),
            retry_after: 0,
        })
    }
    pub fn host_matches(&self, host: &str) -> bool {
        self.enabled && host.eq_ignore_ascii_case(&self.form.origin()["https://".len()..])
    }
    fn due(&self) -> bool {
        self.retry_after <= auth::now()
            && self.cert.as_ref().is_none_or(|b| b.renew_at <= auth::now())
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

#[derive(Default)]
pub struct Runtime {
    listener: Option<server::Listener>,
    busy: bool,
    issue: Option<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    enabled: bool,
    listening: bool,
    busy: bool,
    issue: Option<String>,
    address: String,
    local_port: u16,
    expires: u64,
    renew_at: u64,
}
pub fn status(s: &Live) -> Status {
    let c = s.vault.direct.as_ref();
    Status {
        enabled: s.vault.public(),
        listening: s
            .direct
            .listener
            .as_ref()
            .is_some_and(server::Listener::running),
        busy: s.direct.busy,
        issue: s.direct.issue.clone(),
        address: c.map(|c| c.form.origin()).unwrap_or_default(),
        local_port: c.map(|c| c.form.local_port).unwrap_or(8443),
        expires: c.and_then(|c| c.cert.as_ref()).map_or(0, |b| b.expires),
        renew_at: c.and_then(|c| c.cert.as_ref()).map_or(0, |b| b.renew_at),
    }
}

fn public_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !ip.is_loopback()
        && !ip.is_private()
        && !ip.is_link_local()
        && !ip.is_documentation()
        && a > 0
        && a < 224
        && !(a == 100 && (64..128).contains(&b))
        && !(a == 198 && (18..20).contains(&b))
        && !(a == 192 && b == 0 && c == 0)
        && !(a == 192 && b == 88 && c == 99)
}

fn dns_warning(ips: &[Ipv4Addr]) -> Option<&'static str> {
    if ips
        .iter()
        .any(|ip| matches!(ip.octets(), [198, 18 | 19, _, _]))
    {
        Some(
            "本机返回了保留地址，可能来自 Clash 的 Fake-IP。请用云解析控制台或 DDNS 只读预检核对目标 A 记录。",
        )
    } else if ips.iter().any(|ip| !public_ipv4(*ip)) {
        Some("本机返回了非公网地址。请在云解析控制台核对目标 A 记录。")
    } else {
        None
    }
}

#[derive(Serialize)]
pub struct Preview {
    address: String,
    ips: Vec<Ipv4Addr>,
    warning: Option<&'static str>,
    interface: Option<String>,
}
#[tauri::command]
pub async fn direct_preview(address: String) -> Result<Preview> {
    let form = Form::parse(&address)?;
    let host = form.host();
    let answers = timeout(Duration::from_secs(5), lookup_host((host.as_str(), 443))).await;
    let mut ips = answers
        .ok()
        .and_then(|v| v.ok())
        .into_iter()
        .flatten()
        .filter_map(|v| match v.ip() {
            std::net::IpAddr::V4(ip) => Some(ip),
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut interface = None;
    if (ips.is_empty() || dns_warning(&ips).is_some())
        && let Ok(path) = physical::Path::current().await
        && let Ok(real) = path.lookup(&host).await
    {
        ips = real;
        interface = Some(path.name);
    }
    ips.sort();
    ips.dedup();
    if ips.is_empty() {
        return Err("未查询到 IPv4 地址，请检查域名 A 记录。".into());
    }
    Ok(Preview {
        address: form.origin(),
        interface,
        warning: dns_warning(&ips),
        ips,
    })
}

async fn reserve(port: u16) -> Result<TcpListener> {
    if port == PORT || (port < 1024 && !(cfg!(test) && port == 0)) {
        return Err(STALE.into());
    }
    let ip = if cfg!(test) {
        Ipv4Addr::LOCALHOST
    } else {
        Ipv4Addr::UNSPECIFIED
    };
    TcpListener::bind((ip, port))
        .await
        .map_err(|_| "无法绑定 HTTPS 端口，请检查是否已占用。".into())
}
async fn checkpoint(h: &Service, c: &Config) -> Result<()> {
    let mut s = h.state.lock().await;
    let mut v = s.vault.clone();
    v.direct = Some(c.clone());
    s.store(v)
}
async fn activate(h: &Service, mut c: Config) -> Result<()> {
    let socket = reserve(c.form.local_port).await?;
    let host = c.form.host();
    let listener = server::Listener::start(socket, h.clone(), host.clone());
    cert::ensure(h, &listener.control, &mut c).await?;
    let key = c.cert.as_ref().ok_or(STALE)?.acceptor(&host)?;
    let _gate = h.access.try_acquire().map_err(|_| crate::BUSY)?;
    let mut s = h.state.lock().await;
    let mut v = s.vault.clone();
    v.direct = Some(c);
    v.switch(true)?;
    s.store(v)?;
    s.phone = Pairing::default();
    listener.control.normal(Some(key));
    s.direct.listener = Some(listener);
    Ok(())
}
#[tauri::command]
pub async fn direct_enable(h: Host<'_>, address: String, agree: bool) -> Result<()> {
    if !agree {
        return Err("请确认域名和订户协议。".into());
    }
    let c = {
        let mut s = h.state.lock().await;
        if s.vault.public() || s.direct.busy {
            return Err(BUSY.into());
        }
        let c = Config::for_form(Form::parse(&address)?, s.vault.direct.as_ref())?;
        s.direct.busy = true;
        s.direct.issue = None;
        c
    };
    let result = activate(&h, c).await;
    let mut s = h.state.lock().await;
    s.direct.busy = false;
    s.direct.issue = result.as_ref().err().cloned();
    result
}

#[tauri::command]
pub async fn direct_disable(h: Host<'_>) -> Result<()> {
    disable(&h).await
}
async fn disable(h: &Service) -> Result<()> {
    let _gate = h.access.try_acquire().map_err(|_| crate::BUSY)?;
    let mut s = h.state.lock().await;
    if s.direct.busy {
        return Err(BUSY.into());
    }
    if !s.vault.public() {
        return Ok(());
    }
    let mut v = s.vault.clone();
    v.switch(false)?;
    s.store(v)?;
    s.direct = Runtime::default();
    s.phone = Pairing::default();
    Ok(())
}
#[tauri::command]
pub fn subscriber_agreement() -> Result<()> {
    crate::browse("https://letsencrypt.org/repository/")
}

async fn maintain(h: &Service, c: &mut Config) -> Result<()> {
    let host = c.form.host();
    let control = {
        let mut s = h.state.lock().await;
        if s.direct.listener.is_none() {
            let socket = reserve(c.form.local_port).await?;
            s.direct.listener = Some(server::Listener::start(socket, h.clone(), host.clone()));
        }
        s.direct.listener.as_ref().ok_or(STALE)?.control.clone()
    };
    control.normal(c.cert.as_ref().and_then(|b| b.acceptor(&host).ok()));
    if c.due() {
        cert::ensure(h, &control, c).await?;
    }
    control.normal(Some(c.cert.as_ref().ok_or(STALE)?.acceptor(&host)?));
    Ok(())
}
pub async fn run(h: Service) {
    loop {
        let next = {
            let mut s = h.state.lock().await;
            if let Some(c) = s.vault.direct.clone().filter(|c| {
                c.enabled
                    && !s.direct.busy
                    && (c.due()
                        || s.direct.listener.is_none()
                        || c.cert.as_ref().is_none_or(|b| b.expires <= auth::now()))
            }) {
                s.direct.busy = true;
                Some(c)
            } else {
                None
            }
        };
        if let Some(mut c) = next {
            let result = maintain(&h, &mut c).await;
            let mut s = h.state.lock().await;
            s.direct.busy = false;
            s.direct.issue = result.err();
        }
        sleep(Duration::from_secs(60)).await;
    }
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
