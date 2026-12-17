//! Loopback upstream fixtures. The live OAuth flow and Keychain are never used.
use super::*;
use crate::auth::{Credentials, Registration};
use crate::options::{Endpoint, Format, Profile};
use tokio::sync::Mutex;

tokio::task_local! {static UPSTREAM:String;}
pub(crate) fn mock_url() -> crate::Result<String> {
    UPSTREAM
        .try_with(Clone::clone)
        .map_err(|_| "No test service".into())
}
const IMAGE: &str = "data:image/png;base64,iVBORw0KGgo=";
fn input(kind: &str, text: &str, image: Option<&str>, session: Option<&str>) -> Json<Input> {
    Json(Input {
        kind: kind.into(),
        text: text.into(),
        image: image.map(String::from),
        session: session.map(String::from),
        previous: None,
        clock: None,
    })
}
async fn fixture() -> (Service, HeaderMap) {
    let hub = super::tests::service();
    let key = auth::random().unwrap();
    {
        let mut s = hub.state.lock().await;
        s.vault
            .install(Registration {
                id: "fixture".into(),
                sub: "owner".into(),
                label: "sample".into(),
                session: Some(Credentials {
                    access: "mock-access".into(),
                    refresh: None,
                    expires: auth::now() + 3600,
                    scope: "chatgpt.tokens.use.direct".into(),
                }),
            })
            .unwrap();
        s.vault.paired = Some(hash(&key));
        s.vault.model = "fixture".into();
        s.models.push(provider::Model {
            id: "fixture".into(),
            name: "Test".into(),
            images: true,
        });
    }
    (hub, super::tests::headers(Some(&key)))
}
type Record = Arc<Mutex<Vec<Value>>>;
async fn launch(app: Router) -> (String, tokio::task::JoinHandle<()>) {
    let sock = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = sock.local_addr().unwrap();
    let task = tokio::spawn(async move { axum::serve(sock, app).await.unwrap() });
    (format!("http://{addr}"), task)
}
async fn upstream() -> (String, Record, tokio::task::JoinHandle<()>) {
    let rec = Record::default();
    let sink = rec.clone();
    let app=Router::new().route("/",post(move|Json(v):Json<Value>|{
        let sink=sink.clone();async move{
            sink.lock().await.push(v);
            let result=json!({"type":"response.completed","response":{"status":"completed","output":[{"type":"message","content":[{"type":"output_text","text":"blue","annotations":[{"url":"https://example.invalid/test","title":"sample"}]}]}]}});
            format!("data: {result}\n\n")
        }
    }));
    let (url, task) = launch(app).await;
    (url, rec, task)
}
async fn invoke(h: &Service, proof: &HeaderMap, input: Json<Input>, url: &str) -> Reply {
    UPSTREAM
        .scope(url.to_owned(), siri(State(h.clone()), proof.clone(), input))
        .await
}

#[tokio::test]
async fn real_http_history_photo_followup_and_new_chat_are_isolated() {
    let (hub, proof) = fixture().await;
    let (url, calls, server) = upstream().await;
    hub.state.lock().await.vault.config.settings.search = true;
    let (status, Json(first)) = invoke(
        &hub,
        &proof,
        input("vision", "", Some(IMAGE), Some("new")),
        &url,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let id = first["session"].as_str().unwrap();
    assert!(id.starts_with("sess_"));
    let (status, Json(second)) = invoke(
        &hub,
        &proof,
        input("vision", "middle?", None, Some(id)),
        &url,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["session"], second["session"]);
    assert_eq!(second["sources"][0]["title"], "sample");
    hub.state.lock().await.phone.next_allowed = 0;
    let (_, Json(other)) = invoke(
        &hub,
        &proof,
        input("ask", "new topic", None, Some("new")),
        &url,
    )
    .await;
    assert_ne!(first["session"], other["session"]);
    assert_eq!(
        invoke(&hub, &proof, input("ask", "more", None, Some(id)), &url)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        invoke(
            &hub,
            &proof,
            input("compose", "rewrite", None, Some(id)),
            &url
        )
        .await
        .0,
        StatusCode::GONE
    );
    hub.state.lock().await.phone.clear();
    assert_eq!(
        invoke(
            &hub,
            &proof,
            input("vision", "after clear", None, Some(id)),
            &url
        )
        .await
        .0,
        StatusCode::GONE
    );
    let seen = calls.lock().await;
    assert_eq!(seen.len(), 4);
    assert_eq!(
        seen[1]["input"][1],
        json!({"role":"assistant","content":"blue"})
    );
    assert_eq!(seen[1]["input"][2]["content"][1]["image_url"], IMAGE);
    assert_eq!(seen[1]["tools"][0]["type"], "web_search");
    assert_eq!(seen[2]["input"].as_array().unwrap().len(), 1);
    assert!(!seen[2].to_string().contains("base64"));
    assert_eq!(seen[3]["input"].as_array().unwrap().len(), 5);
    for v in seen.iter() {
        assert_eq!(v["store"], false);
        assert!(v.get("previous_response_id").is_none());
        assert!(!v.to_string().contains(id))
    }
    server.abort();
}

#[tokio::test]
async fn disabling_memory_or_blocking_photos_is_enforced_by_the_host() {
    let (h, proof) = fixture().await;
    let (url, calls, server) = upstream().await;
    let shot = || input("vision", "read", Some(IMAGE), Some("new"));
    h.state.lock().await.vault.config.settings.photo_policy = "block".into();
    assert_eq!(
        invoke(&h, &proof, shot(), &url).await.0,
        StatusCode::FORBIDDEN
    );
    {
        let mut s = h.state.lock().await;
        s.vault.config.settings.photo_policy = "auto".into();
        s.vault.config.settings.memory = false;
    }
    let (status, Json(first)) = invoke(&h, &proof, shot(), &url).await;
    assert_eq!(status, StatusCode::OK);
    assert!(first.get("session").is_none());
    assert_eq!(
        h.state.lock().await.phone.memory.stats(auth::now()),
        (0, 0, 0)
    );
    assert_eq!(
        invoke(
            &h,
            &proof,
            input("vision", "follow up", None, Some("new")),
            &url
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(calls.lock().await.len(), 1);
    server.abort();
}

#[tokio::test]
async fn expired_photo_leaves_text_context_without_the_attachment() {
    let (h, proof) = fixture().await;
    let (url, calls, server) = upstream().await;
    let mut chat = Chat::new(false);
    chat.set_photo(
        Some(Arc::new(Zeroizing::new(IMAGE.into()))),
        auth::now() - 180,
        2,
    );
    chat.push("look".into(), "blue".into(), auth::now() - 170);
    let id = chat.name();
    h.state
        .lock()
        .await
        .phone
        .memory
        .commit(chat, 0, auth::now());
    let r = invoke(
        &h,
        &proof,
        input("vision", "translate", None, Some(&id)),
        &url,
    )
    .await;
    assert_eq!(r.0, StatusCode::OK);
    let seen = calls.lock().await;
    assert_eq!(seen[0]["input"][1]["content"], "blue");
    assert!(!seen[0].to_string().contains("base64"));
    assert!(
        seen[0]["instructions"]
            .as_str()
            .unwrap()
            .contains("No original image")
    );
    server.abort();
}

#[tokio::test]
async fn camera_can_resume_its_initial_path_or_the_previous_choice() {
    let (h, proof) = fixture().await;
    let (url, calls, server) = upstream().await;
    let key = format!("sess_{}", uuid::Uuid::new_v4());
    let (status, Json(first)) = invoke(
        &h,
        &proof,
        input("vision", "", Some(IMAGE), Some(&key)),
        &url,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["session"], key);
    let plain = key
        .trim_start_matches("sess_")
        .to_uppercase()
        .replace('-', "");
    let (status, Json(second)) = invoke(
        &h,
        &proof,
        input("vision", "middle", None, Some(&plain)),
        &url,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mut follow = input("vision", "number?", None, Some("sess_alternate"));
    follow.previous = second["choice"].as_str().map(String::from);
    let (status, Json(third)) = invoke(&h, &proof, follow, &url).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(third["session"], "sess_alternate");
    assert_ne!(second["choice"], third["choice"]);
    let mut next = input("vision", "more", None, Some("new"));
    next.previous = third["choice"].as_str().map(String::from);
    assert_eq!(invoke(&h, &proof, next, &url).await.0, StatusCode::OK);
    assert_eq!(
        invoke(
            &h,
            &proof,
            input("vision", "unrelated", None, Some("sess_other")),
            &url
        )
        .await
        .0,
        StatusCode::GONE
    );
    let seen = calls.lock().await;
    assert_eq!(seen.len(), 4);
    for (i, req) in seen.iter().enumerate() {
        assert_eq!(req["input"][2 * i]["content"][1]["image_url"], IMAGE);
        assert!(!req.to_string().contains("choice_"));
    }
    let s = h.state.lock().await;
    assert_eq!(s.phone.events[0].turn, 4);
    assert_eq!(s.phone.memory.stats(auth::now()).0, 1);
    server.abort();
}

#[tokio::test]
async fn settings_and_verification_survive_only_a_matching_restart() {
    let (h, _) = fixture().await;
    let mut vault = h.state.lock().await.vault.clone();
    vault.validated = crate::ValidationStamp::for_vault(&vault, true);
    vault.config.settings.image_minutes = 0;
    vault.config.settings.text_minutes = 90;
    vault.config.settings.photo_policy = "once".into();
    let restore = |value: &crate::Vault| {
        let mut s = Live {
            vault: serde_json::from_slice(&serde_json::to_vec(value).unwrap()).unwrap(),
            ..Live::default()
        };
        s.restore();
        s
    };
    let s = restore(&vault);
    assert!(s.verified && s.models[0].images);
    assert_eq!(s.vault.config.settings.image_minutes, 0);
    assert_eq!(s.vault.config.settings.text_minutes, 90);
    assert_eq!(s.vault.config.settings.photo_policy, "once");
    assert_eq!(s.vault.paired, vault.paired);
    assert_eq!(s.phone.memory.stats(auth::now()).0, 0);
    let mut old = json!(vault);
    for key in ["config", "validated"] {
        old.as_object_mut().unwrap().remove(key);
    }
    let upgraded = restore(&serde_json::from_value(old).unwrap());
    assert!(!upgraded.verified);
    assert_eq!(upgraded.vault.paired, vault.paired);
    assert_eq!(upgraded.vault.config.settings.photo_policy, "auto");
    assert!(upgraded.vault.config.settings.draw.is_empty());
    vault.model = "different".into();
    assert!(!restore(&vault).verified);
    vault.model = "fixture".into();
    vault.accounts[0].id = "other".into();
    assert!(!restore(&vault).verified);
}

#[tokio::test]
async fn one_shot_permission_never_replays_the_photo() {
    let (h, proof) = fixture().await;
    h.state.lock().await.vault.config.settings.photo_policy = "confirm".into();
    let (url, calls, server) = upstream().await;
    let request = invoke(
        &h,
        &proof,
        input("vision", "look", Some(IMAGE), Some("new")),
        &url,
    );
    let grant = async {
        loop {
            let mut s = h.state.lock().await;
            if let Some((_, tx)) = s.phone.approval.take() {
                assert!(s.phone.can_retain);
                assert!(tx.send(Grant::Once).is_ok());
                break;
            }
            drop(s);
            tokio::task::yield_now().await;
        }
    };
    let ((_, Json(first)), ()) = tokio::join!(request, grant);
    let id = first["session"].as_str().unwrap();
    assert_eq!(
        invoke(
            &h,
            &proof,
            input("vision", "translate", None, Some(id)),
            &url
        )
        .await
        .0,
        StatusCode::OK
    );
    let seen = calls.lock().await;
    assert!(seen[0].to_string().contains("base64"));
    assert!(!seen[1].to_string().contains("base64"));
    assert!(
        seen[1]["instructions"]
            .as_str()
            .unwrap()
            .contains("No original image")
    );
    assert_eq!(h.state.lock().await.phone.memory.stats(auth::now()).2, 0);
    server.abort();
}

#[tokio::test]
async fn drawing_and_editing_only_reach_the_opted_in_gateway() {
    let (h, proof) = fixture().await;
    let send = |v| siri(State(h.clone()), proof.clone(), v);
    let request = || input("draw", "test", None, Some("new"));
    assert_eq!(send(request()).await.0, StatusCode::FORBIDDEN);
    let calls = Record::default();
    let dest = calls.clone();
    let mock = move |headers: HeaderMap, Json(v): Json<Value>| {
        let dest = dest.clone();
        async move {
            assert_eq!(headers["authorization"], "Bearer mock-gateway");
            dest.lock().await.push(v);
            Json(
                json!({"data":[{"b64_json":STANDARD.encode(include_bytes!("../../icons/32x32.png"))}]}),
            )
        }
    };
    let (url, server) = launch(
        Router::new()
            .route("/images/generations", post(mock.clone()))
            .route("/images/edits", post(mock)),
    )
    .await;
    {
        let mut s = h.state.lock().await;
        s.vault.address = "https://mini.example.ts.net".to_owned();
        s.vault.config.profiles.push(Profile {
            key: "mock-gateway".into(),
            endpoint: Endpoint {
                id: "img".into(),
                name: "mock".into(),
                format: Format::Responses,
                model: "text".into(),
                drawing: "gpt-image-demo".into(),
                images: true,
                base: url,
            },
        });
        s.vault.config.settings.draw = "img".into();
    }
    let (status, Json(first)) = send(request()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["picture"]["width"], 32);
    assert!(!first.to_string().contains("mock-gateway"));
    let id = first["session"].as_str().unwrap();
    assert_eq!(
        send(input("edit", "change", None, Some(id))).await.0,
        StatusCode::OK
    );
    let key = first["picture"]["url"]
        .as_str()
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
        .to_string();
    assert_eq!(
        media(State(h.clone()), Path(key.clone()), HeaderMap::new())
            .await
            .status(),
        StatusCode::OK
    );
    h.state.lock().await.phone.clear();
    assert_eq!(
        media(State(h.clone()), Path(key), HeaderMap::new())
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let seen = calls.lock().await;
    assert_eq!(seen.len(), 2);
    assert!(
        seen[1]["images"][0]["image_url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;")
    );
    server.abort();
}
