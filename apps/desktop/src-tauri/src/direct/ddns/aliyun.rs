//! Only two AliDNS operations are used. The HTTP client and endpoints are
//! independent of the user-configurable model gateway and HTTPS listener.
use super::super::{Form, physical, public_ipv4};
use super::{CHANGED, Keys, Result};
use hmac::{Hmac, Mac};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fmt::Write, net::Ipv4Addr};
use time::{OffsetDateTime, macros::format_description};
use uuid::Uuid;

const ENDPOINT: &str = "alidns.aliyuncs.com";
const VERSION: &str = "2015-01-09";
const FIELDS: &str =
    "host;x-acs-action;x-acs-content-sha256;x-acs-date;x-acs-signature-nonce;x-acs-version";
const NETWORK: &str = "无法连接阿里云解析，请检查网络与系统时间。";
const UNEXPECTED: &str = "阿里云未返回预期的记录信息，已停止写入。";
const CONFLICT: &str =
    "只支持一条启用中的默认线路 A 记录，或指向它的同域 CNAME。请检查分线路、锁定和重复记录。";
const MISSING: &str = "请先在阿里云创建指向家庭公网 IPv4 的 A 记录，或为入口设置同域别名。";
const READ: &str = "DescribeSubDomainRecords";
const UPDATE: &str = "UpdateDomainRecord";

fn encode(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            write!(out, "%{b:02X}").unwrap();
        }
    }
    out
}

fn signature(secret: &str, action: &str, query: &str, date: &str, nonce: &str) -> (String, String) {
    let payload = format!("{:x}", Sha256::digest([]));
    let canonical = format!(
        "POST\n/\n{query}\nhost:{ENDPOINT}\nx-acs-action:{action}\nx-acs-content-sha256:{payload}\nx-acs-date:{date}\nx-acs-signature-nonce:{nonce}\nx-acs-version:{VERSION}\n\n{FIELDS}\n{payload}"
    );
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC key");
    mac.update(format!("ACS3-HMAC-SHA256\n{:x}", Sha256::digest(canonical)).as_bytes());
    (payload, format!("{:x}", mac.finalize().into_bytes()))
}

async fn rpc(http: &Client, f: &Keys, action: &str, params: &[(&str, &str)]) -> Result<Value> {
    let mut pairs = params.to_vec();
    pairs.push(("Format", "JSON"));
    pairs.sort_unstable();
    let query = pairs
        .into_iter()
        .map(|(k, v)| format!("{k}={}", encode(v)))
        .collect::<Vec<_>>()
        .join("&");
    let date = OffsetDateTime::now_utc()
        .format(format_description!(
            "[year]-[month]-[day]T[hour]:[minute]:[second]Z"
        ))
        .map_err(|_| NETWORK)?;
    let nonce = Uuid::new_v4().simple().to_string();
    let (payload, digest) = signature(&f.secret, action, &query, &date, &nonce);
    let auth = format!(
        "ACS3-HMAC-SHA256 Credential={},SignedHeaders={FIELDS},Signature={digest}",
        f.key_id
    );
    #[cfg(not(test))]
    let url = format!("https://{ENDPOINT}/?{query}");
    #[cfg(test)]
    let url = format!("{}/dns?{query}", super::tests::endpoint()?);
    let res = http
        .post(url)
        .header("x-acs-version", VERSION)
        .header("x-acs-action", action)
        .header("x-acs-date", date)
        .header("x-acs-signature-nonce", nonce)
        .header("x-acs-content-sha256", payload)
        .header("authorization", auth)
        .send()
        .await
        .map_err(|_| NETWORK)?;
    let status = res.status();
    let doc = res.json::<Value>().await.map_err(|_| UNEXPECTED)?;
    if status.is_success() && doc.get("Code").is_none() {
        return Ok(doc);
    }

    let reason = match doc["Code"].as_str().unwrap_or("") {
        v if v.starts_with("InvalidAccessKeyId") || v.contains("Signature") => {
            "请核对 AccessKey 和系统时间"
        }
        v if v.starts_with("Forbidden") || v.contains("Permission") || v == "AccessDenied" => {
            "当前密钥缺少该域名的操作权限"
        }
        v if v.contains("DomainName") => "请检查域名是否托管在当前阿里云账号",
        v if v.contains("Throttl") => "请求受限，请稍后再试",
        _ => "请核对云解析记录、权限和网络",
    };
    // Server messages can echo parts of the signed request.
    Err(format!(
        "阿里云 {action} 未完成（HTTP {}），{reason}。",
        status.as_u16()
    ))
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Record {
    pub id: String,
    pub host: String,
    rr: String,
    pub ip: Ipv4Addr,
    ttl: u32,
}

enum Answer {
    Address(Record),
    Alias { target: String, zone: String },
}

fn parse_answer(doc: &Value, host: &str, expected_zone: Option<&str>) -> Result<Answer> {
    if doc["TotalCount"] == 0 {
        return Err(MISSING.into());
    }
    let rows = doc["DomainRecords"]["Record"]
        .as_array()
        .ok_or(UNEXPECTED)?;
    if doc["TotalCount"].as_u64() != Some(rows.len() as u64) {
        return Err(UNEXPECTED.into());
    }
    let mut result = None;
    for row in rows {
        let kind = row["Type"].as_str().ok_or(UNEXPECTED)?;
        if matches!(kind, "TXT" | "CAA" | "MX" | "AAAA" | "NS" | "SRV") {
            continue;
        }
        let zone = row["DomainName"]
            .as_str()
            .ok_or(UNEXPECTED)?
            .to_ascii_lowercase();
        let rr = row["RR"].as_str().ok_or(UNEXPECTED)?.to_ascii_lowercase();
        let name = if rr == "@" {
            zone.clone()
        } else {
            format!("{rr}.{zone}")
        };
        if name != host
            || !zone.contains('.')
            || expected_zone.is_some_and(|z| z != zone)
            || result.is_some()
            || row["Line"] != "default"
            || row["Locked"] == true
            || !row["Status"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("enable"))
        {
            return Err(CONFLICT.into());
        }
        let value = row["Value"].as_str().ok_or(UNEXPECTED)?;
        result = Some(match kind {
            "A" => Answer::Address(Record {
                id: row["RecordId"]
                    .as_str()
                    .filter(|v| {
                        !v.is_empty()
                            && v.len() <= 96
                            && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    })
                    .ok_or(UNEXPECTED)?
                    .to_owned(),
                host: name,
                rr,
                ip: value.parse().map_err(|_| UNEXPECTED)?,
                ttl: row["TTL"]
                    .as_u64()
                    .and_then(|s| u32::try_from(s).ok())
                    .filter(|n| *n > 0)
                    .ok_or(UNEXPECTED)?,
            }),
            "CNAME" if expected_zone.is_none() => {
                let target = value
                    .strip_suffix('.')
                    .unwrap_or(value)
                    .to_ascii_lowercase();
                if target == host
                    || !(target == zone || target.ends_with(&format!(".{zone}")))
                    || !Form::parse(&target).is_ok_and(|f| f.host() == target)
                {
                    return Err(CONFLICT.into());
                }
                Answer::Alias { target, zone }
            }
            _ => return Err(CONFLICT.into()),
        });
    }
    result.ok_or_else(|| MISSING.into())
}

async fn lookup_record(
    http: &Client,
    keys: &Keys,
    host: &str,
    zone: Option<&str>,
) -> Result<Answer> {
    let mut params = vec![("SubDomain", host), ("PageSize", "100")];
    if let Some(z) = zone {
        params.push(("DomainName", z));
    }
    let doc = rpc(http, keys, READ, &params).await?;
    parse_answer(&doc, host, zone)
}

pub async fn read(http: &Client, keys: &Keys, host: &str) -> Result<Record> {
    match lookup_record(http, keys, host, None).await? {
        Answer::Address(a) => Ok(a),
        Answer::Alias { target, zone } => {
            match lookup_record(http, keys, &target, Some(&zone)).await? {
                Answer::Address(a) => Ok(a),
                _ => Err(CONFLICT.into()),
            }
        }
    }
}

pub async fn update(http: &Client, keys: &Keys, current: &Record, ip: Ipv4Addr) -> Result<()> {
    if current.ip == ip {
        return Ok(());
    }
    if !public_ipv4(ip) {
        return Err(UNEXPECTED.into());
    }
    let out = rpc(
        http,
        keys,
        UPDATE,
        &[
            ("RecordId", &current.id),
            ("RR", &current.rr),
            ("Type", "A"),
            ("Value", &ip.to_string()),
            ("TTL", &current.ttl.to_string()),
            ("Line", "default"),
        ],
    )
    .await?;
    if out["RecordId"].as_str() != Some(current.id.as_str()) {
        return Err(CHANGED.into());
    }
    Ok(())
}
// Only surface fixed stage names and HTTP status, never host addresses,
// provider response bodies or transport errors containing request URLs.
fn request_failure(e: &reqwest::Error) -> &'static str {
    use std::error::Error;
    let mut cause = e.source();
    while let Some(source) = cause {
        if source
            .downcast_ref::<std::io::Error>()
            .is_some_and(|err| err.to_string() == physical::LOOKUP)
        {
            return "网卡 DNS 解析失败";
        }
        cause = source.source();
    }
    if e.is_timeout() {
        "请求超时"
    } else if e.is_connect() {
        "HTTPS 连接失败"
    } else {
        "请求未完成"
    }
}

async fn lookup(http: &Client, url: &str) -> Result<Ipv4Addr> {
    let mut response = http
        .get(url)
        .header("accept", "text/plain")
        .send()
        .await
        .map_err(|e| request_failure(&e))?;
    if !response.status().is_success() {
        return Err(format!("返回 HTTP {}", response.status().as_u16()));
    }
    let mut data = Vec::new();
    while let Some(bytes) = response.chunk().await.map_err(|_| "响应读取失败")? {
        if data.len() + bytes.len() > 64 {
            return Err("响应过长".into());
        }
        data.extend_from_slice(&bytes);
    }
    let ip = std::str::from_utf8(&data)
        .ok()
        .and_then(|text| text.trim().parse::<Ipv4Addr>().ok())
        .ok_or("未返回 IPv4")?;
    if !public_ipv4(ip) {
        return Err("返回了非公网地址".into());
    }
    Ok(ip)
}
pub async fn public_ip(http: &Client) -> Result<Ipv4Addr> {
    #[cfg(not(test))]
    let urls = (
        "https://api.ipify.org".to_owned(),
        "https://checkip.amazonaws.com/".to_owned(),
    );
    #[cfg(test)]
    let urls = (
        format!("{}/first", super::tests::endpoint()?),
        format!("{}/second", super::tests::endpoint()?),
    );
    let (first, second) = tokio::join!(lookup(http, &urls.0), lookup(http, &urls.1));
    match (first, second) {
        (Ok(a), Ok(b)) if a == b => Ok(a),
        (Ok(_), Ok(_)) => {
            Err("两处检测的公网 IPv4 不一致，已跳过本轮更新，请检查网络出口。".into())
        }
        (a, b) => {
            let first = a.err().unwrap_or_else(|| "成功".into());
            let second = b.err().unwrap_or_else(|| "成功".into());
            Err(format!(
                "物理网卡检测未通过。ipify {first}，AWS {second}。未写入 DNS。"
            ))
        }
    }
}

#[cfg(test)]
mod signing_tests {
    use super::*;
    #[test]
    fn signed_request_matches_an_independent_fixture() {
        let (_, digest) = signature(
            "fixture",
            READ,
            "Format=JSON&PageSize=100&SubDomain=siri.example.com",
            "2026-01-02T03:04:05Z",
            "sample",
        );
        assert_eq!(
            digest,
            "0529ace8946b9352801dd792a0935a8ed8272bbe67c36a0576f18250069ffefe"
        );
        assert_eq!(encode("a b+*~/:"), "a%20b%2B%2A~%2F%3A");
    }
    #[test]
    fn rejects_non_public_addresses() {
        for addr in [
            [100, 64, 0, 7],
            [10, 2, 3, 4],
            [127, 0, 0, 1],
            [198, 18, 0, 42],
            [192, 0, 2, 1],
            [169, 254, 1, 2],
            [172, 16, 0, 1],
            [224, 0, 0, 1],
        ] {
            assert!(!public_ipv4(Ipv4Addr::from(addr)));
        }
    }
}
