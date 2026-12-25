use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

use crate::oauth::{connected, register, renew, text, works};
use crate::support::{PUBLIC, server};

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
