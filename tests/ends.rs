mod common;

use common::{Memory, Outcome};
use openmemory::{Config, restore};
use serde_json::{Value, json};

fn change_of(memory: &Memory, id: i64) -> Result<String, rusqlite::Error> {
    memory.database()?.query_row(
        "SELECT CAST(change AS TEXT) FROM line WHERE id = ?1",
        [id],
        |row| row.get(0),
    )
}

fn told(subject: &str, label: &str, text: &str, replaces: i64) -> Value {
    json!([{"subject": subject, "label": label, "text": text, "replaces": [replaces]}])
}

#[tokio::test]
async fn erasing_my_undone_change_keeps_a_colleagues_value() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let ada = memory.another("ada")?;
    let old = ada.told("Acme", "monthly fee", "450,000 KRW").await?;
    let new = mino
        .says(json!([{"subject": "Acme", "label": "monthly fee", "text": "500,000 KRW", "replaces": [old]}]))
        .await?[0];
    mino.post("/undo", &[("change", &change_of(&memory, new)?)])
        .await?;
    assert!(mino.get("/s?name=Acme").await?.says("1 true now"));
    mino.post("/erase", &[("subject", "Acme")]).await?;
    let page = mino.get("/s?name=Acme").await?.body();
    assert!(
        page.contains("1 true now"),
        "ada's fee no longer holds after mino erased his own lines"
    );
    Ok(())
}

#[tokio::test]
async fn undoing_an_older_save_does_not_bring_an_outdated_value_back() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let a = mino.told("Acme", "monthly fee", "38 EUR").await?;
    let both = mino
        .says(json!([
            {"subject": "Acme", "label": "monthly fee", "text": "40 EUR", "replaces": [a]},
            {"subject": "Bolt", "label": "contact", "text": "Kim"}]))
        .await?;
    mino.says(told("Acme", "monthly fee", "44 EUR", both[0]))
        .await?;
    mino.post("/undo", &[("change", &change_of(&memory, both[0])?)])
        .await?;
    let page = mino.get("/s?name=Acme").await?.body();
    let two = page.contains("2 true now");
    assert!(!two, "38 EUR holds again beside 44 EUR");
    Ok(())
}

#[tokio::test]
async fn a_private_line_that_names_a_shared_one_stays_private() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let ada = memory.another("ada")?;
    let shared = ada.told("Acme", "monthly fee", "450,000 KRW").await?;
    mino.says(json!([{"subject": "me", "label": "my margin", "text": "I keep 200,000 of the Acme fee", "replaces": [shared]}]))
        .await?;
    let seen = ada.get("/s?name=Acme").await?;
    assert!(
        !seen.says("I keep 200,000"),
        "ada reads what was said for me"
    );
    Ok(())
}

#[tokio::test]
async fn a_new_reason_or_a_finished_state_is_saved() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let a = mino
        .says(json!([{"subject": "site", "label": "migration", "text": "moving the database", "unfinished": true}]))
        .await?[0];
    mino.says(json!([{"subject": "site", "label": "migration", "text": "moving the database", "why": "old host closes", "replaces": [a]}]))
        .await?;
    let (why, unfinished): (Option<String>, bool) = memory.database()?.query_row(
        "SELECT why, unfinished FROM line ORDER BY id DESC LIMIT 1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    assert!(
        why.is_some() && !unfinished,
        "answered 'Saved already' and kept the old reason and state"
    );
    Ok(())
}

#[tokio::test]
async fn a_correction_of_a_line_that_changed_meanwhile_is_not_dropped_silently() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let a = mino.told("Acme", "monthly fee", "450,000 KRW").await?;
    mino.says(told("Acme", "monthly fee", "480,000 KRW", a))
        .await?;
    let page = mino
        .post(
            "/fix",
            &[
                ("id", &a.to_string()),
                ("text", "455,000 KRW, VAT included"),
                ("why", ""),
            ],
        )
        .await?;
    assert!(page.says("Not saved") && page.says("455,000 KRW, VAT included"));
    Ok(())
}

#[tokio::test]
async fn pressing_undo_twice_leaves_it_undone() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let a = mino.told("Acme", "monthly fee", "450,000 KRW").await?;
    let change = change_of(&memory, a)?;
    mino.post("/undo", &[("change", &change)]).await?;
    mino.post("/undo", &[("change", &change)]).await?;
    assert!(
        mino.get("/s?name=Acme")
            .await?
            .says("Nothing holds here now")
    );
    Ok(())
}

#[tokio::test]
async fn a_number_sent_as_a_float_still_replaces() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let a = mino.told("Acme", "monthly fee", "450,000 KRW").await?;
    let float: Value = serde_json::from_str(&format!("{a}.0"))?;
    mino.says(json!([{"subject": "Acme", "label": "fee now", "text": "480,000 KRW", "replaces": [float]}]))
        .await?;
    assert!(
        mino.get("/s?name=Acme").await?.says("1 true now"),
        "the float was dropped without a word"
    );
    Ok(())
}

#[tokio::test]
async fn a_repeated_line_that_ends_another_dates_the_end_when_it_happened() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let new = mino.told("Acme", "fee", "480,000 KRW").await?;
    memory.database()?.execute(
        "UPDATE line SET at = '2026-03-01T00:00:00Z' WHERE id = ?1",
        [new],
    )?;
    memory
        .database()?
        .execute("UPDATE change SET at = '2026-03-01T00:00:00Z'", [])?;
    let old = mino.told("Acme", "monthly fee", "450,000 KRW").await?;
    mino.says(
        json!([{"subject": "Acme", "label": "fee", "text": "480,000 KRW", "replaces": [old]}]),
    )
    .await?;
    let page = mino.get("/s?name=Acme").await?.body();
    assert!(
        !page.contains("Until 1 Mar"),
        "history says the value ended before it was ever said"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reader_never_sees_a_value_missing_while_it_is_being_replaced() -> Outcome {
    let memory = Memory::new()?;
    let mino = memory.mino.clone();
    let many: Vec<Value> = (0..1500)
        .map(|n| json!({"subject": "bulk", "label": format!("l{n}"), "text": "x"}))
        .collect();
    mino.says(Value::Array(many)).await?;
    let mut last = mino.told("Acme", "fee", "v0").await?;
    // Acme's fee is replaced over and over while a second agent saves too
    mino.told("Other", "n", "start").await?;
    let done = std::cell::Cell::new(false);
    let writer = async {
        for n in 1..250 {
            let ids = mino
                .says(json!([{"subject": "Acme", "label": "fee", "text": format!("v{n}"), "replaces": [last]}]))
                .await?;
            last = ids.first().copied().ok_or("not saved")?;
        }
        done.set(true);
        Ok::<_, Box<dyn std::error::Error>>(())
    };
    let other = async {
        let mut n = 0;
        while !done.get() {
            n += 1;
            mino.told("Other", &format!("n{n}"), "x").await?;
        }
        Ok::<_, Box<dyn std::error::Error>>(())
    };
    let reader = async {
        let mut missing = 0;
        while !done.get() {
            let page = mino.get("/s?name=Acme").await?.body();
            if !page.contains("1 true now") {
                missing += 1;
            }
        }
        Ok::<_, Box<dyn std::error::Error>>(missing)
    };
    let ((), (), missing) = tokio::try_join!(writer, other, reader)?;
    assert_eq!(missing, 0);
    Ok(())
}

fn put_copy(from: &Memory, into: &Memory) -> Outcome {
    let copies = into.folder.path().join("copies");
    std::fs::create_dir_all(&copies)?;
    let to = copies.join("2026-12-24.db");
    from.database()?
        .execute("VACUUM INTO ?1", [to.to_str().ok_or("path")?])?;
    Ok(())
}

#[tokio::test]
async fn restoring_on_a_set_up_machine_keeps_its_agents_and_browsers() -> Outcome {
    let old = Memory::new()?;
    old.mino.told("Acme", "fee", "450,000 KRW").await?;
    let new = Memory::new()?;
    let desk = new.another("desk")?;
    for table in ["connection", "browser"] {
        new.database()?.execute(
            &format!(
                "UPDATE {table}
                 SET person = (SELECT id FROM person WHERE owner)
                 WHERE person = (SELECT id FROM person WHERE name = 'desk')"
            ),
            [],
        )?;
    }
    put_copy(&old, &new)?;
    restore(&Config::in_folder(new.folder.path())?, None).await?;
    desk.told("Acme", "contact", "Priya").await?;
    let page = desk.get("/s?name=Acme").await?;
    assert!(page.says("450,000 KRW") && page.says("Priya"));
    Ok(())
}

#[tokio::test]
async fn restoring_into_a_running_program_shows_what_came_back() -> Outcome {
    let old = Memory::new()?;
    old.mino.told("me", "coffee", "oat milk").await?;
    let new = Memory::new()?;
    let id = new.mino.told("me", "test", "erased since").await?;
    new.mino.post("/erase", &[("id", &id.to_string())]).await?;
    put_copy(&old, &new)?;
    restore(&Config::in_folder(new.folder.path())?, None).await?;
    let page = new.mino.get("/s?name=me").await?;
    assert!(page.says("oat milk") && !page.says("erased since"));
    Ok(())
}
