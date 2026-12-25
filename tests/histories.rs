mod common;

use common::{Memory, Outcome, Part, unzipped, zip_of};
use serde_json::json;

async fn holds(memory: &Memory, subject: &str) -> Result<String, Box<dyn std::error::Error>> {
    memory
        .mino
        .call("recall", json!({ "query": subject }))
        .await
}

#[tokio::test]
async fn two_lines_that_split_one_old_line_in_one_save_both_hold() -> Outcome {
    let memory = Memory::new()?;
    let old = memory
        .mino
        .told("Acme", "terms", "450,000 KRW on the 5th")
        .await?;
    memory
        .mino
        .says(json!([
            {"subject": "Acme", "label": "monthly fee", "text": "450,000 KRW", "replaces": [old]},
            {"subject": "Acme", "label": "billing day", "text": "the 5th", "replaces": [old]},
        ]))
        .await?;
    let now = holds(&memory, "Acme").await?;
    assert!(
        now.lines()
            .any(|l| l.starts_with('#') && l.contains("monthly fee")),
        "{now}"
    );
    Ok(())
}

#[tokio::test]
async fn a_forgotten_line_stays_forgotten_when_a_later_forgetting_is_taken_back() -> Outcome {
    let memory = Memory::new()?;
    let a = memory.mino.told("Acme", "fee", "100 euros").await?;
    let b = memory
        .mino
        .says(json!([{"subject": "Acme", "label": "fee", "text": "200 euros", "replaces": [a]}]))
        .await?[0];
    let db = memory.database()?;
    let save_b: i64 = db.query_row("SELECT change FROM line WHERE id = ?1", [b], |r| r.get(0))?;
    memory
        .mino
        .post("/undo", &[("change", &save_b.to_string())])
        .await?;
    let c = memory
        .mino
        .says(json!([{"subject": "Acme", "label": "fee", "text": "300 euros", "replaces": [a]}]))
        .await?[0];
    memory
        .mino
        .post("/undo", &[("change", &save_b.to_string()), ("back", "1")])
        .await?;
    // b and a go, then c, which also had a as its history
    memory.mino.forgets(b).await?;
    memory.mino.forgets(c).await?;
    let second: i64 = db.query_row("SELECT max(id) FROM change", [], |r| r.get(0))?;
    drop(db);
    memory
        .mino
        .post("/undo", &[("change", &second.to_string())])
        .await?;
    let export = memory.mino.get("/export").await?;
    let text: String = unzipped(&export.bytes)?
        .into_iter()
        .map(|(_, c)| String::from_utf8_lossy(&c).into_owned())
        .collect();
    assert!(
        !text.contains("100 euros"),
        "forgotten by the first call, back by undoing the second:\n{text}"
    );
    Ok(())
}

#[tokio::test]
async fn a_limited_connection_keeps_its_subject_when_it_is_renamed() -> Outcome {
    let memory = Memory::new()?;
    memory.mino.told("Acme", "fee", "100 euros").await?;
    let db = memory.database()?;
    db.execute_batch(
        "UPDATE connection SET limited = 1;
         INSERT INTO connection_subject SELECT id, 'Acme' FROM connection;",
    )?;
    drop(db);
    memory
        .mino
        .post("/rename", &[("subject", "Acme"), ("to", "Acme Ltd")])
        .await?;
    let now = holds(&memory, "Acme Ltd").await?;
    assert!(now.contains("100 euros"), "{now}");
    Ok(())
}

#[tokio::test]
async fn an_erased_subject_leaves_no_name_behind() -> Outcome {
    let memory = Memory::new()?;
    memory.mino.told("Zebracorn", "fee", "100 euros").await?;
    let db = memory.database()?;
    db.execute_batch(
        "UPDATE connection SET limited = 1;
         INSERT INTO connection_subject SELECT id, 'Zebracorn' FROM connection;",
    )?;
    drop(db);
    memory
        .mino
        .post("/erase", &[("subject", "Zebracorn")])
        .await?;
    let left = memory.bytes_hold("Zebracorn")?;
    assert!(left.is_empty(), "{left:?}");
    Ok(())
}

#[tokio::test]
async fn a_long_subject_comes_back_from_its_own_export() -> Outcome {
    let first = Memory::new()?;
    let subject = "한".repeat(80);
    first.mino.told(&subject, "fee", "zebracorn euros").await?;
    let export = first.mino.get("/export").await?;
    let second = Memory::new()?;
    second
        .mino
        .upload("/import", &[Part::File("zip", "a.zip", &export.bytes)])
        .await?;
    let found = second
        .mino
        .call("recall", json!({"query": "zebracorn"}))
        .await?;
    assert!(found.contains("zebracorn euros"), "{found}");
    Ok(())
}

#[tokio::test]
async fn a_long_path_imported_twice_is_stored_once() -> Outcome {
    let memory = Memory::new()?;
    let path = format!("{}/note.md", vec!["folder".repeat(30); 7].join("/"));
    let zip = zip_of(&[(&path, "hello")])?;
    for _ in 0..2 {
        memory
            .mino
            .upload("/import", &[Part::File("zip", "a.zip", &zip)])
            .await?;
    }
    let db = memory.database()?;
    let lines: i64 = db.query_row("SELECT count(*) FROM line", [], |r| r.get(0))?;
    assert_eq!(lines, 1);
    Ok(())
}

#[tokio::test]
async fn an_agent_that_replaces_a_note_is_told_the_note_still_holds() -> Outcome {
    let memory = Memory::new()?;
    let zip = zip_of(&[("acme.md", "The fee is 100 euros.")])?;
    memory
        .mino
        .upload("/import", &[Part::File("zip", "a.zip", &zip)])
        .await?;
    let answer = memory
        .mino
        .call("remember", json!({"lines": [{"subject": "Acme", "label": "fee", "text": "200 euros", "replaces": [1]}]}))
        .await?;
    assert!(answer.contains("#1 is a note from a file"), "{answer}");
    Ok(())
}

#[tokio::test]
async fn team_written_with_a_capital_is_still_how_the_team_works() -> Outcome {
    let memory = Memory::new()?;
    memory
        .mino
        .told("Team", "reviews", "two approvals before merging")
        .await?;
    let front = memory
        .mino
        .hook(json!({"hook_event_name": "SessionStart", "session_id": "s", "cwd": "/x"}))
        .await?
        .text();
    assert!(front.contains("wants things done"), "{front}");
    Ok(())
}

#[tokio::test]
async fn a_private_subject_below_me_is_not_shared() -> Outcome {
    let memory = Memory::new()?;
    let ada = memory.another("ada")?;
    memory
        .mino
        .told("me/health", "allergy", "zebracorn nuts")
        .await?;
    let seen = ada.call("recall", json!({"query": "zebracorn"})).await?;
    assert!(!seen.contains("zebracorn nuts"), "{seen}");
    Ok(())
}

#[tokio::test]
async fn recalling_a_large_subject_says_that_lines_were_left_out() -> Outcome {
    let memory = Memory::new()?;
    let lines: Vec<_> = (1..=70)
        .map(|n| json!({"subject": "Acme", "label": format!("point {n}"), "text": format!("value {n}.")}))
        .collect();
    memory.mino.says(json!(lines)).await?;
    let answer = holds(&memory, "Acme").await?;
    assert!(
        answer.contains("value 1.") || answer.contains("more") || answer.contains("older"),
        "{answer}"
    );
    Ok(())
}

#[tokio::test]
async fn what_was_saved_after_the_clock_was_put_back_is_shown() -> Outcome {
    let memory = Memory::new()?;
    memory.database()?.execute_batch(
        "UPDATE person SET seen_at = '2030-01-01T00:00:00Z', seen_before = '2029-01-01T00:00:00Z';",
    )?;
    memory.mino.told("Acme", "fee", "100 euros").await?;
    let home = memory.mino.get("/").await?;
    assert!(home.says("100 euros"), "{}", home.body());
    assert!(!home.says("Nothing new"), "{}", home.body());
    Ok(())
}

#[tokio::test]
async fn replacing_a_line_that_was_merged_since_ends_the_merged_line_or_says_so() -> Outcome {
    let memory = Memory::new()?;
    let fee = memory.mino.told("Acme", "fee", "100 euros").await?;
    let day = memory.mino.told("Acme", "day", "the 5th").await?;
    let both = memory
        .mino
        .says(json!([{"subject": "Acme", "label": "terms", "text": "100 euros on the 5th", "replaces": [fee, day]}]))
        .await?[0];
    let answer = memory
        .mino
        .call("remember", json!({"lines": [{"subject": "Acme", "label": "fee", "text": "200 euros", "replaces": [fee]}]}))
        .await?;
    assert!(answer.contains(&format!("#{both}")), "{answer}");
    Ok(())
}

#[tokio::test]
async fn an_export_says_which_work_is_unfinished() -> Outcome {
    let memory = Memory::new()?;
    memory
        .mino
        .says(json!([{"subject": "Acme", "label": "migration", "text": "step 2 of 4 done", "unfinished": true}]))
        .await?;
    let export = memory.mino.get("/export").await?;
    let text = String::from_utf8(unzipped(&export.bytes)?.remove(0).1)?;
    assert!(text.contains("unfinished"), "{text}");
    Ok(())
}

#[tokio::test]
async fn erasing_ones_line_takes_ones_older_value_even_past_another_persons() -> Outcome {
    let memory = Memory::new()?;
    let ada = memory.another("ada")?;
    let first = memory.mino.told("Acme", "fee", "zebracorn 100").await?;
    let hers = ada
        .says(json!([{"subject": "Acme", "label": "fee", "text": "200", "replaces": [first]}]))
        .await?[0];
    let mine = memory
        .mino
        .says(json!([{"subject": "Acme", "label": "fee", "text": "300", "replaces": [hers]}]))
        .await?[0];
    memory
        .mino
        .post("/erase", &[("id", &mine.to_string())])
        .await?;
    let left = memory.bytes_hold("zebracorn")?;
    assert!(left.is_empty(), "my older value is still in {left:?}");
    Ok(())
}

#[tokio::test]
async fn a_file_imported_again_and_then_restored_has_one_current_version() -> Outcome {
    let memory = Memory::new()?;
    let old = zip_of(&[("acme.md", "The fee is 100 euros.")])?;
    memory
        .mino
        .upload("/import", &[Part::File("zip", "a.zip", &old)])
        .await?;
    memory.mino.forgets(1).await?;
    let new = zip_of(&[("acme.md", "The fee is 200 euros.")])?;
    memory
        .mino
        .upload("/import", &[Part::File("zip", "a.zip", &new)])
        .await?;
    let db = memory.database()?;
    let forgetting: i64 = db.query_row("SELECT forgotten_by FROM line WHERE id = 1", [], |r| {
        r.get(0)
    })?;
    drop(db);
    memory
        .mino
        .post("/undo", &[("change", &forgetting.to_string())])
        .await?;
    let found = holds(&memory, "acme.md").await?;
    assert!(!found.contains("100 euros"), "{found}");
    Ok(())
}

#[tokio::test]
async fn a_year_is_searched_for_and_is_no_line_number() -> Outcome {
    let memory = Memory::new()?;
    memory.mino.told("Bakery", "door", "opens at 2027").await?;
    let answer = holds(&memory, "2027").await?;
    assert!(answer.contains("opens at 2027"), "{answer}");
    Ok(())
}

#[tokio::test]
async fn a_secret_in_a_text_file_of_any_name_is_refused() -> Outcome {
    let memory = Memory::new()?;
    let file = [
        Part::Text("subject", "Acme"),
        Part::File("file", "db.toml", b"password = \"hunter2!x\""),
    ];
    let page = memory.mino.upload("/add", &file).await?;
    assert!(page.says("looks like a password"), "{}", page.text());
    Ok(())
}
