mod common;

use common::{Memory, Outcome, Part, unzipped, zip_of};
use serde_json::json;
use unicode_normalization::UnicodeNormalization;

fn three_hundred() -> Vec<(String, String)> {
    (0..300)
        .map(|n| {
            let path = format!("area{}/topic{}/note {n}.md", n % 5, n % 3);
            (path, format!("---\ntitle: \"Note {n}\"\n---\n\n본문 {n}\n"))
        })
        .collect()
}

fn borrowed(files: &[(String, String)]) -> Vec<(&str, &str)> {
    files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect()
}

fn subjects(memory: &Memory) -> Result<Vec<(String, String)>, rusqlite::Error> {
    memory
        .database()?
        .prepare(
            "SELECT subject, text FROM line
             WHERE id NOT IN (SELECT line FROM ending) ORDER BY subject",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

#[tokio::test]
async fn three_hundred_notes_arrive_with_their_folders_once() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let notes = three_hundred();
    let zip = zip_of(&borrowed(&notes))?;
    let first = mino
        .upload("/import", &[Part::File("zip", "n.zip", &zip)])
        .await?;
    assert!(first.says("300 files brought in"), "{}", first.body());
    let mut wanted = notes.clone();
    wanted.sort();
    assert_eq!(subjects(&memory)?, wanted);
    assert!(mino.get("/").await?.says("300 files brought in"));
    let home = mino.get("/").await?;
    let listed = "href=\"/all?files=true\">300 files brought in</a>";
    assert!(home.says(listed), "{}", home.body());
    assert!(!home.says("area0/topic0"));

    let again = mino
        .upload("/import", &[Part::File("zip", "n.zip", &zip)])
        .await?;
    assert!(again.says("0 files brought in") && again.says("300 already here."));

    let changed = zip_of(&[("area0/topic0/note 0.md", "rewritten")])?;
    let newer = mino
        .upload("/import", &[Part::File("zip", "n.zip", &changed)])
        .await?;
    assert!(newer.says("1 file brought in"));
    let record = mino.get("/s?name=area0%2Ftopic0%2Fnote+0.md").await?;
    assert!(record.says("rewritten") && record.says("1 earlier version of the file"));
    assert!(mino.get("/?q=rewritten").await?.says("rewritten"));
    Ok(())
}

#[tokio::test]
async fn a_folder_from_the_browser_arrives_and_secrets_stay_out() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let name: String = "회의/결정.md".nfd().collect();
    let page = mino
        .upload(
            "/import",
            &[
                Part::Text("path", &name),
                Part::File("file", "a", "결정했다".as_bytes()),
                Part::Text("path", "keys.md"),
                Part::File("file", "b", b"token ghp_abcdefghijklmnopqrstuvwx"),
                Part::Text("path", "picture.txt"),
                Part::File("file", "c", &[0xff, 0xfe, 0x00]),
                Part::Text("path", ".obsidian/app.md"),
                Part::File("file", "d", b"hidden"),
                Part::Text("path", "<b>.md"),
                Part::File("file", "e", b"<script>alert(1)</script>"),
            ],
        )
        .await?;
    assert!(page.says("2 files brought in"), "{}", page.body());
    assert!(page.says("a secret inside") && page.says("keys.md"));
    assert!(page.says("picture.txt"));
    let stored = subjects(&memory)?;
    assert_eq!(
        stored[1],
        ("회의/결정.md".to_owned(), "결정했다".to_owned())
    );
    let record = mino.get("/s?name=%3Cb%3E.md").await?;
    assert!(!record.says("<script>alert") && !record.says("<b>.md"));

    let change: i64 = memory
        .database()?
        .query_row("SELECT max(id) FROM change", [], |row| row.get(0))?;
    mino.post("/undo", &[("change", &change.to_string())])
        .await?;
    assert!(!mino.get("/?q=결정했다").await?.says("결정.md"));
    Ok(())
}

#[tokio::test]
async fn a_file_is_shown_as_words_and_counted_as_a_file() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let note = "---\ntitle: Cafe\ntags: [old, moved]\n---\n\n# Cafe\n\nThe **deposit** went to [[Birch]].\n";
    mino.upload(
        "/import",
        &[
            Part::Text("path", "cafe.md"),
            Part::File("file", "a", note.as_bytes()),
        ],
    )
    .await?;
    let shown = "Cafe The deposit went to";
    assert!(mino.get("/all?files=true").await?.says(shown));
    let found = mino.get("/?q=birch").await?;
    assert!(
        found.says("1 file about") && found.says(shown),
        "{}",
        found.text()
    );
    mino.told("Birch", "deposit", "300 euros").await?;
    assert!(mino.get("/?q=birch").await?.says("1 fact and 1 file about"));
    Ok(())
}

#[tokio::test]
async fn everything_leaves_as_a_zip_and_comes_back() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    let notes = three_hundred();
    let zip = zip_of(&borrowed(&notes))?;
    mino.upload("/import", &[Part::File("zip", "n.zip", &zip)])
        .await?;
    mino.told("clients/Acme: \"new\"", "fee", "450,000 KRW")
        .await?;
    let content = vec![7_u8; 900_000];
    mino.upload(
        "/add",
        &[
            Part::Text("subject", "Acme"),
            Part::File("file", "scan.bin", &content),
        ],
    )
    .await?;

    let download = mino.get("/export").await?;
    assert!(
        download.disposition.contains("''memory-"),
        "{}",
        download.disposition
    );
    let files = unzipped(&download.bytes)?;
    for (path, text) in &notes {
        let found = files.iter().find(|(name, _)| name == path);
        assert_eq!(
            found.map(|(_, content)| content.as_slice()),
            Some(text.as_bytes()),
            "{path}"
        );
    }
    let page = files
        .iter()
        .find(|(name, _)| name == "clients/Acme- -new-.md");
    let page = String::from_utf8(page.ok_or("no subject page")?.1.clone())?;
    assert!(
        page.contains("- **fee**: 450,000 KRW · Mino told Claude Code"),
        "{page}"
    );
    assert!(
        files
            .iter()
            .any(|(name, data)| name == "files/Acme/scan.bin" && *data == content)
    );

    let out = memory.folder.path().join("out.zip");
    openmemory::export(&memory.app, &out)?;
    assert_eq!(unzipped(&std::fs::read(&out)?)?, files);

    let other = Memory::new()?;
    openmemory::import(&other.app, &out)?;
    let arrived = subjects(&other)?;
    assert!(notes.iter().all(|note| arrived.contains(note)));
    Ok(())
}

#[tokio::test]
async fn the_command_brings_a_folder() -> Outcome {
    let memory = Memory::new()?;
    let folder = tempfile::tempdir()?;
    std::fs::create_dir_all(folder.path().join("deep/er"))?;
    std::fs::create_dir_all(folder.path().join(".git"))?;
    std::fs::write(folder.path().join("deep/er/a.md"), "one")?;
    std::fs::write(folder.path().join("b.txt"), "two")?;
    std::fs::write(folder.path().join("c.png"), "no")?;
    std::fs::write(folder.path().join(".git/d.md"), "no")?;
    openmemory::import(&memory.app, folder.path())?;
    openmemory::import(&memory.app, folder.path())?;
    assert_eq!(
        subjects(&memory)?,
        [
            ("b.txt".to_owned(), "two".to_owned()),
            ("deep/er/a.md".to_owned(), "one".to_owned()),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn facts_move_to_another_memory_as_facts() -> Outcome {
    let laptop = Memory::new()?;
    let mino = &laptop.mino;
    let fee = mino.told("Acme", "fee", "450,000 KRW").await?;
    laptop.database()?.execute(
        "UPDATE line SET at = '2026-03-02T09:00:00Z' WHERE id = ?1",
        [fee],
    )?;
    let contact = mino.told("Acme", "contact", "Dana").await?;
    let ended = [("id", &*contact.to_string())];
    mino.post("/end", &ended).await?;
    mino.told("me", "tone", "Short answers").await?;
    mino.told("Birch", "port", "6543").await?;
    let zip = mino.get("/export").await?.bytes;

    let server = Memory::new()?;
    let ada = server.another("ada")?;
    server.mino.told("birch", "Port", "6543").await?;
    let export = [Part::File("zip", "memory.zip", &zip)];
    let page = server.mino.upload("/import", &export).await?;
    assert!(page.says("2 facts brought in"), "{}", page.body());
    assert!(page.says("1 already here."));
    let told = server.mino.call("recall", json!({"query": "Acme"})).await?;
    assert!(
        told.contains("Acme · fee: 450,000 KRW") && told.contains("Mar 2026"),
        "{told}"
    );
    assert!(!told.contains("Dana"), "{told}");
    assert!(
        server
            .mino
            .get("/s?name=Acme")
            .await?
            .says("You told Claude Code, 2 Mar")
    );
    assert!(server.mino.get("/s?name=me").await?.says("Short answers"));
    assert!(!ada.get("/?q=answers").await?.says("Short"));
    let again = server.mino.upload("/import", &export).await?;
    assert!(again.says("0 files brought in"));
    Ok(())
}

#[tokio::test]
async fn an_export_brought_in_again_keeps_private_lines_private() -> Outcome {
    let memory = Memory::new()?;
    let mino = &memory.mino;
    mino.told("me", "salary", "I pay myself 3,000,000").await?;
    let export = mino.get("/export").await?;
    let files = unzipped(&export.bytes)?;
    let other = Memory::new()?;
    let ada = other.another("ada")?;
    let texts: Vec<(String, String)> = files
        .into_iter()
        .map(|(n, c)| (n, String::from_utf8_lossy(&c).into_owned()))
        .collect();
    let zip = zip_of(
        &texts
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect::<Vec<_>>(),
    )?;
    other
        .mino
        .upload("/import", &[Part::File("zip", "x.zip", &zip)])
        .await?;
    let seen = ada.get("/?q=salary").await?;
    assert!(
        !seen.says("3,000,000"),
        "another person reads the owner's private line"
    );
    Ok(())
}

#[tokio::test]
async fn a_zip_from_korean_windows_keeps_its_names() -> Outcome {
    let memory = Memory::new()?;
    // "메모.md" in CP949 without the UTF-8 flag, as Explorer writes it
    let mut zip = zip_of(&[("XXXX.md", "hello")])?;
    let name: &[u8] = &[0xB8, 0xDE, 0xB8, 0xF0];
    for i in 0..zip.len() - 4 {
        if &zip[i..i + 4] == b"XXXX" {
            zip[i..i + 4].copy_from_slice(name);
        }
    }
    memory
        .mino
        .upload("/import", &[Part::File("zip", "w.zip", &zip)])
        .await?;
    let subject: String = memory
        .database()?
        .query_row("SELECT subject FROM line", [], |r| r.get(0))?;
    assert_eq!(subject, "메모.md");
    Ok(())
}
