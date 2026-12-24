mod common;

use axum::http::StatusCode;
use common::{Memory, Outcome, Part};
use serde_json::json;

#[tokio::test]
async fn an_empty_memory_shows_what_to_say_and_to_whom() -> Outcome {
    let memory = Memory::new()?;
    let page = memory.mino.get("/").await?;
    assert_eq!(page.status, StatusCode::OK);
    assert!(page.says("Tell one agent."));
    assert!(page.says("Remember that I send invoices on the last Friday of the month."));
    assert!(page.says("When do I send invoices?"));
    assert!(page.says("Connected: Claude Code"));
    assert!(page.says("href=\"/access\""));
    assert!(page.says("data-copy=\"tell\""));
    let script = memory.mino.get("/app.js").await?;
    assert!(script.text().contains("data-copy"));
    Ok(())
}

#[tokio::test]
async fn nobody_reads_without_signing_in() -> Outcome {
    let memory = Memory::new()?;
    memory.mino.told("Acme", "fee", "450,000 KRW").await?;
    let router = openmemory::router(memory.app.clone());
    for path in [
        "/",
        "/s?name=Acme",
        "/export",
        "/forgotten",
        "/import",
        "/all",
        "/file?id=1",
    ] {
        let request = axum::http::Request::get(path).body(axum::body::Body::empty())?;
        let response = tower::ServiceExt::oneshot(router.clone(), request).await?;
        assert_eq!(response.status(), StatusCode::SEE_OTHER, "{path}");
    }
    Ok(())
}

#[tokio::test]
async fn home_shows_old_and_new_and_one_save_can_be_undone() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let old = mino.told("Acme", "monthly fee", "450,000 KRW").await?;
    mino.told("Cedar", "day", "Fridays").await?;
    memory
        .database()?
        .execute("UPDATE change SET at = '2026-01-01T00:00:00Z'", [])?;
    mino.says(json!([
        {"subject": "Acme", "label": "monthly fee", "text": "600,000 KRW", "replaces": [old]},
    ]))
    .await?;
    mino.told("Birch", "colour", "green").await?;

    let home = mino.get("/").await?;
    assert!(home.says("1 changed · 1 new"), "{}", home.body());
    assert!(home.says("450,000 KRW"));
    assert!(home.says("<b>600,000 KRW</b>"));
    assert!(home.says("You told Claude Code"));
    assert!(home.says("1 unchanged"));

    let change: i64 = memory.database()?.query_row(
        "SELECT change FROM line WHERE text = '600,000 KRW'",
        [],
        |row| row.get(0),
    )?;
    let undone = mino
        .post("/undo", &[("change", &change.to_string())])
        .await?;
    assert_eq!(undone.location, format!("/?done={change}"));
    let home = mino.get(&undone.location).await?;
    assert!(home.says("Undone."));
    assert!(home.says("Put it back"));
    let acme = mino.get("/s?name=Acme").await?;
    assert!(acme.says("450,000 KRW") && !acme.says("600,000"));
    assert!(mino.get("/s?name=Birch").await?.says("green"));

    mino.post("/undo", &[("change", &change.to_string())])
        .await?;
    assert!(mino.get("/s?name=Acme").await?.says("600,000 KRW"));
    Ok(())
}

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
    assert_eq!(fixed.location, "/s?name=Acme");
    let record = mino.get("/s?name=Acme").await?;
    assert!(record.says("480,000 KRW\nplus tax"));
    assert!(record.says("You, on this page"));
    assert!(record.says("1 earlier value") && record.says("450,000 KRW"));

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
async fn search_finds_what_holds_and_keeps_old_values_behind_one_tap() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let old = mino.told("Tarnbeck", "page rate", "38 euros").await?;
    mino.says(json!([
        {"subject": "Tarnbeck", "label": "page rate", "text": "44 euros", "replaces": [old]},
    ]))
    .await?;
    let found = mino.get("/?q=rate").await?;
    assert!(found.says("1 true now") && found.says("44 euros"));
    assert!(found.says("1 no longer true") && found.says("38 euros"));
    assert!(found.says("<mark>rate</mark>"));
    assert!(mino.get("/?q=zebra").await?.says("Nothing about “zebra”"));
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
async fn erased_lines_leave_no_bytes_behind() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let old = mino.told("Zyxolot", "nickname", "Quibbleworth").await?;
    mino.says(json!([
        {"subject": "Zyxolot", "label": "nickname", "text": "Vantablume", "replaces": [old]},
    ]))
    .await?;
    mino.told("Acme", "fee", "450,000").await?;
    mino.upload(
        "/add",
        &[
            Part::Text("subject", "Zyxolot"),
            Part::File("file", "scan.bin", b"Plumbagrin-inside-a-file"),
        ],
    )
    .await?;
    let id: i64 = memory.database()?.query_row(
        "SELECT id FROM line WHERE text = 'Vantablume'",
        [],
        |row| row.get(0),
    )?;
    assert_ne!(
        memory.bytes_hold("Quibbleworth")?,
        Vec::<std::path::PathBuf>::new()
    );

    let ask = mino.get(&format!("/erase?id={id}")).await?;
    assert!(ask.says("Erase for good?") && ask.says("2 lines"));
    let done = mino.post("/erase", &[("id", &id.to_string())]).await?;
    assert!(done.says("gone from memory, search and history today and from the backups on"));
    for word in ["Quibbleworth", "Vantablume", "quibbleworth", "vantablum"] {
        assert_eq!(
            memory.bytes_hold(word)?,
            Vec::<std::path::PathBuf>::new(),
            "{word}"
        );
    }
    assert!(mino.get("/?q=Vantablume").await?.says("Nothing about"));

    let ask = mino.get("/erase?subject=Zyxolot").await?;
    assert!(ask.says("Everything you said about Zyxolot"));
    mino.post("/erase", &[("subject", "Zyxolot")]).await?;
    for word in ["Zyxolot", "zyxolot", "Plumbagrin", "scan.bin"] {
        assert_eq!(
            memory.bytes_hold(word)?,
            Vec::<std::path::PathBuf>::new(),
            "{word}"
        );
    }
    assert!(mino.get("/s?name=Acme").await?.says("450,000"));
    Ok(())
}

#[tokio::test]
async fn another_persons_private_lines_stay_theirs() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let dana = memory.another("dana")?;
    let shared = mino.told("Acme", "fee", "450,000").await?;
    let private = dana.told("me", "tone", "Terse-please").await?;
    dana.told("Acme", "contact", "Robin").await?;
    let change = |id: i64| -> Result<String, Box<dyn std::error::Error>> {
        Ok(memory
            .database()?
            .query_row("SELECT change FROM line WHERE id = ?1", [id], |row| {
                row.get::<_, i64>(0)
            })?
            .to_string())
    };

    for path in [
        "/".to_owned(),
        "/s?name=me".to_owned(),
        "/?q=Terse".to_owned(),
        "/all".to_owned(),
        "/changes".to_owned(),
        format!("/s?name=me&change={private}"),
    ] {
        let page = mino.get(&path).await?;
        assert!(!page.says("Terse-please"), "{path}");
    }
    for (_, content) in common::unzipped(&mino.get("/export").await?.bytes)? {
        assert!(!String::from_utf8_lossy(&content).contains("Terse-please"));
    }
    let undo = mino.post("/undo", &[("change", &change(private)?)]).await?;
    assert_eq!(undo.status, StatusCode::NOT_FOUND);
    assert_eq!(
        mino.get(&format!("/erase?id={private}")).await?.location,
        "/"
    );
    let fix = mino
        .post(
            "/fix",
            &[("id", &private.to_string()), ("text", "loud"), ("why", "")],
        )
        .await?;
    assert_eq!(fix.location, "/");
    assert!(dana.get("/s?name=me").await?.says("Terse-please"));

    let acme = mino.get("/s?name=Acme").await?;
    assert!(acme.says("Dana told Claude Code") && acme.says("You told Claude Code"));
    assert!(!acme.says(&format!("/erase?id={}", shared + 2)));
    let confirm = dana.get("/erase?subject=Acme").await?;
    assert!(
        confirm.says("1 line said by others stays."),
        "{}",
        confirm.body()
    );
    Ok(())
}

#[tokio::test]
async fn text_with_html_in_it_is_shown_as_text() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let evil = "<script>alert(1)</script> \"><img src=x>";
    mino.told(evil, evil, evil).await?;
    let subject: String = url::form_urlencoded::byte_serialize(evil.as_bytes()).collect();
    for path in [
        "/".to_owned(),
        format!("/s?name={subject}"),
        "/?q=script".to_owned(),
        format!("/?q={subject}"),
        "/all".to_owned(),
        format!("/erase?subject={subject}"),
    ] {
        let page = mino.get(&path).await?;
        assert!(!page.says("<script>alert"), "{path}");
        assert!(!page.says("<img"), "{path}");
    }
    Ok(())
}

#[tokio::test]
async fn wrong_input_changes_nothing() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let id = mino.told("Acme", "fee", "450,000").await?.to_string();
    let elsewhere = mino
        .post_from("https://evil.example", "/end", &[("id", &id)])
        .await?;
    assert_eq!(elsewhere.status, StatusCode::BAD_REQUEST);
    let gone = mino.post("/undo", &[("change", "999")]).await?;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
    assert_eq!(mino.post("/end", &[("id", "999")]).await?.location, "/");
    assert_eq!(mino.post("/end", &[]).await?.location, "/");
    assert_eq!(mino.get("/erase?id=999").await?.location, "/");
    assert_eq!(
        mino.get("/file?id=999").await?.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        mino.get(&format!("/file?id={id}")).await?.status,
        StatusCode::NOT_FOUND
    );
    assert!(
        mino.get("/s?name=Acme&page=999&change=999")
            .await?
            .says("450,000")
    );
    let not_a_zip = mino
        .upload("/import", &[Part::File("zip", "a.zip", b"plain")])
        .await?;
    assert_eq!(not_a_zip.status, StatusCode::BAD_REQUEST);
    assert!(mino.get("/s?name=Acme").await?.says("1 true now"));
    Ok(())
}

#[tokio::test]
async fn a_large_memory_gives_short_pages() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let notes: Vec<(String, String)> = (0..5000)
        .map(|n| {
            (
                format!("folder{}/note {n}.md", n % 20),
                format!("Note number {n}. {}", "words ".repeat(50)),
            )
        })
        .collect();
    let notes: Vec<(&str, &str)> = notes
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let started = std::time::Instant::now();
    let brought = mino
        .upload(
            "/import",
            &[Part::File("zip", "notes.zip", &common::zip_of(&notes)?)],
        )
        .await?;
    assert!(brought.says("5000 files brought in"), "{}", brought.body());
    println!("5000 notes in {:?}", started.elapsed());
    for batch in 0..20 {
        let lines: Vec<_> = (0..50)
            .map(|n| json!({"subject": "Big", "label": format!("item {batch} {n}"), "text": "a value of an ordinary length"}))
            .collect();
        mino.says(json!(lines)).await?;
    }
    for subject in 0..30 {
        mino.told(&format!("Client {subject}"), "fee", "1").await?;
    }
    for path in [
        "/",
        "/all",
        "/all?files=true",
        "/changes",
        "/s?name=Big",
        "/?q=words",
        "/?q=ordinary",
    ] {
        let started = std::time::Instant::now();
        let page = mino.get(path).await?;
        println!(
            "{path}: {} bytes in {:?}",
            page.bytes.len(),
            started.elapsed()
        );
        assert_eq!(page.status, StatusCode::OK);
        assert!(page.bytes.len() < 400_000, "{path}: {}", page.bytes.len());
    }
    mino.told(
        "Long",
        "story",
        &"A very long sentence without end ".repeat(20_000),
    )
    .await?;
    for path in ["/", "/changes"] {
        assert!(mino.get(path).await?.bytes.len() < 400_000, "{path}");
    }
    Ok(())
}
