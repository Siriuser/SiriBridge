use super::*;
use rsa::{RsaPrivateKey, pkcs1::EncodeRsaPrivateKey, traits::PublicKeyParts};
use serde_json::json;
use std::collections::HashMap;

#[test]
fn authorization_binds_a_fresh_pkce_challenge_to_the_callback() {
    let a = Attempt::new(1234, None).unwrap();
    let b = Attempt::new(1234, None).unwrap();
    assert_ne!(a.nonce, b.nonce);
    assert_ne!(a.verifier, b.verifier);
    assert_ne!(a.state, b.state);
    let url = a.url(&Vault::default().host, false);
    let fields: HashMap<_, _> = url.query_pairs().collect();
    assert_eq!(fields["client_id"], REGISTER);
    assert_eq!(fields["resource"], RESOURCE);
    assert_eq!(fields["redirect_uri"], a.callback);
    assert_eq!(fields["code_challenge_method"], "S256");
    assert_eq!(
        fields["code_challenge"],
        URL_SAFE_NO_PAD.encode(Sha256::digest(a.verifier.as_bytes()))
    );
    assert!(!url.as_str().contains(&a.verifier));
    assert!(
        a.parse(&format!("state={}&code=x&client_id=y", b.state))
            .is_none()
    );
    assert!(
        a.parse(&format!("state={0}&state={0}&code=x&client_id=y", a.state))
            .is_none()
    );
    assert!(
        a.parse(&format!("state={}&error=access_denied", a.state))
            .unwrap()
            .is_err()
    );
    let returning = Attempt::new(1234, Some(("client".into(), "user".into()))).unwrap();
    assert!(
        returning
            .parse(&format!(
                "state={}&client_id=different&code=x",
                returning.state
            ))
            .unwrap()
            .is_err()
    );
    assert!(
        returning
            .parse(&format!("state={}&iss=wrong&code=x", returning.state))
            .unwrap()
            .is_err()
    );
}

#[tokio::test]
async fn callback_ignores_unrelated_requests_and_does_not_echo_codes() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let a = Arc::new(Attempt::new(listener.local_addr().unwrap().port(), None).unwrap());
    let task = tokio::spawn(handler(listener, a.clone(), || Ok(())));
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap();
    let url = format!(
        "{}?state={}&client_id=fixture&code=synthetic-code",
        a.callback, a.state
    );
    let wrong_host = client
        .get(&url)
        .header("host", "example.invalid")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_host.status(), StatusCode::BAD_REQUEST);
    let unrelated = client
        .get(format!("{}?state=wrong", a.callback))
        .send()
        .await
        .unwrap();
    assert_eq!(unrelated.status(), StatusCode::BAD_REQUEST);
    let valid = client.get(&url).send().await.unwrap();
    assert_eq!(valid.status(), StatusCode::OK);
    assert_eq!(valid.headers()["cache-control"], "no-store");
    let body = valid.text().await.unwrap();
    assert!(!body.contains("synthetic-code") && !body.contains(&a.state));
    assert_eq!(
        task.await.unwrap().unwrap(),
        ("fixture".to_owned(), "synthetic-code".to_owned())
    );
}

#[test]
fn id_token_requires_a_matching_signature_subject_issuer_audience_and_nonce() {
    // Fresh, in-memory signing material. No saved keys and no identity service.
    let rsa = RsaPrivateKey::new(&mut rand::rngs::OsRng, 2048).unwrap();
    let key = jsonwebtoken::EncodingKey::from_rsa_der(rsa.to_pkcs1_der().unwrap().as_bytes());
    let mut head = jsonwebtoken::Header::new(Algorithm::RS256);
    head.kid = Some("fixture".into());
    let keys: JwkSet = serde_json::from_value(json!({"keys":[{
        "kid":"fixture","kty":"RSA","alg":"RS256",
        "n": URL_SAFE_NO_PAD.encode(rsa.n().to_bytes_be()),
        "e": URL_SAFE_NO_PAD.encode(rsa.e().to_bytes_be())
    }]}))
    .unwrap();
    let claims =
        json!({"sub":"owner","iss":ISSUER,"aud":"app","nonce":"proof","iat":now(),"exp":now()+300});
    let sign = |payload: &serde_json::Value| jsonwebtoken::encode(&head, payload, &key).unwrap();
    let jwt = sign(&claims);
    assert_eq!(verify(&jwt, "app", "proof", &keys).unwrap().sub, "owner");
    assert!(verify(&jwt, "other", "proof", &keys).is_err());
    assert!(verify(&jwt, "app", "wrong", &keys).is_err());
    let mut tampered = jwt.clone().into_bytes();
    let pos = jwt.rfind('.').unwrap() + 1;
    tampered[pos] = if tampered[pos] == b'A' { b'B' } else { b'A' };
    assert!(
        verify(
            std::str::from_utf8(&tampered).unwrap(),
            "app",
            "proof",
            &keys
        )
        .is_err()
    );
    for (field, value) in [
        ("iss", json!("wrong")),
        ("sub", json!("")),
        ("azp", json!("other")),
        ("exp", json!(now() - 60)),
        ("iat", json!(now() + 60)),
    ] {
        let mut altered = claims.clone();
        altered[field] = value;
        assert!(verify(&sign(&altered), "app", "proof", &keys).is_err());
    }
}

#[test]
fn refresh_preserves_omitted_fields_but_obeys_explicit_scope_changes() {
    let reply = |scope: Option<&str>, refresh: Option<&str>| TokenReply {
        access_token: "synthetic".into(),
        token_type: "Bearer".into(),
        expires_in: 3600,
        refresh_token: refresh.map(String::from),
        id_token: None,
        scope: scope.map(String::from),
    };
    assert!(!reply(None, None).session(None).unwrap().allowed());
    let granted = reply(Some(SCOPE), Some("original")).session(None).unwrap();
    let same = reply(None, None).session(Some(&granted)).unwrap();
    assert!(same.allowed());
    assert_eq!(same.refresh, granted.refresh);
    let revoked = reply(Some("openid"), Some("rotated"))
        .session(Some(&same))
        .unwrap();
    assert!(!revoked.allowed());
    assert_eq!(revoked.refresh.as_deref(), Some("rotated"));
}

#[test]
fn changing_accounts_clears_device_and_model() {
    let mut v = Vault::default();
    let user = |id: &str, sub: &str| Registration {
        id: id.into(),
        sub: sub.into(),
        label: "fixture".into(),
        session: None,
    };
    v.install(user("first", "a")).unwrap();
    v.paired = Some("dummy-hash".into());
    v.model = "sample".into();
    assert!(v.install(user("first", "b")).is_err());
    assert!(v.paired.is_some());
    v.install(user("second", "b")).unwrap();
    assert!(v.paired.is_none());
    assert!(v.model.is_empty());
}
