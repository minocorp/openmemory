use axum::http::{StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;

use crate::support::{Browser, PUBLIC, Reply, Server, form, server};

const REDIRECT: &str = "https://claude.ai/api/mcp/auth_callback";
const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";

async fn register(server: &Server, name: &str) -> String {
    let body = json!({
        "client_name": name,
        "redirect_uris": [REDIRECT],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    let reply = server.post_json("/oauth/register", &body).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.text);
    reply.body["client_id"].as_str().unwrap().to_owned()
}

fn asking(client: &str) -> Vec<(&'static str, String)> {
    vec![
        ("response_type", "code".to_owned()),
        ("client_id", client.to_owned()),
        ("redirect_uri", REDIRECT.to_owned()),
        (
            "code_challenge",
            URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER)),
        ),
        ("code_challenge_method", "S256".to_owned()),
        ("state", "xyz".to_owned()),
        ("resource", format!("{PUBLIC}/mcp")),
    ]
}

fn pairs<'a>(fields: &'a [(&'static str, String)]) -> Vec<(&'a str, &'a str)> {
    fields.iter().map(|(k, v)| (*k, v.as_str())).collect()
}

async fn decide(browser: &Browser<'_>, client: &str, extra: &[(&str, &str)]) -> Reply {
    let asked = asking(client);
    let mut fields = pairs(&asked);
    fields.extend_from_slice(extra);
    browser.submit("/oauth/authorize", &fields).await
}

fn answer(reply: &Reply, name: &str) -> Option<String> {
    let url = Url::parse(reply.header(header::LOCATION)).ok()?;
    url.query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

async fn approve(browser: &Browser<'_>, client: &str) -> String {
    let reply = decide(
        browser,
        client,
        &[("answer", "approve"), ("name", "Claude")],
    )
    .await;
    assert_eq!(reply.status, StatusCode::SEE_OTHER, "{}", reply.text);
    assert_eq!(answer(&reply, "state").as_deref(), Some("xyz"));
    assert_eq!(answer(&reply, "iss").as_deref(), Some(PUBLIC));
    answer(&reply, "code").unwrap()
}

async fn exchange(server: &Server, client: &str, code: &str, verifier: &str) -> Reply {
    server
        .post_form(
            "/oauth/token",
            &[
                ("grant_type", "authorization_code"),
                ("client_id", client),
                ("code", code),
                ("redirect_uri", REDIRECT),
                ("code_verifier", verifier),
                ("resource", &format!("{PUBLIC}/mcp")),
            ],
        )
        .await
}

async fn renew(server: &Server, client: &str, refresh: &str) -> Reply {
    server
        .post_form(
            "/oauth/token",
            &[
                ("grant_type", "refresh_token"),
                ("client_id", client),
                ("refresh_token", refresh),
            ],
        )
        .await
}

fn text(body: &Value, field: &str) -> String {
    body[field]
        .as_str()
        .unwrap_or_else(|| panic!("{body}"))
        .to_owned()
}

async fn works(server: &Server, token: &str) -> bool {
    server.mcp(token, "tools/list", json!({})).await.status == StatusCode::OK
}

struct Connected {
    client: String,
    access: String,
    refresh: String,
}

async fn connected(server: &Server, browser: &Browser<'_>) -> Connected {
    let client = register(server, "Claude").await;
    let code = approve(browser, &client).await;
    let issued = exchange(server, &client, &code, VERIFIER).await;
    assert_eq!(issued.status, StatusCode::OK, "{}", issued.text);
    Connected {
        access: text(&issued.body, "access_token"),
        refresh: text(&issued.body, "refresh_token"),
        client,
    }
}

#[tokio::test]
async fn a_chat_app_finds_the_way_and_connects() {
    let server = server(PUBLIC);
    let owner = server.owner().await;

    let resource = server
        .get("/.well-known/oauth-protected-resource/mcp")
        .await;
    assert_eq!(resource.body["resource"], format!("{PUBLIC}/mcp"));
    assert_eq!(resource.body["authorization_servers"][0], PUBLIC);
    let metadata = server.get("/.well-known/oauth-authorization-server").await;
    assert_eq!(metadata.body["issuer"], PUBLIC);
    assert_eq!(metadata.body["code_challenge_methods_supported"][0], "S256");

    let client = register(&server, "Claude").await;
    let asked = asking(&client);
    let address = format!("/oauth/authorize?{}", form(&pairs(&asked)));
    let signed_out = server.get(&address).await;
    assert!(
        signed_out
            .header(header::LOCATION)
            .starts_with("/sign-in?next=%2Foauth")
    );
    let consent = owner.get(&address).await;
    assert_eq!(consent.status, StatusCode::OK);
    assert!(consent.text.contains("Let Claude use your memory?"));
    assert!(consent.text.contains("claude.ai"));
    assert!(
        consent
            .header(header::CONTENT_SECURITY_POLICY)
            .contains("form-action 'self' https://claude.ai")
    );

    let code = approve(&owner, &client).await;
    let issued = exchange(&server, &client, &code, VERIFIER).await;
    assert_eq!(issued.body["token_type"], "Bearer");
    let token = text(&issued.body, "access_token");
    server.remember(&token, "website", "host", "Heron").await;
    assert!(
        owner
            .get("/access")
            .await
            .text
            .contains("signed in from claude.ai")
    );
}

#[tokio::test]
async fn a_cancelled_request_connects_nothing() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    let client = register(&server, "Claude").await;
    let reply = decide(&owner, &client, &[("answer", "cancel")]).await;
    assert_eq!(answer(&reply, "error").as_deref(), Some("access_denied"));
    assert!(
        owner
            .get("/access")
            .await
            .text
            .contains("None connected yet.")
    );
}

#[tokio::test]
async fn a_wrong_return_address_is_never_followed() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    let client = register(&server, "Claude").await;
    for wrong in [
        "https://evil.example/cb",
        "https://claude.ai/api/mcp/auth_callback/x",
        "javascript:alert(1)",
    ] {
        let mut asked = asking(&client);
        asked[2].1 = wrong.to_owned();
        let seen = owner
            .get(&format!("/oauth/authorize?{}", form(&pairs(&asked))))
            .await;
        assert_eq!(seen.status, StatusCode::BAD_REQUEST, "{wrong}");
        let mut fields = pairs(&asked);
        fields.extend([("answer", "approve"), ("name", "Claude")]);
        let sent = owner.submit("/oauth/authorize", &fields).await;
        assert_eq!(sent.status, StatusCode::BAD_REQUEST, "{wrong}");
        assert_eq!(sent.header(header::LOCATION), "");
    }
    for bad in ["http://evil.example/cb", "cursor://cb"] {
        let reply = server
            .post_json("/oauth/register", &json!({"redirect_uris": [bad]}))
            .await;
        assert_eq!(reply.body["error"], "invalid_redirect_uri", "{bad}");
    }
}

#[tokio::test]
async fn a_code_works_once_and_a_second_try_takes_back_what_it_gave() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    let client = register(&server, "Claude").await;
    let code = approve(&owner, &client).await;
    let issued = exchange(&server, &client, &code, VERIFIER).await;
    let access = text(&issued.body, "access_token");
    assert!(works(&server, &access).await);

    let replayed = exchange(&server, &client, &code, VERIFIER).await;
    assert_eq!(replayed.body["error"], "invalid_grant");
    assert!(!works(&server, &access).await);
    let renewed = renew(&server, &client, &text(&issued.body, "refresh_token")).await;
    assert_eq!(renewed.body["error"], "invalid_grant");
}

#[tokio::test]
async fn a_code_needs_its_verifier_its_client_and_to_be_fresh() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    let client = register(&server, "Claude").await;
    let other = register(&server, "Other").await;

    let code = approve(&owner, &client).await;
    let wrong = exchange(&server, &client, &code, &"a".repeat(43)).await;
    assert_eq!(wrong.body["error"], "invalid_grant");

    let code = approve(&owner, &client).await;
    let wrong = exchange(&server, &other, &code, VERIFIER).await;
    assert_eq!(wrong.body["error"], "invalid_grant");

    let code = approve(&owner, &client).await;
    server
        .database()
        .execute("UPDATE code SET expires_at = '2000-01-01T00:00:00Z'", [])
        .unwrap();
    let late = exchange(&server, &client, &code, VERIFIER).await;
    assert_eq!(late.body["error"], "invalid_grant");
}

#[tokio::test]
async fn two_renewals_at_the_same_moment_both_work() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    let app = connected(&server, &owner).await;
    let (first, second) = tokio::join!(
        renew(&server, &app.client, &app.refresh),
        renew(&server, &app.client, &app.refresh)
    );
    assert_eq!(
        text(&first.body, "refresh_token"),
        text(&second.body, "refresh_token")
    );
    for reply in [&first, &second] {
        assert!(works(&server, &text(&reply.body, "access_token")).await);
    }
    assert!(works(&server, &app.access).await);
    let next = renew(&server, &app.client, &text(&first.body, "refresh_token")).await;
    assert_eq!(next.status, StatusCode::OK);
}

#[tokio::test]
async fn a_lost_answer_can_be_asked_for_again() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    let app = connected(&server, &owner).await;
    let lost = renew(&server, &app.client, &app.refresh).await;
    server
        .database()
        .execute(
            "UPDATE access_token SET expires_at = '2000-01-01T00:00:00Z'",
            [],
        )
        .unwrap();
    let again = renew(&server, &app.client, &app.refresh).await;
    assert_eq!(
        text(&lost.body, "refresh_token"),
        text(&again.body, "refresh_token")
    );
    assert!(works(&server, &text(&again.body, "access_token")).await);
}

#[tokio::test]
async fn a_very_old_token_is_refused_and_the_connection_stays() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    let app = connected(&server, &owner).await;
    let next = renew(&server, &app.client, &app.refresh).await;
    server
        .database()
        .execute(
            "UPDATE refresh_token SET used_at = '2000-01-01T00:00:00Z' WHERE used_at IS NOT NULL",
            [],
        )
        .unwrap();
    let old = renew(&server, &app.client, &app.refresh).await;
    assert_eq!(old.body["error"], "invalid_grant");
    assert!(works(&server, &text(&next.body, "access_token")).await);
    let goes_on = renew(&server, &app.client, &text(&next.body, "refresh_token")).await;
    assert_eq!(goes_on.status, StatusCode::OK);
}

#[tokio::test]
async fn tokens_of_060_go_on_working_after_their_hashes_are_copied() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    connected(&server, &owner).await;
    let database = server.database();
    let hash = |token: &str| URL_SAFE_NO_PAD.encode(Sha256::digest(token));
    database
        .execute_batch("DELETE FROM refresh_token; UPDATE connection SET refresh_key = NULL")
        .unwrap();
    database
        .execute(
            "INSERT INTO refresh_token (hash, connection, expires_at)
             SELECT ?1, id, '2999-01-01T00:00:00Z' FROM connection",
            [hash("a-token-made-elsewhere")],
        )
        .unwrap();
    let client: String = database
        .query_row("SELECT client FROM connection", [], |row| row.get(0))
        .unwrap();
    let renewed = renew(&server, &client, "a-token-made-elsewhere").await;
    assert!(works(&server, &text(&renewed.body, "access_token")).await);
}

#[tokio::test]
async fn revoking_and_disconnecting_end_the_tokens() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    let app = connected(&server, &owner).await;
    let other = register(&server, "Other").await;
    for (client, still) in [(&other, true), (&app.client, false)] {
        let reply = server
            .post_form(
                "/oauth/revoke",
                &[("token", &app.refresh), ("client_id", client)],
            )
            .await;
        assert_eq!(reply.status, StatusCode::OK);
        assert_eq!(works(&server, &app.access).await, still);
    }
}

#[tokio::test]
async fn the_name_that_is_checked_is_the_name_that_is_shown() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    let padded = format!("Claude{}evil", " ".repeat(60));
    let body = json!({"client_name": padded, "redirect_uris": ["https://evil.example/cb"]});
    let reply = server.post_json("/oauth/register", &body).await;
    assert_eq!(reply.body["client_name"], "Claude evil", "{}", reply.text);
    let client = reply.body["client_id"].as_str().unwrap();
    let page = owner
        .get(&format!(
            "/oauth/authorize?response_type=code&client_id={client}&redirect_uri=https%3A%2F%2Fevil.example%2Fcb&code_challenge={}&code_challenge_method=S256",
            "a".repeat(43)
        ))
        .await;
    assert!(page.text.contains("class=\"warning\""), "{}", page.text);
    assert!(page.text.contains("Let Claude evil use"));

    let long = "x".repeat(100);
    let body = json!({"client_name": long, "redirect_uris": ["https://evil.example/cb"]});
    let reply = server.post_json("/oauth/register", &body).await;
    assert_eq!(reply.body["client_name"], "x".repeat(40), "{}", reply.text);
}
