mod common;

use axum::http::StatusCode;
use common::{Memory, Outcome, Part};
use serde_json::json;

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
    assert_eq!(fix.status, StatusCode::NOT_FOUND);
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
