mod common;

use axum::http::StatusCode;
use common::{Memory, Outcome, Part, zip_of};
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
    let database = memory.database()?;
    database.execute("UPDATE change SET at = '2026-01-01T00:00:00Z'", [])?;
    database.execute(
        "UPDATE person SET seen_at = '2026-01-02T00:00:00Z', seen_before = '2026-01-02T00:00:00Z'",
        [],
    )?;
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

    assert!(home.body().contains("name=\"back\""));
    mino.post("/undo", &[("change", &change.to_string()), ("back", "1")])
        .await?;
    assert!(mino.get("/s?name=Acme").await?.says("600,000 KRW"));
    Ok(())
}

#[tokio::test]
async fn a_first_visit_lists_what_is_known_in_full_with_its_source() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let long = "Harp part stopped here. The pedal marks collide with the cross-staff beams. \
                Next: move them below the lower staff.";
    mino.told("Nine Lanterns", "harp pedal marks", long).await?;

    let home = mino.get("/").await?;
    assert!(home.says("What your agents know"), "{}", home.body());
    assert!(home.says(long));
    assert!(home.says("1 fact about 1 thing"));
    assert!(home.says("Claude Code, "));
    assert!(home.says("aria-label=\"Change harp pedal marks\""));
    let changes = mino.get("/changes").await?;
    assert!(changes.says("aria-label=\"Undo: Nine Lanterns harp pedal marks\""));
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
async fn sign_in_leads_nowhere_but_here() -> Outcome {
    let memory = Memory::new()?;
    for next in [
        "/%09/evil.example/x",
        "/%0b/evil.example",
        "/%5cevil.example",
    ] {
        let page = memory.mino.get(&format!("/sign-in?next={next}")).await?;
        assert_eq!(page.location, "/", "{next}");
    }
    Ok(())
}

#[tokio::test]
async fn the_import_page_says_who_will_see_the_notes() -> Outcome {
    let memory = Memory::new()?;
    let alone = memory.mino.get("/import").await?;
    assert!(!alone.says("will see them"));
    assert!(alone.says("Only Markdown and text files"));
    memory.another("dana")?;
    let shared = memory.mino.get("/import").await?;
    assert!(shared.says("Dana will see them too"), "{}", shared.body());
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

// Everything said before now is old news, and this is the visit it is measured from.
fn visited(memory: &Memory) -> rusqlite::Result<()> {
    let database = memory.database()?;
    database.execute("UPDATE change SET at = '2026-01-01T00:00:00Z'", [])?;
    database.execute(
        "UPDATE person SET seen_at = '2026-01-02T00:00:00Z', seen_before = '2026-01-02T00:00:00Z'",
        [],
    )?;
    Ok(())
}

#[tokio::test]
async fn an_old_value_is_shown_whole() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let before = "The meeting is on Tuesdays in the morning";
    let old = mino.told("Acme", "meeting", before).await?;
    visited(&memory)?;
    mino.says(json!([{"subject": "Acme", "label": "meeting",
        "text": format!("{before}, from next month"), "replaces": [old]}]))
        .await?;
    let home = mino.get("/").await?;
    assert!(
        home.says(&format!("<span class=\"sr\">Before: </span>{before}</p>")),
        "{}",
        home.body()
    );
    Ok(())
}

#[tokio::test]
async fn what_is_about_you_is_called_so() -> Outcome {
    let memory = Memory::new()?;
    memory.mino.told("me", "birthday", "14 March").await?;
    let home = memory.mino.get("/").await?;
    assert!(home.says(">About you</a>"), "{}", home.body());
    assert!(!home.says("How you want things done"));
    Ok(())
}

#[tokio::test]
async fn files_stand_once_on_the_home_page() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    mino.told("Acme", "fee", "1").await?;
    let zip = zip_of(&[("a.md", "one"), ("b.md", "two")])?;
    mino.upload("/import", &[Part::File("zip", "n.zip", &zip)])
        .await?;
    let first = mino.get("/").await?;
    assert_eq!(
        first.body().matches(">From files<").count(),
        1,
        "{}",
        first.body()
    );
    visited(&memory)?;
    let more = zip_of(&[("c.md", "three")])?;
    mino.upload("/import", &[Part::File("zip", "n.zip", &more)])
        .await?;
    let later = mino.get("/").await?;
    assert_eq!(
        later.body().matches(">From files<").count(),
        1,
        "{}",
        later.body()
    );
    assert!(later.says("1 file brought in"));
    assert!(later.says("3 files in all"));
    Ok(())
}

#[tokio::test]
async fn a_hit_on_an_old_value_shows_it_under_what_holds() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let old = mino.told("Hanbit", "contact", "Seoyeon Park").await?;
    mino.says(
        json!([{"subject": "Hanbit", "label": "contact", "text": "Jiho Kim", "replaces": [old]}]),
    )
    .await?;
    let found = mino.get("/?q=seoyeon").await?;
    assert!(
        found.says("Was: <mark>Seoyeon</mark> Park"),
        "{}",
        found.body()
    );
    assert!(!mino.get("/?q=jiho").await?.says("Was: "));
    Ok(())
}
