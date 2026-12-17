//! In-memory ACME and ephemeral loopback TLS. No external certificates or DNS access.
use super::*;
use axum::{
    body::{Body, Bytes, to_bytes},
    http::{Request, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use instant_acme::{BodyWrapper, BytesResponse, HttpClient};
use rcgen::{CertificateParams, CertificateSigningRequestParams, KeyPair};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};
use uuid::Uuid;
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
                    json!({"status":"pending","identifier":{"type":"dns","value":"siri.example.com"},"challenges":[{"type":"tls-alpn-01","status":"pending","url":"https://ca.invalid/ready","token":"synthetic"}]})
                }
                "/ready" => {
                    json!({"type":"tls-alpn-01","status":"pending","url":"https://ca.invalid/ready","token":"synthetic"})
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
    Form::parse("siri.example.com").unwrap()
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
fn https_only_and_authority_validation() {
    assert_eq!(form().origin(), "https://siri.example.com");
    assert_eq!(
        Form::parse("https://SIRI.example.com:8443/")
            .unwrap()
            .origin(),
        "https://siri.example.com:8443"
    );
    for bad in [
        "",
        "http://example.com",
        "example.com/test",
        "example.com?debug",
        "example.com:0",
        "localhost",
        "mini.example.ts.net",
        "https://u:pw@example.com",
        "*.test.invalid",
        "one.domain,INJECT",
        "127.0.0.1",
    ] {
        assert!(Form::parse(bad).is_err());
    }
    let b = bundle();
    assert!(b.acceptor("other.example.com").is_err());
    assert!(cert::Bundle::parse(&form().host(), b.chain, bundle().key).is_err());
}
#[test]
fn previous_keychain_data_is_upgraded_without_cloud_credentials() {
    let mut v = Vault {
        direct: Some(Config::for_form(form(), None).unwrap()),
        ..Default::default()
    };
    v.paired = Some("sample".into());
    let mut data = json!(v);
    data["direct"]["form"]["keyId"] = json!("old-id");
    data["direct"]["form"]["secret"] = json!("legacy-fixture");
    data["direct"]["record"] = Value::Null;
    let (saved, changed) = Vault::decode(&serde_json::to_vec(&data).unwrap()).unwrap();
    assert!(changed);
    assert_eq!(saved.paired.as_deref(), Some("sample"));
    let clean = serde_json::to_string(&saved).unwrap();
    assert!(!clean.contains("legacy-fixture") && !clean.contains("old-id"));
    assert!(!Vault::decode(clean.as_bytes()).unwrap().1);
}
#[tokio::test]
async fn issue_restart_renew_and_stop_preserves_pairing_isolation() {
    let h = crate::phone::tests::service();
    let mut f = form();
    f.local_port = reserve(0).await.unwrap().local_addr().unwrap().port();
    {
        let mut s = h.state.lock().await;
        s.vault.address = "https://mini.example.ts.net".into();
        s.vault.paired = Some("previous".into());
    }
    activate(&h, Config::for_form(f, None).unwrap())
        .await
        .unwrap();
    let mut c = h.state.lock().await.vault.direct.clone().unwrap();
    let old = c.cert.as_ref().unwrap().chain.clone();
    assert!(c.account.is_some() && h.state.lock().await.vault.paired.is_none());
    let snapshot = serde_json::to_string(&status(&*h.state.lock().await)).unwrap();
    for secret in ["PRIVATE KEY", &c.install] {
        assert!(!snapshot.contains(secret));
    }
    let (v, _) = Vault::decode(&serde_json::to_vec(&h.state.lock().await.vault).unwrap()).unwrap();
    assert!(v.public() && v.direct.unwrap().account.is_some());
    c.cert.as_mut().unwrap().renew_at = 1;
    maintain(&h, &mut c).await.unwrap();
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
    s.vault.paired = Some("direct-proof".into());
    drop(s);
    disable(&h).await.unwrap();
    let s = h.state.lock().await;
    assert!(!status(&s).listening && !s.vault.public());
    assert_eq!(s.vault.paired.as_deref(), Some("previous"));
    assert_eq!(s.vault.other.paired.as_deref(), Some("direct-proof"));
}

#[tokio::test]
async fn challenge_alpn_serves_only_the_expected_sni_and_digest() {
    let h = crate::phone::tests::service();
    let socket = reserve(0).await.unwrap();
    let addr = socket.local_addr().unwrap();
    let listener = server::Listener::start(socket, h, form().host());
    let data = [23u8; 32];
    listener
        .control
        .challenge(Some(cert::challenge_tls(&form().host(), &data).unwrap()));
    let probe = |name: &'static str| {
        tokio::task::spawn_blocking(move || {
            std::process::Command::new("openssl")
                .args([
                    "s_client",
                    "-connect",
                    &addr.to_string(),
                    "-alpn",
                    "acme-tls/1",
                    "-servername",
                    name,
                    "-showcerts",
                ])
                .stdin(std::process::Stdio::null())
                .output()
                .unwrap()
                .stdout
        })
    };
    use tokio_rustls::rustls::pki_types::{CertificateDer, pem::PemObject};
    use x509_parser::prelude::{FromDer, X509Certificate};
    let bytes = probe("siri.example.com").await.unwrap();
    let leaf = CertificateDer::from_pem_slice(&bytes).unwrap();
    let (_, x) = X509Certificate::from_der(leaf.as_ref()).unwrap();
    let ext = x
        .extensions()
        .iter()
        .find(|e| e.oid.to_id_string() == "1.3.6.1.5.5.7.1.31")
        .unwrap();
    assert!(ext.critical);
    assert_eq!(&ext.value[2..], &data);
    assert!(CertificateDer::from_pem_slice(&probe("other.example.com").await.unwrap()).is_err());
    listener.control.challenge(None);
    assert!(CertificateDer::from_pem_slice(&probe("siri.example.com").await.unwrap()).is_err());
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
            cert: Some(b),
            account: None,
            retry_after: 0,
        });
        s.vault.switch(true).unwrap();
        s.phone.until = auth::now() + 60;
    }
    let listener = server::Listener::start(socket, h.clone(), host);
    listener.control.normal(Some(tls));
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

#[test]
fn dns_preview_distinguishes_fake_ip_and_local_from_public_answers() {
    let wan = Ipv4Addr::new(8, 8, 8, 8);
    assert_eq!(dns_warning(&[wan]), None);
    for b in [18, 19] {
        let synthetic = Ipv4Addr::new(198, b, 0, 42);
        assert!(!public_ipv4(synthetic));
        assert!(dns_warning(&[wan, synthetic]).unwrap().contains("Fake-IP"));
    }
    assert!(
        dns_warning(&[Ipv4Addr::LOCALHOST])
            .unwrap()
            .contains("非公网")
    );
}
