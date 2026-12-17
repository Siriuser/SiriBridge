//! AliDNS RPC, ACS3 signing and a bounded, single-record DDNS policy.
use super::{Form, Result};
use hmac::{Hmac, Mac};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fmt::Write, net::Ipv4Addr, time::Duration};
use time::{OffsetDateTime, macros::format_description};
use uuid::Uuid;

const ENDPOINT: &str = "alidns.aliyuncs.com";
const VERSION: &str = "2015-01-09";
const FIELDS: &str =
    "host;x-acs-action;x-acs-content-sha256;x-acs-date;x-acs-signature-nonce;x-acs-version";
const NETWORK: &str = "无法连接阿里云解析，请检查网络与系统时间。";
const UNEXPECTED: &str = "阿里云未返回预期的记录信息，已停止写入。";
const CONFLICT: &str = "该主机有冲突记录、分线路或停用的记录。请为 SiriBridge 选择独立的子域名。";
pub const CHANGED: &str = "云端记录已被其他设备修改，请停止重复更新并在 Mac 重新预检。";

pub fn client() -> Result<Client> {
    Client::builder()
        .no_proxy()
        .https_only(!cfg!(test))
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(6))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| NETWORK.to_owned())
}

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

async fn rpc(http: &Client, f: &Form, action: &str, params: &[(&str, &str)]) -> Result<Value> {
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
    if action == "DeleteDomainRecord"
        && matches!(
            doc["Code"].as_str(),
            Some("InvalidRecordId.NotFound" | "InvalidRecordId.NoExist")
        )
    {
        return Ok(doc);
    }
    let reason = match doc["Code"].as_str().unwrap_or("") {
        v if v.starts_with("InvalidAccessKeyId") || v.contains("Signature") => {
            "密钥或签名无效，请核对 RAM 密钥和系统时间"
        }
        v if v.starts_with("Forbidden") || v.contains("Permission") || v == "AccessDenied" => {
            "当前 RAM 用户缺少该域名的操作权限"
        }
        v if v.contains("DomainName") => "请检查阿里云托管的根域名",
        v if v.contains("Throttl") => "请求受限，请稍后再试",
        _ => "请核对云解析记录、RAM 权限和网络",
    };
    Err(format!(
        "阿里云 {action} 未完成（HTTP {}），{reason}。",
        status.as_u16()
    ))
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Record {
    pub id: String,
    pub ip: Ipv4Addr,
    pub ttl: u32,
}
fn record_id(doc: &Value) -> Result<String> {
    doc["RecordId"]
        .as_str()
        .filter(|v| {
            !v.is_empty()
                && v.len() <= 96
                && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        .map(str::to_owned)
        .ok_or_else(|| UNEXPECTED.into())
}
fn existing(doc: &Value, rr: &str) -> Result<Option<Record>> {
    let rows = doc["DomainRecords"]["Record"]
        .as_array()
        .ok_or(UNEXPECTED)?;
    if doc["TotalCount"].as_u64() != Some(rows.len() as u64) {
        return Err(UNEXPECTED.into());
    }
    let mut found = None;
    for row in rows {
        if !row["RR"]
            .as_str()
            .is_some_and(|r| r.eq_ignore_ascii_case(rr))
        {
            return Err(UNEXPECTED.into());
        }
        match row["Type"].as_str() {
            Some("A")
                if found.is_none()
                    && row["Line"] == "default"
                    && row["Status"] == "ENABLE"
                    && row["Locked"] != true =>
            {
                found = Some(Record {
                    id: record_id(row)?,
                    ip: row["Value"]
                        .as_str()
                        .ok_or(UNEXPECTED)?
                        .parse()
                        .map_err(|_| UNEXPECTED)?,
                    ttl: row["TTL"]
                        .as_u64()
                        .and_then(|t| t.try_into().ok())
                        .ok_or(UNEXPECTED)?,
                })
            }
            Some("TXT" | "CAA") => {}
            _ => return Err(CONFLICT.into()),
        }
    }
    Ok(found)
}
pub async fn read(http: &Client, f: &Form) -> Result<Option<Record>> {
    let doc = rpc(
        http,
        f,
        "DescribeDomainRecords",
        &[
            ("DomainName", &f.zone),
            ("SearchMode", "COMBINATION"),
            ("RRKeyWord", &f.rr),
            ("PageSize", "100"),
        ],
    )
    .await?;
    existing(&doc, &f.rr)
}
pub async fn sync(
    http: &Client,
    f: &Form,
    expected: Option<&Record>,
    ip: Ipv4Addr,
) -> Result<Record> {
    let current = read(http, f).await?;
    if current.as_ref() != expected {
        return Err(CHANGED.into());
    }
    let value = ip.to_string();
    let (action, field, identifier, ttl) = match expected {
        Some(r) if r.ip == ip => return Ok(r.clone()),
        Some(r) => ("UpdateDomainRecord", "RecordId", r.id.as_str(), r.ttl),
        None => ("AddDomainRecord", "DomainName", f.zone.as_str(), 600),
    };
    let out = rpc(
        http,
        f,
        action,
        &[
            (field, identifier),
            ("RR", &f.rr),
            ("Type", "A"),
            ("Value", &value),
            ("TTL", &ttl.to_string()),
            ("Line", "default"),
        ],
    )
    .await?;
    let id = record_id(&out)?;
    if expected.is_some_and(|r| r.id != id) {
        return Err(CHANGED.into());
    }
    Ok(Record { id, ip, ttl })
}
pub async fn add_challenge(http: &Client, f: &Form, value: &str) -> Result<String> {
    record_id(
        &rpc(
            http,
            f,
            "AddDomainRecord",
            &[
                ("DomainName", &f.zone),
                ("RR", &format!("_acme-challenge.{}", f.rr)),
                ("Type", "TXT"),
                ("Value", value),
                ("TTL", "600"),
            ],
        )
        .await?,
    )
}
pub async fn remove_challenge(http: &Client, f: &Form, id: &str) -> Result<()> {
    rpc(http, f, "DeleteDomainRecord", &[("RecordId", id)]).await?;
    Ok(())
}
fn public(ip: Ipv4Addr) -> bool {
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
}
async fn lookup(http: &Client, url: &str) -> Result<Ipv4Addr> {
    let err = "未获取到公网 IPv4，请检查网络及代理分流。";
    let ip = http
        .get(url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|_| err)?
        .text()
        .await
        .map_err(|_| err)?
        .trim()
        .parse::<Ipv4Addr>()
        .map_err(|_| err)?;
    if !public(ip) {
        return Err(err.into());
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
    let (a, b) = tokio::try_join!(lookup(http, &urls.0), lookup(http, &urls.1))?;
    if a != b {
        return Err("两处检测的公网 IPv4 不一致，未修改 DNS。请检查 Clash 的 TUN 分流。".into());
    }
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn signed_request_matches_an_independent_fixture() {
        let (_, digest) = signature(
            "fixture",
            "DescribeDomainRecords",
            "DomainName=example.com&Format=JSON&PageSize=100&RRKeyWord=siri&SearchMode=COMBINATION",
            "2026-01-02T03:04:05Z",
            "sample",
        );
        assert_eq!(
            digest,
            "9cf6560ab9909f83988bda67e66f717f6dd66fa31d1f68ecf4bc8c41b898048e"
        );
        assert_eq!(encode("a b+*~/:"), "a%20b%2B%2A~%2F%3A");
    }
    #[test]
    fn rejects_non_public_addresses_and_nonexclusive_records() {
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
            assert!(!public(Ipv4Addr::from(addr)));
        }
        let row = json!({"RR":"siri","Type":"A","Line":"default","Status":"ENABLE","Value":Ipv4Addr::new(8,8,8,8),"RecordId":"owned","TTL":600});
        for change in [
            json!({"Status":"DISABLE"}),
            json!({"Type":"AAAA"}),
            json!({"Line":"oversea"}),
            json!({"Locked":true}),
            json!({"RR":"different"}),
        ] {
            let mut bad = row.clone();
            bad.as_object_mut()
                .unwrap()
                .extend(change.as_object().unwrap().clone());
            assert!(
                existing(
                    &json!({"TotalCount":1,"DomainRecords":{"Record":[bad]}}),
                    "siri"
                )
                .is_err()
            );
        }
        assert!(
            existing(
                &json!({"TotalCount":2,"DomainRecords":{"Record":[row,row]}}),
                "siri"
            )
            .is_err()
        );
        assert!(
            existing(
                &json!({"TotalCount":2,"DomainRecords":{"Record":[row]}}),
                "siri"
            )
            .is_err()
        );
    }
}
