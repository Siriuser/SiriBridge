use super::*;
tokio::task_local! { static ENDPOINT:String; }
pub(super) fn endpoint() -> Result<String> {
    ENDPOINT
        .try_with(Clone::clone)
        .map_err(|_| "missing loopback fixture".into())
}

use axum::{
    Json, Router,
    extract::Query,
    http::HeaderMap,
    routing::{get, post},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

const SERVICE: &str = "siri.example.com";
const TARGET: &str = "nas.example.com";
const WAN: Ipv4Addr = Ipv4Addr::new(8, 8, 8, 8);
const OTHER: Ipv4Addr = Ipv4Addr::new(1, 1, 1, 1);
fn keys() -> Keys {
    Keys {
        key_id: "demo-id".into(),
        secret: "fixture-key".into(),
    }
}

struct Cloud {
    ip: Ipv4Addr,
    second: Ipv4Addr,
    records: HashMap<String, Vec<Value>>,
    queries: usize,
    probes: usize,
    writes: Vec<HashMap<String, String>>,
    denied: bool,
}
impl Default for Cloud {
    fn default() -> Self {
        let mut records = HashMap::new();
        records.insert(
            SERVICE.into(),
            vec![json!({
                "DomainName":"example.com", "RR":"siri", "Type":"CNAME", "Value":"NAS.example.com.",
                "Status":"ENABLE", "Line":"default", "Weight":1, "RecordId":"alias"
            })],
        );
        records.insert(
            TARGET.into(),
            vec![json!({
                "DomainName":"example.com", "RR":"nas", "Type":"A", "Value":WAN,
                "Status":"Enable", "Line":"default", "RecordId":"pinned", "TTL":1200, "Locked":false
            })],
        );
        Self {
            ip: WAN,
            second: WAN,
            records,
            queries: 0,
            probes: 0,
            writes: vec![],
            denied: false,
        }
    }
}
impl Cloud {
    fn reconnect(&mut self, ip: Ipv4Addr) {
        self.ip = ip;
        self.second = ip;
    }
    fn a(&mut self) -> &mut Value {
        &mut self.records.get_mut(TARGET).unwrap()[0]
    }
    fn alias(&mut self) -> &mut Value {
        &mut self.records.get_mut(SERVICE).unwrap()[0]
    }
}
type Shared = Arc<Mutex<Cloud>>;
fn probe(cloud: Shared, second: bool) -> axum::routing::MethodRouter {
    get(move |headers: HeaderMap| async move {
        assert!(headers.get("authorization").is_none());
        let mut c = cloud.lock().unwrap();
        c.probes += 1;
        format!("{}\n", if second { c.second } else { c.ip })
    })
}
async fn fixture<F, Fut>(test: F)
where
    F: FnOnce(Service, Shared) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let cloud = Shared::default();
    let db = cloud.clone();
    let dns = move |headers: HeaderMap, Query(params): Query<HashMap<String, String>>| async move {
        assert!(
            headers["authorization"]
                .to_str()
                .unwrap()
                .starts_with("ACS3-HMAC-SHA256 Credential=demo-id,")
        );
        assert_eq!(headers["x-acs-version"], "2015-01-09");
        assert!(params.values().all(|v| !v.contains("fixture-key")));
        let mut c = db.lock().unwrap();
        c.queries += 1;
        let output = match headers["x-acs-action"].to_str().unwrap() {
            "DescribeSubDomainRecords" => {
                let host = &params["SubDomain"];
                let rows = c.records.get(host).cloned().unwrap_or_default();
                json!({"TotalCount":rows.len(),"DomainRecords":{"Record":rows}})
            }
            "UpdateDomainRecord" => {
                if c.denied {
                    return Json(json!({"Code":"Forbidden.NoPermission","Message":"fixture-key"}));
                }
                assert_eq!(params["RR"], "nas");
                assert_eq!(params["RecordId"], "pinned");
                assert_eq!(params["TTL"], "1200");
                assert_eq!(params["Type"], "A");
                assert_eq!(params["Line"], "default");
                c.a()["Value"] = json!(params["Value"]);
                c.writes.push(params);
                json!({"RecordId":"pinned"})
            }
            _ => panic!("unexpected operation"),
        };
        Json(output)
    };
    let app = Router::new()
        .route("/first", probe(cloud.clone(), false))
        .route("/second", probe(cloud.clone(), true))
        .route("/dns", post(dns));
    let sock = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let addr = sock.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(sock, app).await.unwrap() });
    ENDPOINT
        .scope(
            format!("http://{addr}"),
            test(crate::phone::tests::service(), cloud),
        )
        .await;
    server.abort();
}
async fn activate(h: &Service, service: &str) -> Result<()> {
    let plan = prepare(h, service, Some(keys())).await?.0;
    start(h, service, Some(keys()), plan).await
}

#[tokio::test]
async fn disabled_and_preview_never_modify_dns_or_save_credentials() {
    fixture(|h, cloud| async move {
        sync(&h, false).await.unwrap();
        assert!(sync(&h, true).await.is_err());
        assert_eq!(cloud.lock().unwrap().probes, 0);
        assert!(
            prepare(&h, "http://siri.example.com", Some(keys()))
                .await
                .is_err()
        );
        assert!(prepare(&h, SERVICE, None).await.is_err());
        let mut invalid = keys();
        invalid.key_id = "bad\nvalue".into();
        assert!(prepare(&h, SERVICE, Some(invalid)).await.is_err());
        assert_eq!(cloud.lock().unwrap().queries, 0);
        let plan = prepare(&h, "https://SIRI.example.com:8443", Some(keys()))
            .await
            .unwrap()
            .0;
        assert_eq!(plan.target, TARGET);
        assert_eq!(plan.current_ip, WAN);
        assert_eq!(cloud.lock().unwrap().queries, 2);
        let data = serde_json::to_string(&plan).unwrap();
        assert!(!data.contains("demo-id") && !data.contains("fixture-key"));
        cloud.lock().unwrap().reconnect(OTHER);
        assert!(start(&h, SERVICE, Some(keys()), plan).await.is_err());
        assert!(h.state.lock().await.vault.ddns.is_none());
        assert!(cloud.lock().unwrap().writes.is_empty());
    })
    .await;
}

#[tokio::test]
async fn probe_reports_the_failed_service_and_stage_without_response_or_ip() {
    let app = Router::new()
        .route(
            "/first",
            get(|| async { (axum::http::StatusCode::FORBIDDEN, "private example") }),
        )
        .route("/second", get(|| async { WAN.to_string() }));
    let sock = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let addr = sock.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(sock, app).await.unwrap() });
    let issue = ENDPOINT
        .scope(format!("http://{addr}"), ddns_probe())
        .await
        .err()
        .unwrap();
    server.abort();
    assert!(issue.contains("ipify 返回 HTTP 403") && issue.contains("AWS 成功"));
    assert!(!issue.contains("private example") && !issue.contains(&WAN.to_string()));
}

#[tokio::test]
async fn model_http_client_keeps_its_own_proxy_before_and_after_a_probe() {
    use std::sync::atomic::{AtomicU32, Ordering};
    let calls = Arc::new(AtomicU32::new(0));
    let count = calls.clone();
    let proxy = Router::new().fallback(move |url: axum::http::Uri| {
        let count = count.clone();
        async move {
            assert_eq!(url.host(), Some("model.invalid"));
            count.fetch_add(1, Ordering::SeqCst);
            "ok"
        }
    });
    let sock = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let addr = sock.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(sock, proxy).await.unwrap() });
    fixture(|mut h, cloud| async move {
        Arc::get_mut(&mut h).unwrap().http = reqwest::Client::builder()
            .proxy(reqwest::Proxy::all(format!("http://{addr}")).unwrap())
            .build()
            .unwrap();
        let model = || h.http.get("http://model.invalid/chat").send();
        assert!(model().await.unwrap().status().is_success());
        activate(&h, SERVICE).await.unwrap();
        sync(&h, true).await.unwrap();
        assert!(model().await.unwrap().status().is_success());
        assert_eq!(cloud.lock().unwrap().probes, 6);
    })
    .await;
    server.abort();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn egress_probe_does_not_read_aliyun_or_enable_ddns() {
    fixture(|h, cloud| async move {
        let check = ddns_probe().await.unwrap();
        assert_eq!(check.public_ip, WAN);
        assert_eq!(check.interface, "lo0");
        assert!(h.state.lock().await.vault.ddns.is_none());
        assert_eq!(cloud.lock().unwrap().probes, 2);
        assert_eq!(cloud.lock().unwrap().queries, 0);
        cloud.lock().unwrap().second = OTHER;
        assert!(ddns_probe().await.is_err());
        assert_eq!(cloud.lock().unwrap().queries, 0);
    })
    .await;
}

#[tokio::test]
async fn network_changes_invalidate_preview_and_prevent_writes() {
    fixture(|h, cloud| async move {
        cloud.lock().unwrap().reconnect(OTHER);
        let mut preview = prepare(&h, SERVICE, Some(keys())).await.unwrap().0;
        preview.interface = "en4".into();
        assert!(start(&h, SERVICE, Some(keys()), preview).await.is_err());
        assert!(h.state.lock().await.vault.ddns.is_none());
        assert!(cloud.lock().unwrap().writes.is_empty());
        let (fresh, config, mut link) = prepare(&h, SERVICE, Some(keys())).await.unwrap();
        link.path.name = "en4".into();
        assert!(apply(&h, config, fresh.public_ip, link).await.is_err());
        assert!(cloud.lock().unwrap().writes.is_empty());
    })
    .await
}
#[tokio::test]
async fn alias_updates_only_the_pinned_a_record_without_rewriting_on_stable_ip() {
    fixture(|h, cloud| async move {
        activate(&h, SERVICE).await.unwrap();
        assert!(cloud.lock().unwrap().writes.is_empty());
        let before = cloud.lock().unwrap().probes;
        sync(&h, false).await.unwrap();
        assert_eq!(cloud.lock().unwrap().probes, before);
        cloud.lock().unwrap().reconnect(OTHER);
        h.state.lock().await.ddns.attempted = Some(Instant::now() - PERIOD);
        sync(&h, false).await.unwrap();
        sync(&h, true).await.unwrap();
        let s = h.state.lock().await;
        let state = status(&s);
        assert!(state.enabled && state.checked_at > 0 && state.updated_at > 0);
        assert_eq!(state.target, TARGET);
        assert_eq!(state.ip, Some(OTHER));
        assert!(!s.vault.public());
        let safe = serde_json::to_string(&state).unwrap();
        assert!(
            ["demo-id", "fixture-key", "pinned"]
                .iter()
                .all(|x| !safe.contains(x))
        );
        let mut c = cloud.lock().unwrap();
        assert_eq!(c.writes.len(), 1);
        assert_eq!(c.writes[0]["Value"], OTHER.to_string());
        assert_eq!(c.alias()["Value"], "NAS.example.com.");
    })
    .await;
}
#[tokio::test]
async fn direct_a_restart_pause_resume_and_forget_are_independent_of_https() {
    fixture(|h, cloud| async move {
        cloud.lock().unwrap().reconnect(OTHER);
        activate(&h, TARGET).await.unwrap();
        assert_eq!(cloud.lock().unwrap().writes.len(), 1);
        let bytes = serde_json::to_vec(&h.state.lock().await.vault).unwrap();
        let (vault, migrated) = auth::Vault::decode(&bytes).unwrap();
        assert!(!migrated);
        let h = crate::phone::tests::service();
        h.state.lock().await.vault = vault;
        cloud.lock().unwrap().reconnect(WAN);
        sync(&h, false).await.unwrap();
        assert_eq!(cloud.lock().unwrap().writes.len(), 2);
        stop(&h, false).await.unwrap();
        let before = cloud.lock().unwrap().probes;
        cloud.lock().unwrap().reconnect(OTHER);
        sync(&h, false).await.unwrap();
        assert!(sync(&h, true).await.is_err());
        assert_eq!(cloud.lock().unwrap().probes, before);
        let preview = prepare(&h, TARGET, None).await.unwrap().0;
        start(&h, TARGET, None, preview).await.unwrap();
        assert_eq!(cloud.lock().unwrap().writes.len(), 3);
        stop(&h, true).await.unwrap();
        let bytes = serde_json::to_string(&h.state.lock().await.vault).unwrap();
        assert!(!bytes.contains("fixture-key") && !bytes.contains("demo-id"));
        assert!(prepare(&h, TARGET, None).await.is_err());
    })
    .await;
}
#[tokio::test]
async fn skips_failed_or_divergent_probes_and_rejects_unexpected_dns_changes() {
    fixture(|h, cloud| async move {
        activate(&h, SERVICE).await.unwrap();
        cloud.lock().unwrap().second = OTHER;
        assert!(sync(&h, true).await.is_err());
        cloud.lock().unwrap().reconnect(Ipv4Addr::LOCALHOST);
        assert!(sync(&h, true).await.is_err());
        cloud.lock().unwrap().reconnect(OTHER);
        cloud.lock().unwrap().a()["RecordId"] = json!("replaced");
        assert_eq!(sync(&h, true).await.unwrap_err(), CHANGED);
        cloud.lock().unwrap().a()["RecordId"] = json!("pinned");
        cloud.lock().unwrap().a()["Value"] = json!(Ipv4Addr::new(9, 9, 9, 9));
        assert_eq!(sync(&h, true).await.unwrap_err(), CHANGED);
        cloud.lock().unwrap().alias()["Value"] = json!("external.invalid");
        assert!(sync(&h, true).await.is_err());
        assert!(cloud.lock().unwrap().writes.is_empty());
    })
    .await;
}
#[tokio::test]
async fn refuses_ambiguous_records_alias_chains_and_retargeting() {
    fixture(|h, cloud| async move {
        for patch in [
            json!({"Status":"DISABLE"}),
            json!({"Line":"oversea"}),
            json!({"Locked":true}),
            json!({"DomainName":"another.example.com"}),
            json!({"Type":"CNAME","Value":"loop.example.com."}),
            json!({"RR":"wrong"}),
        ] {
            {
                let mut c = cloud.lock().unwrap();
                *c = Cloud::default();
                c.a()
                    .as_object_mut()
                    .unwrap()
                    .extend(patch.as_object().unwrap().clone());
            }
            assert!(prepare(&h, SERVICE, Some(keys())).await.is_err());
        }
        {
            let mut c = cloud.lock().unwrap();
            *c = Cloud::default();
            let duplicate = c.a().clone();
            c.records.get_mut(TARGET).unwrap().push(duplicate);
        }
        assert!(prepare(&h, SERVICE, Some(keys())).await.is_err());
        cloud.lock().unwrap().records.clear();
        assert!(prepare(&h, SERVICE, Some(keys())).await.is_err());
        assert!(cloud.lock().unwrap().writes.is_empty());
    })
    .await;
}
#[tokio::test]
async fn errors_do_not_leak_secrets_and_same_job_cannot_run_twice() {
    fixture(|h, cloud| async move {
        activate(&h, SERVICE).await.unwrap();
        cloud.lock().unwrap().denied = true;
        cloud.lock().unwrap().reconnect(OTHER);
        let e = sync(&h, true).await.unwrap_err();
        assert!(e.contains("权限") && !e.contains("fixture-key"));
        assert!(status(&*h.state.lock().await).issue.is_some());
        cloud.lock().unwrap().denied = false;
        let (a, b) = tokio::join!(sync(&h, true), sync(&h, true));
        assert!(a.is_ok());
        assert_eq!(b.unwrap_err(), BUSY);
        assert_eq!(cloud.lock().unwrap().writes.len(), 1);
        assert!(status(&*h.state.lock().await).issue.is_none());
    })
    .await;
}
