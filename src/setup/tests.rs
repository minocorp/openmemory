use std::path::{Path, PathBuf};

use super::*;

// A machine of its own in a folder, with Cursor on it, and nothing that keeps a service.
struct Home {
    folder: tempfile::TempDir,
    machine: Machine,
}

impl Home {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join(".cursor")).unwrap();
        let machine = Machine {
            home: folder.path().to_owned(),
            data: folder.path().join(".openmemory"),
            variable: |_| None,
        };
        std::fs::create_dir(&machine.data).unwrap();
        // A port on which nothing answers.
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let settings = format!("OPENMEMORY_LISTEN=127.0.0.1:{port}\n");
        std::fs::write(machine.data.join(config::FILE), settings).unwrap();
        Self { folder, machine }
    }

    async fn set_up(&self) {
        let config = Config::in_folder(&self.machine.data).unwrap();
        setup_on(&self.machine, Keeper::Nobody, config)
            .await
            .unwrap();
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }
}

fn text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

#[tokio::test]
async fn a_machine_whose_agents_use_a_memory_elsewhere_is_left_alone() {
    let home = Home::new();
    let entry = home.path(".cursor/mcp.json");
    std::fs::write(&entry, "{\"mine\": 1}").unwrap();
    std::fs::create_dir(home.machine.data.join("tokens")).unwrap();
    let note = home.machine.data.join("tokens/elsewhere");
    std::fs::write(note, "https://memory.example.com").unwrap();
    home.set_up().await;
    assert_eq!(text(&entry), "{\"mine\": 1}");
    assert!(!home.machine.data.join("memory.db").exists());
}

#[tokio::test]
async fn an_agent_disconnected_on_the_page_stays_disconnected() {
    let home = Home::new();
    home.set_up().await;
    let entry = home.path(".cursor/mcp.json");
    let before = text(&entry);
    assert!(before.contains("openmemory"));
    let database = rusqlite::Connection::open(home.machine.data.join("memory.db")).unwrap();
    let (person, id) = database
        .query_row("SELECT person, id FROM connection", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert!(connections::disconnect(&database, person, id).unwrap());
    home.set_up().await;
    let working: i64 = database
        .query_row(
            "SELECT count(*) FROM connection WHERE removed_at IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(working, 0);
    assert_eq!(text(&entry), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_takes_the_connections_off_the_server_too() {
    let home = Home::new();
    home.set_up().await;
    let config = Config::in_folder(&home.machine.data).unwrap();
    let listener = tokio::net::TcpListener::bind(config.listen).await.unwrap();
    let app = App::open(config.clone()).unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, crate::router(app)).await });
    let machine = home.machine.clone();
    tokio::task::spawn_blocking(move || remove_from(&machine, Keeper::Nobody, &config))
        .await
        .unwrap()
        .unwrap();
    server.abort();
    let database = rusqlite::Connection::open(home.machine.data.join("memory.db")).unwrap();
    let working: i64 = database
        .query_row(
            "SELECT count(*) FROM connection WHERE removed_at IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(working, 0);
    assert!(!text(&home.path(".cursor/mcp.json")).contains("openmemory"));
}

// A new Mac has not got the program's folder on PATH.
#[test]
fn the_commands_in_the_readme_say_where_the_program_is() {
    let readme = include_str!("../../README.md");
    for bare in ["`openmemory ", "\nopenmemory "] {
        assert!(!readme.contains(bare), "{bare:?}");
    }
}
