use std::fs::File;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use flate2::read::GzDecoder;
use jiff::ToSpan;
use rusqlite::Connection;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

const BINARY: &str = env!("CARGO_BIN_EXE_openmemory");
const TOKEN: &str = "token-of-a-test";

pub(crate) fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

// One computer with its data folder, and openmemory on it, running or not.
pub(crate) struct Machine {
    pub(crate) folder: TempDir,
    port: u16,
    settings: Vec<(&'static str, String)>,
    server: Option<Child>,
}

impl Machine {
    pub(crate) fn new(settings: Vec<(&'static str, String)>) -> Self {
        Self {
            folder: tempfile::tempdir().unwrap(),
            port: free_port(),
            settings,
            server: None,
        }
    }

    pub(crate) fn running(settings: Vec<(&'static str, String)>) -> Self {
        let mut machine = Self::new(settings);
        machine.start();
        machine.sign_in();
        machine
    }

    // As a folder is that was made before the program first ran.
    pub(crate) fn folder_open_to_all(&self) {
        let open = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(self.folder.path(), open).unwrap();
    }

    fn command(&self) -> Command {
        let mut command = Command::new(BINARY);
        command
            .env_clear()
            .env("OPENMEMORY_DATA", self.folder.path())
            .env("OPENMEMORY_LISTEN", format!("127.0.0.1:{}", self.port))
            .envs(self.settings.iter().map(|(name, value)| (name, value)));
        command
    }

    pub(crate) fn start(&mut self) {
        let log = File::options()
            .create(true)
            .append(true)
            .open(self.folder.path().join("log"))
            .unwrap();
        let server = self
            .command()
            .arg("serve")
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        self.server = Some(server);
        wait("the server to answer", || {
            self.run(&["health"]).status.success()
        });
    }

    pub(crate) fn kill(&mut self) {
        if let Some(mut server) = self.server.take() {
            server.kill().unwrap();
            server.wait().unwrap();
        }
    }

    pub(crate) fn signal_kill(&self) {
        let pid = self.server.as_ref().unwrap().id().to_string();
        assert!(
            Command::new("kill")
                .args(["-9", &pid])
                .status()
                .unwrap()
                .success()
        );
    }

    pub(crate) fn stop(&mut self) {
        if let Some(mut server) = self.server.take() {
            let pid = server.id().to_string();
            assert!(Command::new("kill").arg(pid).status().unwrap().success());
            assert!(server.wait().unwrap().success(), "{}", self.log());
        }
    }

    pub(crate) fn run(&self, arguments: &[&str]) -> Output {
        self.command().args(arguments).output().unwrap()
    }

    pub(crate) fn restore(&self, arguments: &[&str]) -> Result<String, String> {
        let output = self.run(&[&["restore"], arguments].concat());
        let text = |bytes| String::from_utf8(bytes).unwrap();
        if output.status.success() {
            Ok(text(output.stdout))
        } else {
            Err(text(output.stderr))
        }
    }

    pub(crate) fn log(&self) -> String {
        std::fs::read_to_string(self.folder.path().join("log")).unwrap_or_default()
    }

    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    pub(crate) fn database(&self) -> Connection {
        let database = Connection::open(self.path("memory.db")).unwrap();
        database.busy_timeout(Duration::from_secs(5)).unwrap();
        database
    }

    pub(crate) fn sign_in(&self) {
        let hash = URL_SAFE_NO_PAD.encode(Sha256::digest(TOKEN));
        self.database()
            .execute_batch(&format!(
                "INSERT INTO person (name, handle, owner) VALUES ('Sam', 'sam', 1);
                 INSERT INTO connection (person, agent, place, token_hash, made_at)
                 VALUES (last_insert_rowid(), 'Claude Code', 'test', '{hash}', '2026-12-01T00:00:00Z');"
            ))
            .unwrap();
    }

    fn call(&self, tool: &str, arguments: &Value) -> Option<String> {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments}})
        .to_string();
        let mut server = TcpStream::connect(("127.0.0.1", self.port)).ok()?;
        write!(
            server,
            "POST /mcp HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {TOKEN}\r\n\
             Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .ok()?;
        let mut answer = String::new();
        server.read_to_string(&mut answer).ok()?;
        let (_, body) = answer.split_once("\r\n\r\n")?;
        let body: Value = serde_json::from_str(body).ok()?;
        Some(body["result"]["content"][0]["text"].as_str()?.to_owned())
    }

    // Whether openmemory answered "Saved".
    pub(crate) fn try_save(&self, text: &str) -> bool {
        let line = json!({"subject": "Acme", "label": text, "text": text});
        self.call("remember", &json!({"lines": [line]}))
            .is_some_and(|answer| answer.starts_with("Saved"))
    }

    pub(crate) fn save(&self, text: &str) {
        assert!(self.try_save(text), "{}", self.log());
    }

    pub(crate) fn forget(&self, id: i64) {
        self.call("forget", &json!({"ids": [id]})).unwrap();
    }

    pub(crate) fn texts(&self) -> Vec<String> {
        texts(&self.path("memory.db"))
    }

    pub(crate) fn today_here(&self) -> PathBuf {
        self.path(&format!("copies/{}.db", day(0)))
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        self.kill();
    }
}

pub(crate) fn day(ago: i64) -> String {
    jiff::Timestamp::now()
        .to_zoned_datetime(jiff::tz::TimeZone::system())
        .date()
        .saturating_sub(ago.days())
        .to_string()
}

pub(crate) fn texts(database: &Path) -> Vec<String> {
    let database = Connection::open(database).unwrap();
    database
        .prepare("SELECT text FROM line ORDER BY id")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

pub(crate) fn unpacked(packed: &[u8]) -> Option<Vec<u8>> {
    let mut whole = Vec::new();
    GzDecoder::new(packed).read_to_end(&mut whole).ok()?;
    Some(whole)
}

// The lines in a compressed copy, none if it is not there or not whole.
pub(crate) fn texts_in(packed: Option<&[u8]>) -> Vec<String> {
    let Some(whole) = packed.and_then(unpacked) else {
        return Vec::new();
    };
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), whole).unwrap();
    texts(file.path())
}

pub(crate) fn holds(bytes: &[u8], word: &str) -> bool {
    bytes
        .windows(word.len())
        .any(|part| part == word.as_bytes())
}

pub(crate) fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(40);
    while !done() {
        assert!(Instant::now() < until, "waited too long for {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}
