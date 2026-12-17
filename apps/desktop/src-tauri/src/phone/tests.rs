use super::*;
use crate::Hub;
use std::sync::{Arc, atomic::AtomicBool};
use tokio::sync::{Mutex, Semaphore};

const ADDRESS: &str = "https://mini.example.ts.net";

#[tokio::test]
async fn private_checks_ignore_proxies_and_refuse_redirects() {
    use axum::response::Redirect;
    let sock = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = sock.local_addr().unwrap();
    // Reserve a second loopback port that will never respond to proxy requests.
    let proxy = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let proxy_address = format!("http://{}", proxy.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let router = Router::new()
            .route("/health", get(|| async { "ok" }))
            .route("/next", get(|| async { Redirect::temporary("/health") }));
        axum::serve(sock, router).await.unwrap()
    });
    let builder = reqwest::Client::builder().proxy(reqwest::Proxy::all(proxy_address).unwrap());
    let client = tailnet_client(builder).unwrap();
    let health = client
        .get(format!("http://{addr}/health"))
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .unwrap();
    assert_eq!(health.text().await.unwrap(), "ok");
    let next = client
        .get(format!("http://{addr}/next"))
        .timeout(Duration::from_secs(2))
        .send()
        .await
        .unwrap();
    assert_eq!(next.status(), StatusCode::TEMPORARY_REDIRECT);
    server.abort();
}

pub(super) fn service() -> Service {
    Arc::new(Hub {
        http: reqwest::Client::builder().no_proxy().build().unwrap(),
        state: Mutex::new(Live {
            verified: true,
            ..Live::default()
        }),
        access: Semaphore::new(1),
        listening: AtomicBool::new(true),
        instance: "fixture".to_owned(),
        ui: None,
    })
}

pub(super) fn headers(key: Option<&str>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert("x-siribridge", "1".parse().unwrap());
    if let Some(key) = key {
        headers.insert("authorization", format!("Bearer {key}").parse().unwrap());
    }
    headers
}

fn question() -> Json<Input> {
    Json(Input {
        text: "fixture".into(),
        image: None,
        kind: "ask".into(),
        session: None,
        previous: None,
        clock: None,
    })
}

#[test]
fn only_https_tailnet_origins_are_accepted() {
    assert_eq!(
        normalize("  https://mini.example.ts.net/ ").unwrap(),
        ADDRESS
    );
    for addr in [
        "http://mini.example.ts.net",
        "https://example.ts.net",
        "https://mini.example.ts.net.evil.invalid",
        "https://user@mini.example.ts.net",
        "https://mini.example.ts.net/?q=test",
        "https://mini.example.ts.net/other",
        "https://mini.example.ts.net/#test",
        "https://localhost",
    ] {
        assert!(normalize(addr).is_err(), "{addr}");
    }
}

#[tokio::test]
async fn pairing_requires_an_open_window_and_local_consent() {
    let hub = service();
    let state = State(hub.clone());
    assert_eq!(
        request_pair(state.clone(), headers(None)).await.0,
        StatusCode::FORBIDDEN
    );
    hub.state.lock().await.phone.until = auth::now() + 300;
    let mut browser = headers(None);
    browser.insert("origin", "https://example.invalid".parse().unwrap());
    for bad in [HeaderMap::new(), browser] {
        assert_eq!(
            request_pair(state.clone(), bad).await.0,
            StatusCode::FORBIDDEN
        );
    }
    let (status, Json(reply)) = request_pair(state.clone(), headers(None)).await;
    assert_eq!(status, StatusCode::OK);
    let key = reply["device"].as_str().unwrap();
    assert_eq!(key.len(), 43);
    let code = reply["code"].as_str().unwrap();
    assert_eq!(code.len(), 6);
    assert!(code.bytes().all(|c| c.is_ascii_digit()));
    assert_eq!(
        request_pair(state.clone(), headers(None)).await.0,
        StatusCode::CONFLICT
    );
    let proof = headers(Some(key));
    let (_, Json(status)) = check_pair(state.clone(), proof.clone()).await;
    assert_eq!(status, json!({"code":code}));
    assert_eq!(
        siri(state.clone(), proof.clone(), question()).await.0,
        StatusCode::UNAUTHORIZED
    );
    let mut s = hub.state.lock().await;
    assert_eq!(s.phone.pending.as_ref().unwrap().1, hash(key));
    s.phone.until = auth::now();
    assert!(info(&s, true).code.is_none());
    drop(s);
    assert_eq!(check_pair(state, proof).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn credentials_are_bound_to_one_device_and_revocable() {
    let hub = service();
    let state = State(hub.clone());
    let key = auth::random().unwrap();
    let proof = headers(Some(&key));
    {
        let mut s = hub.state.lock().await;
        s.vault.paired = Some(hash(&key));
        s.verified = false;
    }
    let (_, Json(reply)) = check_pair(state.clone(), proof.clone()).await;
    assert_eq!(reply, json!({"paired":true}));
    {
        let s = hub.state.lock().await;
        assert!(s.phone.last_check.is_some());
        assert!(s.phone.last_seen.is_none());
        assert!(s.phone.last_success.is_none());
        assert_eq!(s.count, 0);
    }
    let unrelated = headers(Some(&auth::random().unwrap()));
    assert_eq!(
        check_pair(state.clone(), unrelated).await.0,
        StatusCode::UNAUTHORIZED
    );
    let mut browser = proof.clone();
    browser.insert("origin", "null".parse().unwrap());
    assert_eq!(
        check_pair(state.clone(), browser).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        siri(state.clone(), proof.clone(), question()).await.0,
        StatusCode::FORBIDDEN
    );
    hub.state.lock().await.vault.paired = None;
    assert_eq!(
        siri(state, proof, question()).await.0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn check_only_is_authenticated_and_stops_old_clients_before_inference() {
    let hub = service();
    let state = State(hub.clone());
    let key = auth::random().unwrap();
    let proof = headers(Some(&key));
    {
        let mut s = hub.state.lock().await;
        s.vault.paired = Some(hash(&key));
        s.phone.check_only = true;
        s.verified = false;
    }
    assert_eq!(
        check_pair(state.clone(), headers(None)).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        siri(state.clone(), headers(None), question()).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert!(hub.state.lock().await.phone.last_check.is_none());
    let (_, Json(reply)) = check_pair(state.clone(), proof.clone()).await;
    assert_eq!(reply, json!({"paired":true,"checkOnly":true}));
    let mut legacy = question();
    legacy.image = Some("data:image/png;base64,iVBORw0KGgo=".into());
    let (status, Json(answer)) = siri(state.clone(), proof.clone(), legacy).await;
    assert_eq!(status, StatusCode::OK);
    assert!(answer["answer"].as_str().unwrap().contains("未调用模型"));
    {
        let mut s = hub.state.lock().await;
        assert_eq!(s.count, 0);
        assert!(s.phone.last_check.is_some());
        assert!(s.phone.last_seen.is_none() && s.phone.last_success.is_none());
        assert!(s.phone.approval.is_none());
        s.phone.check_only = false;
    }
    assert_eq!(
        siri(state, proof, question()).await.0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn vision_without_an_image_is_not_a_login_or_consent_error() {
    let hub = service();
    let key = auth::random().unwrap();
    {
        let mut state = hub.state.lock().await;
        state.vault.paired = Some(hash(&key));
        state.phone.next_allowed = auth::now() + 5;
        state.phone.last_seen = Some(100);
        state.phone.last_success = Some(101);
        state.phone.model_ms = Some(800);
    }
    let mut input = question();
    input.kind = "vision".into();
    let (status, Json(reply)) = siri(State(hub.clone()), headers(Some(&key)), input).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(reply["error"].as_str().unwrap().contains("没有收到照片"));
    let s = hub.state.lock().await;
    assert_eq!(s.phone.last_seen, Some(100));
    assert_eq!(s.phone.last_success, Some(101));
    assert_eq!(s.phone.model_ms, Some(800));
    assert!(s.phone.approval.is_none());
    assert_eq!(s.count, 0);
}

#[tokio::test]
async fn image_declined_on_mac_stops_before_model_call() {
    let hub = service();
    let key = auth::random().unwrap();
    {
        let mut s = hub.state.lock().await;
        s.vault.paired = Some(hash(&key));
        s.vault.model = "fixture".into();
        s.vault.config.settings.photo_policy = "confirm".into();
        s.models.push(provider::Model {
            id: "fixture".into(),
            name: "test".into(),
            images: true,
        });
    }
    let mut input = question();
    input.image = Some("data:image/png;base64,iVBORw0KGgo=".into());
    let server = tokio::spawn(siri(State(hub.clone()), headers(Some(&key)), input));
    timeout(Duration::from_secs(2), async {
        loop {
            if let Some((_, tx)) = hub.state.lock().await.phone.approval.take() {
                assert!(tx.send(Grant::Refuse).is_ok());
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let (status, Json(reply)) = server.await.unwrap();
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(reply["error"].as_str().unwrap().contains("未确认图片"));
    let s = hub.state.lock().await;
    assert!(s.phone.approval.is_none() && s.phone.last_success.is_none());
    assert!(s.phone.approval_ms.is_some() && s.phone.model_ms.is_none());
}

#[test]
fn attachments_must_be_small_inline_images_without_extra_fields() {
    assert!(!validate_image("https://example.invalid/image.png"));
    assert!(!validate_image("data:image/png;base64,dGVzdA=="));
    assert!(!validate_image("data:image/jpeg;base64,iVBORw0KGgo="));
    assert!(!validate_image(&"a".repeat(3_950_001)));
    assert!(
        serde_json::from_value::<Input>(json!({"kind":"ask","text":"sample","model":"arbitrary"}))
            .is_err()
    );
    assert!(
        serde_json::from_value::<Input>(
            json!({"kind":"ask","text":"sample","approved_images":true})
        )
        .is_err()
    );
}

#[tokio::test]
async fn module_contains_no_device_credential_or_account_data() {
    let hub = service();
    let sock = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = sock.local_addr().unwrap();
    let app = routes(hub.clone());
    let server = tokio::spawn(async move { axum::serve(sock, app).await.unwrap() });
    let get = |path: &str| hub.http.get(format!("http://{addr}/{path}")).send();
    assert_eq!(
        get("SiriBridge.sgmodule").await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    let secret = auth::random().unwrap();
    {
        let mut s = hub.state.lock().await;
        s.vault.paired = Some(hash(&secret));
        s.vault.address = ADDRESS.into();
    }
    let health = get("health").await.unwrap().json::<Value>().await.unwrap();
    assert_eq!(health, json!({"instance":"fixture","service":"SiriBridge"}));
    for path in ["health/check", "health/check.js"] {
        let r = get(path).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers()["cache-control"], "no-store");
        if path == "health/check" {
            assert!(
                r.headers()["content-security-policy"]
                    .to_str()
                    .unwrap()
                    .contains("connect-src 'self'")
            );
        }
        let body = r.text().await.unwrap();
        for private in [
            ADDRESS,
            &secret,
            &hash(&secret),
            "/siri/ask",
            "/device/",
            "localStorage",
        ] {
            assert!(!body.contains(private));
        }
    }
    for path in ["SiriBridge.sgmodule", "client/v1/request.js"] {
        let r = get(path).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(r.headers()["cache-control"], "no-store");
        let body = r.text().await.unwrap();
        assert!(body.contains(ADDRESS));
        assert!(!body.contains("__BRIDGE") && !body.contains(&hash(&secret)));
        if path.ends_with(".sgmodule") {
            assert!(body.contains("DOMAIN,mini.example.ts.net,TAILSCALE"));
            assert!(!body.contains("DOMAIN-SUFFIX"));
            assert!(body.contains("/client/v1/request.js?v=0.2.2,"));
        }
    }
    for path in ["v1/responses", "v1/models", "auth/callback"] {
        assert_eq!(get(path).await.unwrap().status(), StatusCode::NOT_FOUND);
    }
    server.abort();
}
