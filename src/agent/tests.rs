use std::sync::Arc;

use serde_json::{Value, json};
use tempfile::TempDir;

use crate::access::people;
use crate::agent::{Agents, Caller, Event};
use crate::db::{self, Db};
use crate::memory::{Memory, PersonId, Viewer};

struct Desk {
    agents: Agents,
    db: Arc<Db>,
    mino: PersonId,
    sam: PersonId,
    folder: TempDir,
}

impl Desk {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("memory.db");
        let db = Arc::new(Db::open(&path).unwrap());
        let memory = Memory::new(Arc::clone(&db), db::connect(&path).unwrap()).unwrap();
        let person = |name| {
            db.write(|tx| people::add(tx, name, name == "Mino"))
                .unwrap()
        };
        Self {
            mino: person("Mino"),
            sam: person("Sam"),
            agents: Agents::new(Arc::new(memory)),
            db,
            folder,
        }
    }

    fn caller(person: PersonId, limits: Option<&[&str]>) -> Caller {
        Caller {
            viewer: Viewer {
                person,
                limits: limits.map(|limits| limits.iter().map(ToString::to_string).collect()),
            },
            agent: "Claude Code".to_owned(),
        }
    }

    fn call(&self, caller: &Caller, tool: &str, arguments: Value) -> String {
        let arguments = arguments.as_object().unwrap();
        self.agents.call(caller, tool, arguments).unwrap().unwrap()
    }

    fn save(
        &self,
        person: PersonId,
        subject: &str,
        label: &str,
        text: &str,
        replaces: &[i64],
    ) -> String {
        let line = json!({"subject": subject, "label": label, "text": text, "replaces": replaces});
        self.call(
            &Self::caller(person, None),
            "remember",
            json!({"lines": [line]}),
        )
    }

    fn bring_in(&self, subject: &str, text: &str) {
        let caller = Caller {
            agent: "import".to_owned(),
            ..Self::caller(self.mino, None)
        };
        let line = json!({"subject": subject, "label": "page", "text": text});
        self.call(&caller, "remember", json!({"lines": [line]}));
    }

    fn recall(&self, person: PersonId, query: &str) -> String {
        self.call(
            &Self::caller(person, None),
            "recall",
            json!({"query": query}),
        )
    }

    fn hook(&self, person: PersonId, event: Value) -> String {
        let event: Event = serde_json::from_value(event).unwrap();
        self.agents
            .hook(&Self::caller(person, None), &event)
            .unwrap()
    }
}

#[test]
fn a_change_ends_the_old_line_and_keeps_it_as_history() {
    let desk = Desk::new();
    assert!(
        desk.save(desk.mino, "Acme", "fee", "38 EUR", &[])
            .starts_with("Saved #1 Acme · fee: 38 EUR")
    );
    let answer = desk.save(desk.mino, "acme", "Fee", "44 EUR", &[1]);
    assert_eq!(answer, "Saved #2 Acme · Fee: 44 EUR (ended #1: 38 EUR)");
    let recalled = desk.recall(desk.mino, "Acme");
    assert!(
        recalled.starts_with("#2 Acme · Fee: 44 EUR ["),
        "{recalled}"
    );
    assert!(recalled.contains("\n    old, until "), "{recalled}");
    assert!(recalled.contains(": 38 EUR [said "), "{recalled}");
    assert!(
        desk.recall(desk.mino, "#1")
            .starts_with("#1 is over. Now:\n#2 Acme")
    );
}

#[test]
fn a_line_that_only_looks_alike_is_named_and_not_ended() {
    let desk = Desk::new();
    desk.save(desk.mino, "Acme", "fee", "38 EUR", &[]);
    let answer = desk.save(desk.mino, "Acme", "fee", "44 EUR", &[]);
    assert!(
        answer.contains("#1 has the same subject and label and still holds: \"38 EUR\""),
        "{answer}"
    );
    let recalled = desk.recall(desk.mino, "Acme");
    assert!(recalled.contains("38 EUR") && recalled.contains("44 EUR"));
}

#[test]
fn saying_the_same_again_adds_nothing() {
    let desk = Desk::new();
    desk.save(desk.mino, "Acme", "fee", "38 EUR", &[]);
    assert!(
        desk.save(desk.mino, "Acme", "fee", "38 EUR", &[])
            .starts_with("Saved already as #1")
    );
}

#[test]
fn what_stands_on_me_is_nobody_elses() {
    let desk = Desk::new();
    desk.save(desk.mino, "me", "tea", "jasmine", &[]);
    desk.save(desk.sam, "me", "tea", "rooibos", &[]);
    let seen = [
        desk.recall(desk.sam, ""),
        desk.recall(desk.sam, "tea jasmine"),
        desk.recall(desk.sam, "#1"),
    ];
    assert!(
        seen.iter()
            .all(|answer| !answer.contains("jasmine") || answer.contains("Nothing matches")),
        "{seen:?}"
    );
    assert!(seen[0].contains("rooibos"));
    let forgotten = desk.call(&Desk::caller(desk.sam, None), "forget", json!({"ids": [1]}));
    assert_eq!(forgotten, "There is no line #1.");
}

#[test]
fn a_private_line_cannot_end_a_shared_one() {
    let desk = Desk::new();
    desk.save(desk.mino, "me", "editor", "Vim", &[]);
    desk.save(desk.mino, "team", "editor", "Zed", &[]);
    let answer = desk.save(desk.mino, "me", "editor", "Helix", &[1, 2]);
    assert!(
        answer.contains("(ended #1: Vim)") && answer.contains("#2 is shared and still holds"),
        "{answer}"
    );
}

#[test]
fn a_limited_connection_sees_and_writes_its_subjects_only() {
    let desk = Desk::new();
    desk.save(desk.mino, "projects/harbor", "queue", "SQLite", &[]);
    desk.save(desk.mino, "Northwind", "fee", "450,000 KRW", &[]);
    desk.save(desk.mino, "me", "shell", "fish", &[]);
    let limited = Desk::caller(desk.mino, Some(&["projects"]));
    for query in ["", "Northwind", "450,000 fish", "#2", "#3", "unfinished"] {
        let answer = desk.call(&limited, "recall", json!({"query": query}));
        assert!(
            !answer.contains("450,000 KRW") && !answer.contains("shell"),
            "{query}: {answer}"
        );
    }
    assert!(
        desk.call(&limited, "recall", json!({"query": "harbor"}))
            .contains("SQLite")
    );
    let line = json!({"subject": "Northwind", "label": "fee", "text": "1 KRW"});
    let answer = desk.call(&limited, "remember", json!({"lines": [line]}));
    assert_eq!(
        answer,
        "NOT SAVED: this connection may only save about projects."
    );
}

#[test]
fn forgetting_takes_the_history_along() {
    let desk = Desk::new();
    desk.save(desk.mino, "Acme", "fee", "38 EUR", &[]);
    desk.save(desk.mino, "Acme", "fee", "44 EUR", &[1]);
    let answer = desk.call(
        &Desk::caller(desk.mino, None),
        "forget",
        json!({"ids": ["#2"]}),
    );
    assert!(answer.starts_with("Forgotten: #2, #1."), "{answer}");
    assert_eq!(
        desk.recall(desk.mino, "fee"),
        "Nothing matches these words. Subjects, to recall by name: none"
    );
}

#[test]
fn a_secret_is_refused_and_the_rest_is_kept() {
    let desk = Desk::new();
    let lines = json!([
        {"subject": "Acme", "label": "login", "text": "the password is hunter2!"},
        {"subject": "Acme", "label": "contact", "text": "Priya"},
    ]);
    let answer = desk.call(
        &Desk::caller(desk.mino, None),
        "remember",
        json!({"lines": lines.to_string()}),
    );
    assert!(
        answer.starts_with("NOT SAVED: this looks like a password."),
        "{answer}"
    );
    assert!(
        answer.contains("Saved #1 Acme · contact: Priya"),
        "{answer}"
    );
}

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
fn a_memory_of_thousands_stays_within_its_room() {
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
