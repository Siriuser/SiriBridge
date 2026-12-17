//! In-memory ACME, fake AliDNS and ephemeral TLS sockets. No cloud accounts.
use super::*;
use axum::{
    Json, Router,
    body::{Body, Bytes, to_bytes},
    http::{HeaderMap, Request, Response, Uri},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use instant_acme::{BodyWrapper, BytesResponse, HttpClient};
use rcgen::{CertificateParams, CertificateSigningRequestParams, KeyPair};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};
use tokio::task::JoinHandle;

tokio::task_local! { static ENDPOINT:String; }
pub(super) fn endpoint() -> Result<String> {
    ENDPOINT
        .try_with(Clone::clone)
        .map_err(|_| "missing loopback fixture".into())
}

#[derive(Default)]
pub(super) struct Issuer {
    leaf: Arc<Mutex<Option<String>>>,
}
impl HttpClient for Issuer {
    fn request(
        &self,
        req: Request<BodyWrapper<Bytes>>,
    ) -> Pin<Box<dyn Future<Output = std::result::Result<BytesResponse, instant_acme::Error>> + Send>>
    {
        let leaf = self.leaf.clone();
        Box::pin(async move {
            let (parts, body) = req.into_parts();
            let data = to_bytes(Body::new(body), 65536).await.unwrap();
            let path = parts.uri.path();
            let mut r =
                Response::builder().header("replay-nonce", Uuid::new_v4().simple().to_string());
            let ready = || json!({"status":"ready","authorizations":["https://ca.invalid/auth"],"finalize":"https://ca.invalid/finalize"});
            let valid = || json!({"status":"valid","authorizations":["https://ca.invalid/auth"],"finalize":"https://ca.invalid/finalize","certificate":"https://ca.invalid/cert"});
            let v = match path {
                "/directory" => {
                    json!({"newOrder":"https://ca.invalid/new","newAccount":"https://ca.invalid/new-account","newNonce":"https://ca.invalid/nonce"})
                }
                "/nonce" => json!({}),
                "/new-account" => {
                    r = r.status(201).header("location", "https://ca.invalid/owner");
                    json!({"status":"valid"})
                }
                "/new" => {
                    r = r.status(201).header("location", "https://ca.invalid/order");
                    json!({"status":"pending","authorizations":["https://ca.invalid/auth"],"finalize":"https://ca.invalid/finalize"})
                }
                "/auth" => {
                    json!({"status":"pending","identifier":{"type":"dns","value":"siri.example.com"},"challenges":[{"type":"dns-01","status":"pending","url":"https://ca.invalid/ready","token":"synthetic"}]})
                }
                "/ready" => {
                    json!({"type":"dns-01","status":"pending","url":"https://ca.invalid/ready","token":"synthetic"})
                }
                "/order" => {
                    if leaf.lock().unwrap().is_some() {
                        valid()
                    } else {
                        ready()
                    }
                }
                "/finalize" => {
                    let env: Value = serde_json::from_slice(&data).unwrap();
                    let payload: Value = serde_json::from_slice(
                        &URL_SAFE_NO_PAD
                            .decode(env["payload"].as_str().unwrap())
                            .unwrap(),
                    )
                    .unwrap();
                    let csr = URL_SAFE_NO_PAD
                        .decode(payload["csr"].as_str().unwrap())
                        .unwrap();
                    let csr = CertificateSigningRequestParams::from_der(&csr.into()).unwrap();
                    let issuer = rcgen::Issuer::new(
                        CertificateParams::default(),
                        KeyPair::generate().unwrap(),
                    );
                    let cert = csr.signed_by(&issuer).unwrap();
                    *leaf.lock().unwrap() = Some(cert.pem());
                    valid()
                }
                "/cert" => {
                    return Ok(r
                        .body(Body::from(leaf.lock().unwrap().clone().unwrap()))
                        .unwrap()
                        .into());
                }
                _ => panic!("unexpected ACME path"),
            };
            Ok(r.body(Body::from(v.to_string())).unwrap().into())
        })
    }
}
fn form() -> Form {
    Form {
        zone: "example.com".into(),
        rr: "siri".into(),
        public_port: 8443,
        local_port: 8443,
        key_id: "demo".into(),
        secret: "fixture".into(),
    }
}
fn bundle() -> cert::Bundle {
    let cert = rcgen::generate_simple_self_signed(vec![form().host()]).unwrap();
    cert::Bundle::parse(
        &form().host(),
        cert.cert.pem(),
        cert.signing_key.serialize_pem(),
    )
    .unwrap()
}

#[test]
fn only_dedicated_names_and_valid_ports() {
    assert_eq!(
        form().normalize().unwrap().origin(),
        "https://siri.example.com:8443"
    );
    let mut v = form();
    v.public_port = 443;
    assert_eq!(v.origin(), "https://siri.example.com");
    for bad in [
        "@",
        "*",
        "-siri",
        "siri.",
        "a.b",
        "_acme-challenge",
        "x:443",
        "a/b",
        "x,q",
        "x\n[TLS]",
    ] {
        let mut v = form();
        v.rr = bad.into();
        assert!(v.normalize().is_err());
    }
    for bad in [
        "localhost",
        "a.ts.net",
        "a+b.com",
        "a.com/path",
        "a.com:443",
        "a.com@evil.com",
        "a..com",
    ] {
        let mut v = form();
        v.zone = bad.into();
        assert!(v.normalize().is_err());
    }
    for port in [0, 80, PORT] {
        let mut v = form();
        v.local_port = port;
        assert!(v.normalize().is_err());
    }
    let b = bundle();
    assert!(b.acceptor("other.example.com").is_err());
    assert!(cert::Bundle::parse(&form().host(), b.chain, bundle().key).is_err());
}

#[derive(Default)]
struct Cloud {
    row: Option<Value>,
    ops: Vec<String>,
    txt: bool,
    alternate: bool,
    fail: bool,
}
async fn cloud() -> (String, Arc<Mutex<Cloud>>, JoinHandle<()>) {
    let state = Arc::new(Mutex::new(Cloud::default()));
    let data = state.clone();
    let alt = state.clone();
    let ip = || async { Ipv4Addr::new(8, 8, 8, 8).to_string() };
    let app=Router::new().route("/first",get(ip)).route("/second",get(move|| async move{
        if alt.lock().unwrap().alternate{Ipv4Addr::new(9,9,9,9).to_string()}else{ip().await}
    })).route("/dns",post(move|uri:Uri,headers:HeaderMap| {
        let data=data.clone();
        async move{
            let mut s=data.lock().unwrap();
            let q=url::form_urlencoded::parse(uri.query().unwrap().as_bytes()).into_owned().collect::<HashMap<_,_>>();
            assert!(headers["authorization"].to_str().unwrap().starts_with("ACS3-HMAC-SHA256 Credential=demo,SignedHeaders=host;"));
            assert_eq!(headers["x-acs-version"],"2015-01-09");
            let action=headers["x-acs-action"].to_str().unwrap();
            s.ops.push(action.into());
            if s.fail {return Json(json!({"Code":"Forbidden.RAM","Message":"must not leave this boundary"}));}
            Json(match action{
                "DescribeDomainRecords"=>{
                    assert_eq!(q["RRKeyWord"],"siri");
                    assert_eq!(q["SearchMode"],"COMBINATION");
                    let rows=s.row.clone().into_iter().collect::<Vec<_>>();
                    json!({"TotalCount":rows.len(),"DomainRecords":{"Record":rows}})
                },
                "AddDomainRecord" if q["Type"]=="TXT"=>{
                    assert_eq!(q["RR"],"_acme-challenge.siri");
                    assert_eq!(q["Value"].len(),43);
                    s.txt=true;json!({"RecordId":"temporary"})
                },
                "DeleteDomainRecord"=>{assert_eq!(q["RecordId"],"temporary");s.txt=false;json!({"RecordId":"temporary"})},
                "AddDomainRecord"|"UpdateDomainRecord"=>{
                    if action=="UpdateDomainRecord"{assert_eq!(q["RecordId"],"owned");}
                    assert_eq!(q["Type"],"A");assert_eq!(q["RR"],"siri");
                    s.row=Some(json!({"RecordId":"owned","RR":"siri","Type":"A","Value":q["Value"],"TTL":600,"Line":"default","Status":"ENABLE"}));
                    json!({"RecordId":"owned"})
                },
                _=>panic!("unexpected DNS operation"),
            })
        }
    }));
    let sock = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let origin = format!("http://{}", sock.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(sock, app).await.unwrap() });
    (origin, state, task)
}

#[tokio::test]
async fn preview_dns01_issue_restart_renew_and_stop() {
    let (url, cloud, task) = cloud().await;
    ENDPOINT
        .scope(url, async {
            let h = crate::phone::tests::service();
            let mut f = form();
            let port = reserve(0).await.unwrap().local_addr().unwrap().port();
            f.local_port = port;
            f.public_port = port;
            {
                let mut s = h.state.lock().await;
                s.vault.address = "https://mini.example.ts.net".into();
                s.vault.paired = Some("previous".into());
            }
            let preview = prepare(&h, f.clone()).await.unwrap();
            assert!(preview.before.is_none());
            assert_eq!(cloud.lock().unwrap().ops, vec!["DescribeDomainRecords"]);
            assert!(!h.state.lock().await.vault.public());
            activate(&h, &preview.id).await.unwrap();
            let mut c = h.state.lock().await.vault.direct.clone().unwrap();
            let old = c.cert.as_ref().unwrap().chain.clone();
            assert!(c.pending_txt.is_none() && c.account.is_some() && !cloud.lock().unwrap().txt);
            assert!(h.state.lock().await.vault.paired.is_none());
            let snapshot = serde_json::to_string(&status(&*h.state.lock().await)).unwrap();
            for secret in ["fixture", "demo", "PRIVATE KEY", &c.install] {
                assert!(!snapshot.contains(secret));
            }
            let v: Vault =
                serde_json::from_slice(&serde_json::to_vec(&h.state.lock().await.vault).unwrap())
                    .unwrap();
            assert!(v.public() && v.direct.unwrap().account.is_some());
            c.cert.as_mut().unwrap().renew_at = 1;
            maintain(&h, c).await.unwrap();
            let mut s = h.state.lock().await;
            assert_ne!(
                s.vault
                    .direct
                    .as_ref()
                    .unwrap()
                    .cert
                    .as_ref()
                    .unwrap()
                    .chain,
                old
            );
            assert!(!cloud.lock().unwrap().txt);
            s.vault.paired = Some("direct-proof".into());
            drop(s);
            disable(&h, false).await.unwrap();
            let s = h.state.lock().await;
            assert!(!status(&s).listening && !s.vault.public());
            assert_eq!(s.vault.paired.as_deref(), Some("previous"));
            assert_eq!(s.vault.other.paired.as_deref(), Some("direct-proof"));
        })
        .await;
    task.abort();
}

#[tokio::test]
async fn no_overwrite_on_conflict_and_no_credential_echo() {
    let (url, cloud, task) = cloud().await;
    ENDPOINT
        .scope(url, async {
            let f = form();
            let c = dns::client().unwrap();
            let ip = dns::public_ip(&c).await.unwrap();
            let first = dns::sync(&c, &f, None, ip).await.unwrap();
            let other = Ipv4Addr::new(9, 9, 9, 9);
            let second = dns::sync(&c, &f, Some(&first), other).await.unwrap();
            assert_eq!(first.id, second.id);
            assert!(dns::sync(&c, &f, Some(&first), ip).await.is_err());
            cloud.lock().unwrap().alternate = true;
            assert!(dns::public_ip(&c).await.is_err());
            cloud.lock().unwrap().row = Some(json!({"Type":"CNAME","RR":"siri"}));
            assert!(dns::read(&c, &f).await.is_err());
            cloud.lock().unwrap().fail = true;
            let error = dns::read(&c, &f).await.err().unwrap();
            assert!(!error.contains("must not leave"));
        })
        .await;
    task.abort();
}

#[tokio::test]
async fn real_tls_hosts_private_module_and_enrollment_are_scoped() {
    let h = crate::phone::tests::service();
    let socket = reserve(0).await.unwrap();
    let addr = socket.local_addr().unwrap();
    let mut f = form();
    f.public_port = addr.port();
    f.local_port = addr.port();
    let origin = f.origin();
    let host = f.host();
    let b = bundle();
    let tls = b.acceptor(&host).unwrap();
    let ticket = auth::random().unwrap();
    let ca = reqwest::Certificate::from_pem(b.chain.as_bytes()).unwrap();
    let http = reqwest::Client::builder()
        .no_proxy()
        .resolve(&host, addr)
        .add_root_certificate(ca)
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    {
        let mut s = h.state.lock().await;
        s.vault.direct = Some(Config {
            form: f,
            enabled: false,
            install: ticket.clone(),
            record: None,
            cert: Some(b),
            account: None,
            pending_txt: None,
            retry_after: 0,
        });
        s.vault.switch(true).unwrap();
        s.phone.until = auth::now() + 60;
    }
    let _listener = server::Listener::start(socket, h.clone(), tls, host);
    let get = |path: &str| http.get(format!("{origin}/{path}"));
    let post = |path: &str| {
        http.post(format!("{origin}/{path}"))
            .header("X-SiriBridge", "1")
            .json(&json!({}))
    };
    assert_eq!(get("health").send().await.unwrap().status(), 200);
    assert_eq!(
        get("health")
            .header("Host", "wrong.invalid")
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        get("SiriBridge.sgmodule").send().await.unwrap().status(),
        404
    );
    let m = get(&format!("SiriBridge.sgmodule?install={ticket}"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        m.contains("DOMAIN,siri.example.com,DIRECT")
            && !m.contains("TAILSCALE")
            && m.contains(&ticket)
    );
    let js = get(&format!("client/v1/request.js?v=0.3.0&install={ticket}"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(js.contains(&origin) && !js.contains("fixture"));
    assert_eq!(post("siri/ask").send().await.unwrap().status(), 401);
    assert_eq!(post("device/pair").send().await.unwrap().status(), 404);
    let pair = post("device/pair")
        .header("X-SiriBridge-Install", &ticket)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = pair["device"].as_str().unwrap();
    assert!(!js.contains(token));
    let check = || post("device/check").bearer_auth(token).send();
    let pending = check().await.unwrap().json::<Value>().await.unwrap();
    assert_eq!(pending["code"], pair["code"]);
    {
        let mut s = h.state.lock().await;
        s.vault.paired = Some(format!("{:x}", Sha256::digest(token)));
    }
    assert_eq!(
        check().await.unwrap().json::<Value>().await.unwrap()["paired"],
        true
    );
}

#[test]
fn local_router_hint_omits_virtual_interfaces() {
    let ip = Ipv4Addr::new(192, 168, 1, 100);
    let sample = format!(
        "utun1: flags=\n  inet {ip} netmask\nen0: flags=\n  inet {ip} netmask\nen1: flags=\n  inet {} netmask",
        Ipv4Addr::new(100, 64, 1, 5)
    );
    assert_eq!(interface_targets(&sample), vec![ip]);
}
#[tokio::test]
async fn changes_during_preview_leave_the_original_link_untouched() {
    let (url, cloud, task) = cloud().await;
    ENDPOINT
        .scope(url, async {
            let h = crate::phone::tests::service();
            let mut f = form();
            f.local_port = reserve(0).await.unwrap().local_addr().unwrap().port();
            h.state.lock().await.vault.paired = Some("original".into());
            let plan = prepare(&h, f).await.unwrap();
            cloud.lock().unwrap().row = Some(json!({"RR":"siri","Type":"CNAME"}));
            assert!(activate(&h, &plan.id).await.is_err());
            let s = h.state.lock().await;
            assert!(s.vault.direct.is_none());
            assert_eq!(s.vault.paired.as_deref(), Some("original"));
            assert!(
                cloud
                    .lock()
                    .unwrap()
                    .ops
                    .iter()
                    .all(|op| op == "DescribeDomainRecords")
            );
        })
        .await;
    task.abort();
}
