#![expect(dead_code, reason = "each test program uses its own part")]

use std::error::Error;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use openmemory::{App, Config, router};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tower::ServiceExt;

pub(crate) type Outcome = Result<(), Box<dyn Error>>;

const ORIGIN: &str = "http://localhost:6366";
const BOUNDARY: &str = "----openmemory-test";

pub(crate) struct Page {
    pub(crate) status: StatusCode,
    pub(crate) location: String,
    pub(crate) disposition: String,
    pub(crate) bytes: Vec<u8>,
}

impl Page {
    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }

    // What the page holds besides its style sheet.
    pub(crate) fn body(&self) -> String {
        let text = self.text();
        match text.split_once("</style>") {
            Some((_, body)) => body.to_owned(),
            None => text,
        }
    }

    pub(crate) fn says(&self, words: &str) -> bool {
        self.body().contains(words)
    }
}

pub(crate) enum Part<'a> {
    Text(&'a str, &'a str),
    File(&'a str, &'a str, &'a [u8]),
}

// One person in one browser, with one connected agent.
#[derive(Clone)]
pub(crate) struct Person {
    cookie: String,
    token: String,
    router: Router,
}

pub(crate) struct Memory {
    pub(crate) app: App,
    pub(crate) folder: TempDir,
    pub(crate) mino: Person,
}

fn hashed(secret: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(secret.as_bytes()))
}

impl Memory {
    pub(crate) fn new() -> Result<Self, Box<dyn Error>> {
        let folder = tempfile::tempdir()?;
        let app = App::open(Config::in_folder(folder.path())?)?;
        let mino = Self::enter(&app, folder.path(), "mino", true)?;
        Ok(Self { app, folder, mino })
    }

    pub(crate) fn database(&self) -> Result<Connection, rusqlite::Error> {
        Connection::open(self.folder.path().join("memory.db"))
    }

    fn enter(app: &App, folder: &Path, name: &str, owner: bool) -> Result<Person, Box<dyn Error>> {
        let database = Connection::open(folder.join("memory.db"))?;
        database.execute(
            "INSERT INTO person (name, handle, owner) VALUES (?1, ?1, ?2)",
            params![name, owner],
        )?;
        let person = database.last_insert_rowid();
        let now = "2026-12-01T09:00:00Z";
        let (cookie, token) = (format!("browser-{name}"), format!("agent-{name}"));
        database.execute(
            "INSERT INTO browser (token_hash, person, made_at, used_at) VALUES (?1, ?2, ?3, ?4)",
            params![hashed(&cookie), person, now, "2099-01-01T00:00:00Z"],
        )?;
        database.execute(
            "INSERT INTO connection (person, agent, place, token_hash, made_at)
             VALUES (?1, 'Claude Code', 'desk', ?2, ?3)",
            params![person, hashed(&token), now],
        )?;
        Ok(Person {
            cookie,
            token,
            router: router(app.clone()),
        })
    }

    pub(crate) fn another(&self, name: &str) -> Result<Person, Box<dyn Error>> {
        Self::enter(&self.app, self.folder.path(), name, false)
    }

    // The same person at the same memory, opened anew.
    pub(crate) fn on(&self, app: &App) -> Person {
        Person {
            router: router(app.clone()),
            ..self.mino.clone()
        }
    }

    // Every byte of every file in the data folder.
    pub(crate) fn bytes_hold(&self, words: &str) -> Result<Vec<PathBuf>, Box<dyn Error>> {
        let mut found = Vec::new();
        let mut folders = vec![self.folder.path().to_owned()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder)? {
                let path = entry?.path();
                if path.is_dir() {
                    folders.push(path);
                } else if std::fs::read(&path)?
                    .windows(words.len())
                    .any(|window| window == words.as_bytes())
                {
                    found.push(path);
                }
            }
        }
        Ok(found)
    }
}

impl Person {
    async fn send(&self, request: Request<Body>) -> Result<Page, Box<dyn Error>> {
        let response = self.router.clone().oneshot(request).await?;
        let header = |name| {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_owned()
        };
        Ok(Page {
            status: response.status(),
            location: header(header::LOCATION),
            disposition: header(header::CONTENT_DISPOSITION),
            bytes: to_bytes(response.into_body(), usize::MAX).await?.to_vec(),
        })
    }

    pub(crate) async fn get(&self, path: &str) -> Result<Page, Box<dyn Error>> {
        let request = Request::get(path)
            .header(header::COOKIE, format!("openmemory={}", self.cookie))
            .body(Body::empty())?;
        self.send(request).await
    }

    async fn post_as(
        &self,
        path: &str,
        kind: &str,
        body: Vec<u8>,
        origin: &str,
    ) -> Result<Page, Box<dyn Error>> {
        let request = Request::post(path)
            .header(header::COOKIE, format!("openmemory={}", self.cookie))
            .header(header::ORIGIN, origin)
            .header(header::CONTENT_TYPE, kind)
            .body(Body::from(body))?;
        self.send(request).await
    }

    pub(crate) async fn post(
        &self,
        path: &str,
        fields: &[(&str, &str)],
    ) -> Result<Page, Box<dyn Error>> {
        self.post_from(ORIGIN, path, fields).await
    }

    pub(crate) async fn post_from(
        &self,
        origin: &str,
        path: &str,
        fields: &[(&str, &str)],
    ) -> Result<Page, Box<dyn Error>> {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields)
            .finish();
        let kind = "application/x-www-form-urlencoded";
        self.post_as(path, kind, body.into_bytes(), origin).await
    }

    pub(crate) async fn upload(
        &self,
        path: &str,
        parts: &[Part<'_>],
    ) -> Result<Page, Box<dyn Error>> {
        let mut body = Vec::new();
        for part in parts {
            write!(body, "--{BOUNDARY}\r\nContent-Disposition: form-data; ")?;
            match part {
                Part::Text(name, value) => {
                    write!(body, "name=\"{name}\"\r\n\r\n{value}\r\n")?;
                }
                Part::File(name, filename, content) => {
                    write!(body, "name=\"{name}\"; filename=\"{filename}\"\r\n\r\n")?;
                    body.extend_from_slice(content);
                    body.extend_from_slice(b"\r\n");
                }
            }
        }
        write!(body, "--{BOUNDARY}--\r\n")?;
        let kind = format!("multipart/form-data; boundary={BOUNDARY}");
        self.post_as(path, &kind, body, ORIGIN).await
    }

    pub(crate) async fn call(
        &self,
        tool: &str,
        arguments: Value,
    ) -> Result<String, Box<dyn Error>> {
        let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments}});
        let request = Request::post("/mcp")
            .header(header::HOST, "localhost:6366")
            .header(header::AUTHORIZATION, format!("Bearer {}", self.token))
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ACCEPT, "application/json, text/event-stream")
            .body(Body::from(call.to_string()))?;
        let page = self.send(request).await?;
        let answer: Value = serde_json::from_slice(&page.bytes)?;
        Ok(answer["result"]["content"][0]["text"]
            .as_str()
            .ok_or_else(|| page.text())?
            .to_owned())
    }

    pub(crate) async fn hook(&self, event: Value) -> Result<Page, Box<dyn Error>> {
        let request = Request::post("/hook")
            .header(header::AUTHORIZATION, format!("Bearer {}", self.token))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(event.to_string()))?;
        self.send(request).await
    }

    // One save of the agent, and the numbers it gave the lines.
    pub(crate) async fn says(&self, lines: Value) -> Result<Vec<i64>, Box<dyn Error>> {
        let answer = self.call("remember", json!({ "lines": lines })).await?;
        answer
            .lines()
            .filter_map(|line| line.strip_prefix("Saved #"))
            .map(|line| Ok(line.split(' ').next().unwrap_or_default().parse()?))
            .collect()
    }

    pub(crate) async fn told(
        &self,
        subject: &str,
        label: &str,
        text: &str,
    ) -> Result<i64, Box<dyn Error>> {
        let ids = self
            .says(json!([{"subject": subject, "label": label, "text": text}]))
            .await?;
        ids.first().copied().ok_or_else(|| "not saved".into())
    }

    pub(crate) async fn forgets(&self, id: i64) -> Result<String, Box<dyn Error>> {
        self.call("forget", json!({"ids": [id]})).await
    }
}

pub(crate) fn zip_of(files: &[(&str, &str)]) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())?;
        zip.write_all(content.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}

pub(crate) type Files = Vec<(String, Vec<u8>)>;

pub(crate) fn unzipped(bytes: &[u8]) -> Result<Files, Box<dyn Error>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
    let mut files = Vec::new();
    for place in 0..archive.len() {
        let mut entry = archive.by_index(place)?;
        let name = entry.name()?.into_owned();
        let mut content = Vec::new();
        entry.read_to_end(&mut content)?;
        files.push((name, content));
    }
    Ok(files)
}
