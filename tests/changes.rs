mod common;

use axum::http::StatusCode;
use common::{Memory, Outcome, Part};
use serde_json::json;

#[tokio::test]
async fn a_line_is_corrected_ended_and_its_subject_renamed() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let fee = mino.told("Acme", "monthly fee", "450,000 KRW").await?;
    mino.told("Acme", "contact", "Dana").await?;

    let editor = mino.get(&format!("/s?name=Acme&change={fee}")).await?;
    assert!(editor.says("Save correction") && editor.says("No longer true"));
    assert!(editor.says("The last backup holding it is gone on"));

    let fixed = mino
        .post(
            "/fix",
            &[
                ("id", &fee.to_string()),
                ("text", "480,000 KRW\r\nplus tax"),
                ("why", ""),
            ],
        )
        .await?;
    assert!(fixed.location.starts_with("/s?name=Acme&saved="));
    let record = mino.get("/s?name=Acme").await?;
    assert!(record.says("480,000 KRW\nplus tax"));
    assert!(record.says("You, on this page"));
    assert!(record.says("1 earlier value, saved wrong") && record.says("450,000 KRW"));

    mino.post("/end", &[("subject", "Acme")]).await?;
    let record = mino.get("/s?name=Acme").await?;
    assert!(record.says("Nothing holds here now."));
    assert!(record.says("no longer true") && record.says("Dana"));

    let renamed = mino
        .post("/rename", &[("subject", "Acme"), ("to", "Acme Studio")])
        .await?;
    assert_eq!(renamed.location, "/s?name=Acme+Studio");
    assert!(mino.get(&renamed.location).await?.says("Dana"));
    assert!(mino.get("/?q=Studio+contact").await?.says("Acme"));

    let kept = mino
        .post("/rename", &[("subject", "Acme Studio"), ("to", "me")])
        .await?;
    assert_eq!(kept.location, "/s?name=Acme+Studio");
    Ok(())
}

#[tokio::test]
async fn what_was_saved_wrong_is_never_told_as_history() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let wrong = mino.told("Acme", "monthly fee", "520,000 KRW").await?;
    let fix = [
        ("id", &*wrong.to_string()),
        ("text", "450,000 KRW"),
        ("why", ""),
    ];
    mino.post("/fix", &fix).await?;
    let told = mino.call("recall", json!({"query": "Acme"})).await?;
    assert!(told.contains("saved wrong, corrected"), "{told}");
    assert!(!told.contains("old, until"), "{told}");
    assert!(mino.get("/s?name=Acme").await?.says("Saved wrong"));
    assert!(mino.get("/?q=520,000").await?.says("Saved wrong: "));

    let right = mino.told("Birch", "monthly fee", "300,000 KRW").await?;
    let change = [
        ("id", &*right.to_string()),
        ("text", "350,000 KRW"),
        ("why", ""),
        ("changed", "1"),
    ];
    mino.post("/fix", &change).await?;
    let told = mino.call("recall", json!({"query": "Birch"})).await?;
    assert!(told.contains("old, until"), "{told}");
    assert!(mino.get("/s?name=Birch").await?.says("Until "));
    Ok(())
}

#[tokio::test]
async fn what_an_agent_forgot_can_be_restored() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let line = mino.told("Acme", "secretary", "Robin").await?;
    mino.told("Acme", "fee", "450,000").await?;
    mino.forgets(line).await?;

    let home = mino.get("/").await?;
    assert!(home.says("1 forgotten"));
    let forgotten = mino.get("/forgotten").await?;
    assert!(forgotten.says("secretary") && forgotten.says("Robin") && forgotten.says("Restore"));
    assert!(!mino.get("/s?name=Acme").await?.says("Robin"));

    let change: i64 = memory.database()?.query_row(
        "SELECT forgotten_by FROM line WHERE id = ?1",
        [line],
        |row| row.get(0),
    )?;
    mino.post("/undo", &[("change", &change.to_string())])
        .await?;
    assert!(mino.get("/s?name=Acme").await?.says("Robin"));
    assert!(mino.get("/forgotten").await?.says("Nothing is forgotten."));
    Ok(())
}

#[tokio::test]
async fn a_line_and_a_file_are_added_and_the_file_opens() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let content: Vec<u8> = (0..700_000_u32).map(|n| (n % 251) as u8).collect();
    let added = mino
        .upload(
            "/add",
            &[
                Part::Text("subject", "Acme"),
                Part::Text("label", "contract"),
                Part::Text("text", ""),
                Part::File("file", "계약 1.pdf", &content),
            ],
        )
        .await?;
    assert_eq!(added.status, StatusCode::SEE_OTHER, "{}", added.text());
    let record = mino.get("/s?name=Acme").await?;
    assert!(record.says("계약 1.pdf, kept as a file"));
    let id: i64 = memory
        .database()?
        .query_row("SELECT id FROM line", [], |row| row.get(0))?;

    let file = mino.get(&format!("/file?id={id}")).await?;
    assert_eq!(file.bytes, content);
    assert!(
        file.disposition
            .starts_with("attachment; filename*=UTF-8''%EA")
    );

    mino.post(
        "/fix",
        &[("id", &id.to_string()), ("text", "signed"), ("why", "")],
    )
    .await?;
    let fixed: i64 = memory
        .database()?
        .query_row("SELECT max(id) FROM line", [], |row| row.get(0))?;
    assert_eq!(mino.get(&format!("/file?id={fixed}")).await?.bytes, content);

    let refused = mino
        .upload(
            "/add",
            &[
                Part::Text("subject", "Acme"),
                Part::File("file", "keys.env", b"KEY=sk-abcdefghijklmnopqrstuv"),
            ],
        )
        .await?;
    assert!(refused.says("Not added: this looks like an API key or token."));
    let empty = mino
        .upload("/add", &[Part::Text("subject", "Acme")])
        .await?;
    assert!(empty.says("Nothing added"));
    let secret = mino
        .post(
            "/fix",
            &[
                ("id", &fixed.to_string()),
                ("text", "password is hunter2!"),
                ("why", ""),
            ],
        )
        .await?;
    assert!(secret.says("Not saved: this looks like a password."));
    Ok(())
}

#[tokio::test]
async fn undo_names_what_it_takes_out() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    mino.says(json!([
        {"subject": "Acme", "label": "fee", "text": "450,000 KRW"},
        {"subject": "Acme", "label": "contact", "text": "Ms Park"},
    ]))
    .await?;
    mino.says(json!([
        {"subject": "Cedar", "label": "one", "text": "1"},
        {"subject": "Cedar", "label": "two", "text": "2"},
        {"subject": "Cedar", "label": "three", "text": "3"},
        {"subject": "Cedar", "label": "four", "text": "4"},
        {"subject": "Cedar", "label": "five", "text": "5"},
    ]))
    .await?;
    let home = mino.get("/changes").await?;
    assert!(home.says("Undo, also Contact<"), "{}", home.body());
    assert!(home.says("Undo, also Fee<"));
    assert!(home.says("and 3 more<"));

    let change: i64 = memory.database()?.query_row(
        "SELECT change FROM line WHERE subject = 'Cedar' LIMIT 1",
        [],
        |row| row.get(0),
    )?;
    let undone = mino
        .post("/undo", &[("change", &change.to_string())])
        .await?;
    let home = mino.get(&undone.location).await?;
    for named in [
        "Cedar · One: 1",
        "Cedar · Two: 2",
        "Cedar · Three: 3",
        "and 2 more",
    ] {
        assert!(home.says(named), "{named}: {}", home.body());
    }
    assert!(!home.says("Cedar · Four"));
    Ok(())
}

#[tokio::test]
async fn what_somebody_typed_is_never_lost() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let fee = mino.told("Acme", "fee", "450,000 KRW").await?;
    let id = fee.to_string();
    let fix = [("id", &*id), ("text", "480,000 KRW"), ("why", "a new year")];
    mino.post("/fix", &fix).await?;
    let again = mino.post("/fix", &fix).await?;
    assert_eq!(again.location, "/s?name=Acme", "a form sent twice is done");

    let late = [("id", &*id), ("text", "1 KRW"), ("why", "")];
    let late = mino.post("/fix", &late).await?;
    assert!(late.says("while you were writing") && late.says("\n1 KRW</textarea>"));
    let secret = [
        ("id", &*(fee + 1).to_string()),
        ("text", "password: x9!abcd, 5 seats"),
        ("why", ""),
    ];
    assert!(mino.post("/fix", &secret).await?.says("5 seats</textarea>"));
    memory.database()?.execute("DELETE FROM browser", [])?;
    let out = mino.post("/fix", &fix).await?;
    assert!(out.says("signed out") && out.says("480,000 KRW") && out.says("a new year"));
    Ok(())
}

#[tokio::test]
async fn a_line_added_twice_by_one_form_is_there_once() -> Outcome {
    let memory = Memory::new()?;
    let form = [
        Part::Text("subject", "Acme"),
        Part::Text("label", "fee"),
        Part::Text("text", "38 EUR"),
    ];
    memory.mino.upload("/add", &form).await?;
    memory.mino.upload("/add", &form).await?;
    let lines: i64 = memory
        .database()?
        .query_row("SELECT count(*) FROM line", [], |row| row.get(0))?;
    assert_eq!(lines, 1);
    Ok(())
}
