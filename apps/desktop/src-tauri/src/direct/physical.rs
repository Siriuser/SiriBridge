//! macOS IPv4 egress for DDNS only. No system route, DNS or proxy changes.
//! A new client is scoped to one physical path per check, including DNS.
use super::public_ipv4;
use crate::Result;
use reqwest::{
    Client,
    dns::{Addrs, Name as HostName, Resolve, Resolving},
};
use simple_dns::{CLASS, Name, OPCODE, Packet, PacketFlag, Question, RCODE, TYPE, rdata::RData};
use socket2::{Domain, Socket, Type};
use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    num::NonZeroU32,
    process::Command,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpSocket, UdpSocket},
    time::timeout,
};

#[cfg(test)]
mod tests;

const OFFLINE: &str = "没有找到带 IPv4 默认路由的以太网或 Wi-Fi 网卡。请检查 Mac 网络连接。";
const NO_DNS: &str = "物理网卡没有可用的 IPv4 DNS 服务器，请检查当前网络的 DNS 设置。";
pub(super) const LOOKUP: &str = "物理网卡未能解析到公网 IPv4，请检查路由器的 DNS。";
const SWITCHED: &str = "检测期间网卡或网络发生变化，本轮未写入。请重新检查。";
const BIND: &str = "无法绑定物理网卡，未改用代理。";

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Path {
    pub name: String,
    index: NonZeroU32,
    source: Ipv4Addr,
    gateway: Ipv4Addr,
    dns: Vec<SocketAddr>,
}

fn output(tool: &str, args: &[&str]) -> String {
    Command::new(tool)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

fn usable(ip: Ipv4Addr) -> bool {
    public_ipv4(ip) || ip.is_private() || matches!(ip.octets(), [100, 64..=127, _, _])
}

// macOS lists unscoped defaults before per-interface ("I") routes in
// most configurations. Prefer the former explicitly, even under a utun.
fn select(routes: &str, interfaces: &str) -> Option<Path> {
    let mut options = vec![];
    for line in routes.lines() {
        let mut words = line.split_whitespace();
        if words.next() != Some("default") {
            continue;
        }
        let (Some(gateway), Some(flags), Some(name)) = (words.next(), words.next(), words.next())
        else {
            continue;
        };
        let Ok(gateway) = gateway.parse::<Ipv4Addr>() else {
            continue;
        };
        if !name
            .strip_prefix("en")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            || !usable(gateway)
            || !flags.contains('U')
            || !flags.contains('G')
            || flags.contains(['R', 'B'])
        {
            continue;
        }
        let mut lines = interfaces
            .lines()
            .skip_while(|l| l.split_once(':').is_none_or(|(n, _)| n != name));
        let Some(head) = lines.next() else {
            continue;
        };
        let Some(index) = head
            .split_whitespace()
            .skip_while(|w| *w != "index")
            .nth(1)
            .and_then(|s| s.parse().ok())
        else {
            continue;
        };
        let mut source = None;
        let mut active = false;
        for item in lines.take_while(|l| l.starts_with(char::is_whitespace)) {
            let mut parts = item.split_whitespace();
            match parts.next() {
                Some("inet") if source.is_none() => {
                    source = parts
                        .next()
                        .and_then(|v| v.parse().ok())
                        .filter(|v| usable(*v))
                }
                Some("status:") => active = parts.next() == Some("active"),
                _ => {}
            }
        }
        if active && let Some(source) = source {
            options.push((
                flags.contains('I'),
                Path {
                    name: name.to_owned(),
                    index,
                    source,
                    gateway,
                    dns: vec![],
                },
            ));
        }
    }
    options
        .into_iter()
        .min_by_key(|(scoped, _)| *scoped)
        .map(|(_, p)| p)
}

fn nameservers(name: &str, dhcp: &str, scoped: &str) -> Vec<SocketAddr> {
    let mut values = vec![];
    let mut add = |raw: &str| {
        if let Ok(ip) = raw.parse::<Ipv4Addr>()
            && usable(ip)
        {
            let addr = SocketAddr::from((ip, 53));
            if !values.contains(&addr) {
                values.push(addr);
            }
        }
    };
    for word in dhcp.split(|c: char| !c.is_ascii_digit() && c != '.') {
        add(word);
    }
    for entry in scoped.split("resolver #").skip(1) {
        if entry.lines().any(|line| {
            line.trim().starts_with("if_index") && line.trim_end().ends_with(&format!("({name})"))
        }) {
            for line in entry
                .lines()
                .map(str::trim)
                .filter(|v| v.starts_with("nameserver["))
            {
                if let Some((_, addr)) = line.split_once(':') {
                    add(addr.trim());
                }
            }
        }
    }
    values.truncate(3);
    values
}

fn detect() -> Result<Path> {
    let mut path = select(
        &output("/usr/sbin/netstat", &["-rn", "-f", "inet"]),
        &output("/sbin/ifconfig", &["-av"]),
    )
    .ok_or(OFFLINE)?;
    let dhcp = output(
        "/usr/sbin/ipconfig",
        &["getoption", &path.name, "domain_name_server"],
    );
    path.dns = nameservers(&path.name, &dhcp, &output("/usr/sbin/scutil", &["--dns"]));
    if path.dns.is_empty() {
        return Err(NO_DNS.into());
    }
    Ok(path)
}

impl Path {
    #[cfg(test)]
    pub fn loopback() -> Self {
        Self {
            name: "lo0".into(),
            index: NonZeroU32::MIN,
            source: Ipv4Addr::LOCALHOST,
            gateway: Ipv4Addr::LOCALHOST,
            dns: vec![],
        }
    }
    pub async fn current() -> Result<Self> {
        tokio::task::spawn_blocking(detect)
            .await
            .map_err(|_| OFFLINE)?
    }
    pub fn confirm(&self, other: &Self) -> Result<()> {
        if self != other {
            return Err(SWITCHED.into());
        }
        Ok(())
    }
    fn bound(&self, kind: Type) -> io::Result<Socket> {
        let s = Socket::new(Domain::IPV4, kind, None)?;
        s.bind_device_by_index_v4(Some(self.index))?;
        if s.device_index_v4()? != Some(self.index) {
            return Err(io::Error::other(BIND));
        }
        s.bind(&SocketAddr::from((self.source, 0)).into())?;
        s.set_nonblocking(true)?;
        Ok(s)
    }
    // Keep the original hostname for TLS and AliDNS request signing.
    // reqwest uses IP_BOUND_IF on macOS. Its usual getaddrinfo resolver
    // would still consult the tunnel, so supply a scoped resolver too.
    pub fn client(&self) -> Result<Client> {
        self.bound(Type::STREAM).map_err(|_| BIND)?;
        Client::builder()
            .no_proxy()
            .user_agent(concat!("SiriBridge/", env!("CARGO_PKG_VERSION")))
            .interface(&self.name)
            .local_address(IpAddr::V4(self.source))
            .dns_resolver(Arc::new(self.clone()))
            .https_only(!cfg!(test))
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(16))
            .build()
            .map_err(|_| BIND.into())
    }
    async fn udp(&self, dns: SocketAddr, data: &[u8]) -> io::Result<Vec<u8>> {
        let s = UdpSocket::from_std(self.bound(Type::DGRAM)?.into())?;
        s.connect(dns).await?;
        s.send(data).await?;
        let mut bytes = vec![0; 4096];
        let len = s.recv(&mut bytes).await?;
        bytes.truncate(len);
        Ok(bytes)
    }
    async fn tcp(&self, dns: SocketAddr, data: &[u8]) -> io::Result<Vec<u8>> {
        let s = TcpSocket::from_std_stream(self.bound(Type::STREAM)?.into());
        let mut stream = s.connect(dns).await?;
        stream.write_u16(data.len() as u16).await?;
        stream.write_all(data).await?;
        let size = stream.read_u16().await?;
        if size > 16384 {
            return Err(io::Error::other(LOOKUP));
        }
        let mut bytes = vec![0; size as usize];
        stream.read_exact(&mut bytes).await?;
        Ok(bytes)
    }
    pub async fn lookup(&self, host: &str) -> Result<Vec<Ipv4Addr>> {
        let mut bytes = [0; 2];
        getrandom::fill(&mut bytes).map_err(|_| LOOKUP)?;
        let id = u16::from_be_bytes(bytes);
        let mut query = Packet::new_query(id);
        query.set_flags(PacketFlag::RECURSION_DESIRED);
        query.questions.push(Question::new(
            Name::new(host).map_err(|_| LOOKUP)?,
            TYPE::A.into(),
            CLASS::IN.into(),
            false,
        ));
        let data = query.build_bytes_vec().map_err(|_| LOOKUP)?;
        for &dns in &self.dns {
            // Retry truncated, intercepted or missing replies over scoped TCP.
            for tcp in [false, true] {
                let attempt = async {
                    if tcp {
                        self.tcp(dns, &data).await
                    } else {
                        self.udp(dns, &data).await
                    }
                };
                if let Ok(Ok(reply)) = timeout(Duration::from_millis(1400), attempt).await
                    && let Some(ips) = answers(&reply, host, id)
                {
                    return Ok(ips);
                }
            }
        }
        Err(LOOKUP.into())
    }
}

fn answers(bytes: &[u8], host: &str, id: u16) -> Option<Vec<Ipv4Addr>> {
    let packet = Packet::parse(bytes).ok()?;
    let [q] = packet.questions.as_slice() else {
        return None;
    };
    if packet.id() != id
        || !packet.has_flags(PacketFlag::RESPONSE)
        || packet.has_flags(PacketFlag::TRUNCATION)
        || packet.opcode() != OPCODE::StandardQuery
        || packet.rcode() != RCODE::NoError
        || q.qclass != CLASS::IN.into()
        || q.qtype != TYPE::A.into()
        || !q.qname.to_string().eq_ignore_ascii_case(host)
    {
        return None;
    }
    let mut owner = host.to_owned();
    for _ in 0..=8 {
        let mut ips = vec![];
        let mut next = None;
        for rr in &packet.answers {
            if rr.class != CLASS::IN || !rr.name.to_string().eq_ignore_ascii_case(&owner) {
                continue;
            }
            match &rr.rdata {
                RData::A(a) => {
                    let ip = Ipv4Addr::from(a.address);
                    if !public_ipv4(ip) {
                        return None;
                    }
                    ips.push(ip);
                }
                RData::CNAME(c) if next.is_none() => next = Some(c.0.to_string()),
                RData::CNAME(_) => return None,
                _ => {}
            }
        }
        if !ips.is_empty() && next.is_none() {
            ips.sort_unstable();
            ips.dedup();
            return Some(ips);
        }
        owner = next?;
    }
    None
}

impl Resolve for Path {
    fn resolve(&self, name: HostName) -> Resolving {
        let path = self.clone();
        Box::pin(async move {
            let ips = path.lookup(name.as_str()).await.map_err(io::Error::other)?;
            Ok(Box::new(ips.into_iter().map(|ip| SocketAddr::from((ip, 0)))) as Addrs)
        })
    }
}
