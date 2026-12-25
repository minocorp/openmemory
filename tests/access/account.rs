use axum::http::{StatusCode, header};
use serde_json::json;

use crate::support::{LOCAL, PUBLIC, between, server};

fn connection(page: &str) -> String {
    between(page, "action=\"/access/connections/", "\"")
}

#[tokio::test]
async fn a_limited_connection_sees_only_its_subjects() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    let full = owner.machine("studio", "Claude Code").await;
    server.remember(&full, "website", "host", "Heron").await;
    server
        .remember(&full, "taxes", "accountant", "Plover")
        .await;
    server.remember(&full, "me", "tone", "Curlew").await;

    let narrow = owner.machine("laptop", "Codex").await;
    let page = owner.get("/access").await.text;
    let id = page
        .split("action=\"/access/connections/")
        .filter_map(|part| part.split_once('"'))
        .find(|(id, rest)| !id.contains('/') && rest.contains("value=\"Codex\""))
        .map(|(id, _)| id.to_owned())
        .unwrap();
    let limited = owner
        .submit(
            &format!("/access/connections/{id}"),
            &[("name", "Codex"), ("see", "only"), ("subject", "website")],
        )
        .await;
    assert_eq!(limited.status, StatusCode::SEE_OTHER, "{}", limited.text);

    for query in ["website", "taxes accountant", "tone", ""] {
        let found = server
            .tool(&narrow, "recall", json!({ "query": query }))
            .await;
        assert!(
            !found.contains("Plover") && !found.contains("Curlew"),
            "{found}"
        );
    }
    let found = server
        .tool(&narrow, "recall", json!({"query": "website"}))
        .await;
    assert!(found.contains("Heron"), "{found}");

    let again = owner.machine("laptop", "Codex").await;
    let found = server
        .tool(&again, "recall", json!({"query": "taxes accountant"}))
        .await;
    assert!(!found.contains("Plover"), "the limit is kept: {found}");
    let old = server.mcp(&narrow, "tools/list", json!({})).await;
    assert_eq!(old.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_disconnected_agent_is_refused_at_once() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    let token = owner.machine("studio", "Claude Code").await;
    server.remember(&token, "website", "host", "Heron").await;
    let id = connection(&owner.get("/access").await.text);
    let gone = owner
        .submit(&format!("/access/connections/{id}/disconnect"), &[])
        .await;
    assert_eq!(gone.status, StatusCode::SEE_OTHER);
    let refused = server.mcp(&token, "tools/list", json!({})).await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn a_second_person_keeps_their_own_things_and_can_be_removed() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    let mine = owner.machine("studio", "Claude Code").await;
    server.remember(&mine, "me", "tone", "Curlew").await;
    server.remember(&mine, "website", "host", "Heron").await;

    let mut sam = server.member(&owner, "Sam").await;
    let theirs = sam.machine("desk", "Codex").await;
    server.remember(&theirs, "me", "editor", "Dunlin").await;
    server
        .remember(&theirs, "website", "domain", "Sanderling")
        .await;

    let seen = server
        .tool(&theirs, "recall", json!({"query": "tone website"}))
        .await;
    assert!(seen.contains("Heron") && !seen.contains("Curlew"), "{seen}");
    let seen = server
        .tool(&mine, "recall", json!({"query": "editor website"}))
        .await;
    assert!(
        seen.contains("Sanderling") && !seen.contains("Dunlin"),
        "{seen}"
    );

    let page = owner.get("/access").await.text;
    let mine_id = connection(&page);
    for reply in [
        sam.submit(&format!("/access/connections/{mine_id}/disconnect"), &[])
            .await,
        sam.submit("/access/invitations", &[]).await,
        sam.submit("/access/people/1/remove", &[]).await,
        sam.submit("/access/people/1/link", &[]).await,
    ] {
        assert_eq!(reply.status, StatusCode::NOT_FOUND);
    }

    let id = between(&page, "action=\"/access/people/", "/");
    let new_link = owner
        .submit(&format!("/access/people/{id}/link"), &[])
        .await;
    let link = between(&new_link.text, &format!("id=\"once\">{PUBLIC}"), "<");
    let removed = owner
        .submit(&format!("/access/people/{id}/remove"), &[])
        .await;
    assert_eq!(removed.status, StatusCode::SEE_OTHER, "{}", removed.text);

    assert_eq!(sam.get("/access").await.status, StatusCode::SEE_OTHER);
    assert_eq!(server.get(&link).await.status, StatusCode::GONE);
    let refused = server.mcp(&theirs, "tools/list", json!({})).await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
    let start = sam.post("/sign-in/start", json!({})).await;
    let credential = sam.assert(&start.body["options"]);
    let back = sam
        .post(
            "/sign-in",
            json!({"ceremony": start.body["ceremony"], "credential": credential}),
        )
        .await;
    assert_eq!(back.status, StatusCode::BAD_REQUEST);
    sam.cookie = None;

    let kept = server
        .tool(&mine, "recall", json!({"query": "website"}))
        .await;
    assert!(
        kept.contains("Sanderling") && kept.contains("Sam"),
        "{kept}"
    );
    let private: i64 = server
        .database()
        .query_row(
            "SELECT count(*) FROM line WHERE text = 'Dunlin'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(private, 0);
}

#[tokio::test]
async fn a_new_link_signs_in_with_one_button() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    server.member(&owner, "Sam").await;
    let page = owner.get("/access").await.text;
    let id = between(&page, "action=\"/access/people/", "/");
    let shown = owner
        .submit(&format!("/access/people/{id}/link"), &[])
        .await;
    let link = between(&shown.text, &format!("id=\"once\">{PUBLIC}"), "<");
    let mut fresh = server.browser();
    let seen = fresh.get(&link).await;
    assert!(seen.text.contains("Hello again, Sam"), "{}", seen.text);
    assert!(!seen.text.contains("data-passkey"), "{}", seen.text);
    let signed = fresh.submit(&format!("{link}/sign-in"), &[]).await;
    assert_eq!(signed.status, StatusCode::SEE_OTHER, "{}", signed.text);
    fresh.adopt(&signed);
    assert!(fresh.get("/access").await.text.contains("value=\"Sam\""));
    let again = server
        .browser()
        .submit(&format!("{link}/sign-in"), &[])
        .await;
    assert_eq!(again.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn downloading_the_script_uses_the_pasted_code_up() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    let pasted = owner.machine_code().await;
    let script = server.get(&format!("/connect/{pasted}")).await;
    assert_eq!(script.status, StatusCode::OK);
    assert!(script.text.starts_with("#!/bin/sh"));
    let again = server.get(&format!("/connect/{pasted}")).await;
    assert!(again.text.contains("used already"));
    let body =
        |code: &str| json!({"code": code, "place": "laptop", "agents": ["Claude Code", "Codex"]});
    let old = server.post_json("/connect", &body(&pasted)).await;
    assert_eq!(old.status, StatusCode::NOT_FOUND);
    let code = between(&script.text, "printf '%s' '", "' |");
    let first = server.post_json("/connect", &body(&code)).await;
    assert_eq!(first.status, StatusCode::OK, "{}", first.text);
    assert!(first.body["tokens"]["Codex"].is_string());
    let second = server.post_json("/connect", &body(&code)).await;
    assert_eq!(second.status, StatusCode::NOT_FOUND);
    let odd = server.get("/connect/%27%3Brm%20-rf%20~%27").await;
    assert!(!odd.text.contains("rm -rf"));
}

#[tokio::test]
async fn use_is_noted_at_most_once_a_minute() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    let token = owner.machine("studio", "Claude Code").await;
    let used = || -> Option<String> {
        server
            .database()
            .query_row("SELECT used_at FROM connection", [], |row| row.get(0))
            .unwrap()
    };
    let set = |at: &str| {
        server
            .database()
            .execute("UPDATE connection SET used_at = ?1", [at])
            .unwrap();
    };
    assert_eq!(used(), None);
    server.mcp(&token, "tools/list", json!({})).await;
    assert!(used().is_some());
    set("2000-01-01T00:00:00Z");
    server.mcp(&token, "tools/list", json!({})).await;
    let noted = used().unwrap();
    assert!(noted.as_str() > "2001");
    server.mcp(&token, "tools/list", json!({})).await;
    assert_eq!(used(), Some(noted));
}

#[tokio::test]
async fn an_address_only_this_machine_reaches_offers_nothing_to_others() {
    let server = server(LOCAL);
    let mut owner = server.browser();
    let opened = owner.get(&server.link()).await;
    owner.adopt(&opened);
    let page = owner.get("/access").await;
    assert!(page.text.contains("an address it can reach"));
    assert!(!page.text.contains("action=\"/access/invitations\""));
    for path in ["/access/invitations", "/access/machines"] {
        assert_eq!(
            owner.submit(path, &[]).await.status,
            StatusCode::BAD_REQUEST
        );
    }
    assert!(page.header(header::SET_COOKIE).contains("Max-Age=7776000"));
}

#[tokio::test]
async fn an_invitation_says_how_much_will_be_seen() {
    let server = server(PUBLIC);
    let owner = server.owner().await;
    let token = owner.machine("studio", "Claude Code").await;
    server.remember(&token, "Acme", "fee", "450,000").await;
    server.remember(&token, "Acme", "contact", "Ms Park").await;
    server.remember(&token, "me", "birthday", "14 March").await;
    let page = owner.get("/access").await.text;
    assert!(page.contains("2 lines and 0 files"), "{page}");
}
