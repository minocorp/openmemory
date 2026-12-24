use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use serde_json::json;

use crate::support::{LOCAL, PUBLIC, server};

#[tokio::test]
async fn on_this_machine_the_first_link_signs_in_at_once_and_only_once() {
    let server = server(LOCAL);
    let link = server.link();

    let mut browser = server.browser();
    let opened = browser.get(&link).await;
    assert_eq!(opened.status, StatusCode::SEE_OTHER);
    assert_eq!(opened.header(header::LOCATION), "/");
    assert!(opened.header(header::SET_COOKIE).starts_with("openmemory="));
    assert!(!opened.header(header::SET_COOKIE).contains("Secure"));
    browser.adopt(&opened);
    assert!(
        browser
            .get("/access")
            .await
            .text
            .contains("Your agents and apps")
    );

    let again = server.browser().get(&link).await;
    assert_eq!(again.status, StatusCode::GONE);
    assert_eq!(again.header(header::SET_COOKIE), "");
}

#[tokio::test]
async fn on_a_public_address_looking_at_a_link_does_not_use_it_up() {
    let server = server(PUBLIC);
    let link = server.link();
    for method in [Method::HEAD, Method::GET, Method::GET] {
        let request = Request::builder()
            .method(method)
            .uri(&link)
            .body(Body::empty())
            .unwrap();
        let seen = server.send(request).await;
        assert_eq!(seen.status, StatusCode::OK);
        assert_eq!(seen.header(header::SET_COOKIE), "");
    }
    let mut browser = server.browser();
    let joined = browser.join(&link, "Ada").await;
    assert_eq!(joined.status, StatusCode::OK, "{}", joined.text);
    let cookie = joined.header(header::SET_COOKIE);
    assert!(cookie.starts_with("__Host-session="), "{cookie}");
    assert!(cookie.contains("Secure") && cookie.contains("HttpOnly"));

    let again = server
        .browser()
        .post(&format!("{link}/start"), json!({"name": "Eve"}))
        .await;
    assert_eq!(again.status, StatusCode::BAD_REQUEST);
    assert_eq!(server.get(&link).await.status, StatusCode::GONE);
}

#[tokio::test]
async fn two_forms_of_one_link_make_one_person() {
    let server = server(PUBLIC);
    let link = server.link();
    let (first, second) = (server.browser(), server.browser());
    let mut started = Vec::new();
    for browser in [&first, &second] {
        let start = browser
            .post(&format!("{link}/start"), json!({"name": "Ada"}))
            .await;
        let credential = browser.create(&start.body["options"]);
        started.push(json!({"ceremony": start.body["ceremony"], "credential": credential}));
    }
    let won = first.post(&link, started.remove(0)).await;
    let lost = second.post(&link, started.remove(0)).await;
    assert_eq!(won.status, StatusCode::OK);
    assert_eq!(lost.status, StatusCode::BAD_REQUEST);
    let people: i64 = server
        .database()
        .query_row("SELECT count(*) FROM person", [], |row| row.get(0))
        .unwrap();
    assert_eq!(people, 1);
}

#[tokio::test]
async fn a_passkey_signs_in_and_signing_out_ends_it() {
    let server = server(PUBLIC);
    let mut owner = server.owner().await;
    let out = owner.submit("/sign-out", &[]).await;
    assert!(out.header(header::SET_COOKIE).contains("Max-Age=0"));
    assert_eq!(owner.get("/access").await.status, StatusCode::SEE_OTHER);

    let start = owner.post("/sign-in/start", json!({})).await;
    let credential = owner.assert(&start.body["options"]);
    let answer = json!({"ceremony": start.body["ceremony"], "credential": credential});
    let signed = owner.post("/sign-in", answer.clone()).await;
    assert_eq!(signed.status, StatusCode::OK, "{}", signed.text);
    owner.adopt(&signed);
    assert_eq!(owner.get("/access").await.status, StatusCode::OK);

    let replayed = owner.post("/sign-in", answer).await;
    assert_eq!(replayed.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn nobody_gets_anything_without_signing_in() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    let token = owner.machine("studio", "Claude Code").await;
    server
        .remember(&token, "secret-project", "code name", "Heron")
        .await;

    let visitor = server.browser();
    for path in [
        "/access",
        "/access.js",
        "/sign-in",
        "/",
        "/healthz",
        "/nowhere",
    ] {
        let reply = visitor.get(path).await;
        assert!(!reply.text.contains("Heron"), "{path}");
        assert!(!reply.text.contains("Ada"), "{path}");
    }
    assert_eq!(
        visitor.get("/access").await.header(header::LOCATION),
        "/sign-in"
    );
    for path in [
        "/access/name",
        "/access/passkeys/start",
        "/access/passkeys/remove",
        "/access/machines",
        "/access/connections/1",
        "/access/connections/1/disconnect",
        "/access/invitations",
        "/access/invitations/cancel",
        "/access/people/1/link",
        "/access/people/1/remove",
        "/oauth/authorize",
    ] {
        let reply = visitor.submit(path, &[("name", "Eve")]).await;
        assert!(
            reply.status.is_redirection() || reply.status.is_client_error(),
            "{path} {}",
            reply.status
        );
    }
    for path in ["/mcp", "/hook"] {
        let reply = server.post_json(path, &json!({})).await;
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{path}");
        assert_eq!(
            reply.header(header::WWW_AUTHENTICATE),
            format!(
                r#"Bearer resource_metadata="{PUBLIC}/.well-known/oauth-protected-resource/mcp""#
            )
        );
    }
    let wrong = server.mcp("wrong", "tools/list", json!({})).await;
    assert!(
        wrong
            .header(header::WWW_AUTHENTICATE)
            .contains("invalid_token")
    );
    assert!(owner.get("/access").await.text.contains("Ada"));
}

#[tokio::test]
async fn another_sites_form_changes_nothing() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    for origin in [Some("https://evil.example"), Some("null"), None] {
        let mut request = Request::post("/access/name")
            .header(header::COOKIE, owner.cookie.as_deref().unwrap())
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        if let Some(origin) = origin {
            request = request.header(header::ORIGIN, origin);
        }
        let reply = server
            .send(request.body(Body::from("name=Mallory")).unwrap())
            .await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{origin:?}");
    }
    assert!(!owner.get("/access").await.text.contains("Mallory"));
}

#[tokio::test]
async fn every_answer_carries_the_security_headers() {
    let server = server(PUBLIC);
    for path in ["/sign-in", "/healthz", "/nowhere"] {
        let reply = server.get(path).await;
        let policy = reply.header(header::CONTENT_SECURITY_POLICY);
        assert!(policy.contains("default-src 'none'"), "{path}");
        assert!(policy.contains("style-src 'sha256-") && !policy.contains("unsafe-inline"));
        assert_eq!(reply.header(header::X_FRAME_OPTIONS), "DENY");
        assert_eq!(reply.header(header::REFERRER_POLICY), "same-origin");
        assert_eq!(reply.header(header::X_CONTENT_TYPE_OPTIONS), "nosniff");
        assert_ne!(reply.header(header::STRICT_TRANSPORT_SECURITY), "");
    }
}

#[tokio::test]
async fn the_ways_in_are_limited_and_tokens_are_not() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    let token = owner.machine("studio", "Claude Code").await;
    let mut last = StatusCode::OK;
    for _ in 0..40 {
        last = server.get("/link/nothing").await.status;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
    for _ in 0..200 {
        let reply = server.mcp(&token, "tools/list", json!({})).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.text);
    }
}
