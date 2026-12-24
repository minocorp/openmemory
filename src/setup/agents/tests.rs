use std::io::Write as _;
use std::process::{Command, Stdio};

use super::*;
use crate::access::connections::{self, NewConnection};
use crate::access::people;
use crate::app::App;
use crate::config::Config;

fn said(command: &str) -> String {
    let mut shell = Command::new("sh")
        .args(["-c", command])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    shell
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"hook_event_name":"UserPromptSubmit","session_id":"s","prompt":"hello"}"#)
        .unwrap();
    String::from_utf8(shell.wait_with_output().unwrap().stdout).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_hook_line_gets_the_memory_and_says_so_when_it_cannot() {
    let folder = tempfile::tempdir().unwrap();
    let app = App::open(Config::in_folder(folder.path()).unwrap()).unwrap();
    let token = app
        .db()
        .write(|tx| {
            let person = people::first_owner(tx, "Kim")?;
            let new = NewConnection {
                person,
                agent: "Codex",
                place: "here",
            };
            connections::renew(tx, &new)
        })
        .unwrap();
    let token_file = folder.path().join("a token");
    let header = format!("Authorization: Bearer {}\n", token.expose());
    std::fs::write(&token_file, header).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, crate::router(app)).await });

    let endpoint = Endpoint {
        address: &address,
        token: token.expose(),
        token_file: &token_file,
    };
    for header in [
        format!("'Authorization: {}'", endpoint.bearer()),
        format!("@{}", quoted(&token_file)),
    ] {
        let command = endpoint.hook(&header);
        let answer = tokio::task::spawn_blocking(move || said(&command))
            .await
            .unwrap();
        assert!(answer.starts_with("Memory: if this message"), "{answer}");
    }
    server.abort();
    let away = Endpoint {
        address: "http://127.0.0.1:1",
        ..endpoint
    };
    assert_eq!(said(&away.hook("'x: y'")).trim(), AWAY);
}
