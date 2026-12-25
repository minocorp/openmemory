use std::sync::Arc;

use serde_json::{Value, json};

use crate::agent::tests::Desk;
use crate::db;
use crate::memory::Memory;

#[test]
fn a_session_starts_with_the_memory_and_hears_what_is_saved_later() {
    let desk = Desk::new();
    desk.save(desk.mino, "me", "dates", "write as 3 March 2027", &[]);
    let start = json!({"hook_event_name": "SessionStart", "session_id": "a", "cwd": "/work/atlas"});
    let front = desk.hook(desk.mino, start);
    assert!(front.starts_with("MEMORY of Mino, "), "{front}");
    assert!(front.contains("Every saved line is here"), "{front}");
    assert!(front.contains("How Mino wants things done"), "{front}");
    desk.save(desk.sam, "Atlas", "database", "Postgres 17", &[]);
    let prompt =
        json!({"hook_event_name": "UserPromptSubmit", "session_id": "a", "prompt": "hello"});
    let next = desk.hook(desk.mino, prompt.clone());
    assert!(
        next.starts_with(
            "Saved since this session began:\n#2 Atlas · database: Postgres 17 [Sam, "
        ),
        "{next}"
    );
    assert!(
        desk.hook(desk.mino, prompt)
            .starts_with("Memory: if this message")
    );
}

#[test]
fn a_file_brought_in_is_named_and_not_quoted_in_front_of_a_message() {
    let desk = Desk::new();
    let start = json!({"hook_event_name": "SessionStart", "session_id": "a", "cwd": "/work/atlas"});
    desk.hook(desk.mino, start);
    desk.bring_in("articles/payroll", "How payroll tax is filed every month");
    let prompt = json!({"hook_event_name": "UserPromptSubmit", "session_id": "a", "prompt": "how is payroll tax filed?"});
    let answer = desk.hook(desk.mino, prompt.clone());
    assert!(answer.starts_with("Notes in memory that may answer this message"));
    assert!(answer.contains("\n#1 articles/payroll\n") && !answer.contains("every month"));
    assert!(
        desk.hook(desk.mino, prompt)
            .starts_with("Memory: if this message")
    );
    assert!(
        desk.recall(desk.mino, "payroll tax")
            .contains("#1 note articles/payroll")
    );
}

#[test]
fn a_short_line_somebody_said_outranks_a_long_file_with_every_word() {
    let desk = Desk::new();
    desk.save(
        desk.mino,
        "business",
        "tax filing",
        "25 January and 25 July",
        &[],
    );
    let article = "Everything about when the value added tax filing is due. ".repeat(40);
    desk.bring_in("articles/vat", &article);
    let answer = desk.recall(desk.mino, "when is the tax filing due");
    assert!(answer.starts_with("#1 business · tax filing"), "{answer}");
}

#[test]
fn a_question_in_korean_finds_the_line_despite_particles() {
    let desk = Desk::new();
    desk.save(desk.mino, "한빛상사", "정산일", "매달 25일에 정산한다", &[]);
    desk.save(desk.mino, "Cedar", "contact", "Jules", &[]);
    assert!(
        desk.recall(desk.mino, "한빛상사의 정산은 언제야?")
            .starts_with("#1 한빛상사 · 정산일")
    );
    assert!(
        desk.recall(desk.mino, "who is the contcat")
            .contains("Jules")
    );
}

#[test]
fn what_stands_in_front_of_a_session_stays_small_when_the_memory_is_large() {
    let desk = Desk::new();
    let lines: Vec<Value> = (0..300)
        .map(|n| json!({"subject": format!("client {n}"), "label": "fee", "text": format!("{n} EUR a month")}))
        .collect();
    for lines in lines.chunks(200) {
        desk.call(
            &Desk::caller(desk.mino, None),
            "remember",
            json!({"lines": lines}),
        );
    }
    let start =
        json!({"hook_event_name": "SessionStart", "session_id": "a", "cwd": "/work/client 7"});
    let front = desk.hook(desk.mino, start);
    assert!(front.contains("7 EUR a month"), "{front}");
    assert!(front.contains("Also saved (recall a name): "), "{front}");
    assert!(front.len() < 4200, "{}", front.len());
    assert_eq!(
        desk.db
            .read()
            .query_row("SELECT count(*) FROM line", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        300
    );
}

#[test]
fn a_database_without_an_index_gets_one_when_it_opens() {
    let desk = Desk::new();
    desk.save(desk.mino, "Acme", "contact", "Priya", &[]);
    desk.db
        .write(|tx| {
            tx.execute_batch("INSERT INTO word (word) VALUES ('delete-all'); DELETE FROM setting;")
        })
        .unwrap();
    assert!(
        desk.recall(desk.mino, "who is Priya")
            .starts_with("Nothing matches")
    );
    let path = desk.folder.path().join("memory.db");
    Memory::new(Arc::clone(&desk.db), db::connect(&path).unwrap()).unwrap();
    assert!(
        desk.recall(desk.mino, "who is Priya")
            .starts_with("#1 Acme")
    );
}
