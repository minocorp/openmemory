mod sources;

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::Path;

use anyhow::Context;

use crate::access::people;
use crate::app::App;
use crate::memory::{ChangeId, IMPORT, LineId, Memory, NewLine, Viewer, composed, secret_in};

pub(crate) use sources::{Spool, folder, zipped};

pub(crate) const NOTE_BYTES: u64 = 5 * 1024 * 1024;

// The content of one file, or nothing if it is too large to be a note.
pub(crate) type Entry = io::Result<(String, Option<Vec<u8>>)>;

#[derive(Debug, Default)]
pub(crate) struct Brought {
    pub(crate) stored: usize,
    pub(crate) unchanged: usize,
    pub(crate) secrets: Vec<String>,
    pub(crate) unreadable: Vec<String>,
    pub(crate) change: Option<ChangeId>,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum BringError {
    #[error("a file could not be read")]
    Read(#[from] io::Error),
    #[error("the database failed")]
    Database(#[from] rusqlite::Error),
}

pub(crate) fn is_note_name(path: &str) -> bool {
    let hidden = path
        .split('/')
        .any(|part| part.starts_with('.') || part == "__MACOSX");
    let ending = path
        .rsplit_once('.')
        .map(|(_, ending)| ending.to_lowercase());
    !hidden && matches!(ending.as_deref(), Some("md" | "markdown" | "txt"))
}

fn clean(path: &str) -> String {
    let parts: Vec<&str> = path
        .split(['/', '\\'])
        .filter(|part| !matches!(*part, "" | "." | ".."))
        .collect();
    composed(&parts.join("/"))
}

fn label(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

// One line per file, its text unchanged. The same file again changes nothing.
pub(crate) fn bring(
    memory: &Memory,
    viewer: &Viewer,
    notes: impl Iterator<Item = Entry>,
) -> Result<Brought, BringError> {
    memory.write(viewer, IMPORT, |writing| {
        let view = writing.view().clone();
        let before: HashMap<&str, LineId> = view
            .holding()
            .filter(|line| line.is_note())
            .map(|line| (line.subject.as_str(), line.id))
            .collect();
        let mut out = Brought::default();
        let mut taken = HashSet::new();
        for entry in notes {
            let (path, content) = entry?;
            let path = clean(&path);
            if !is_note_name(&path) || !taken.insert(path.clone()) || !view.may_write(&path) {
                continue;
            }
            let Some(Ok(body)) = content.map(String::from_utf8) else {
                out.unreadable.push(path);
                continue;
            };
            if secret_in(&format!("{path}\n{body}")).is_some() {
                out.secrets.push(path);
                continue;
            }
            let old = before.get(path.as_str()).and_then(|&id| view.get(id));
            if let Some(old) = old
                && writing.text(old)? == body
            {
                out.unchanged += 1;
                continue;
            }
            let note = NewLine {
                subject: &path,
                label: label(&path),
                text: &body,
                ..NewLine::default()
            };
            writing.bring(&note, old.map(|old| old.id))?;
            out.stored += 1;
        }
        out.change = writing.made();
        Ok(out)
    })
}

pub fn import(app: &App, path: &Path) -> anyhow::Result<()> {
    let person = people::owner(&app.db().read())?
        .context("nobody owns this memory yet; run `openmemory open` first")?;
    let viewer = Viewer {
        person,
        limits: None,
    };
    let brought = if path.is_dir() {
        let notes = folder(path).with_context(|| format!("read {}", path.display()))?;
        bring(app.memory(), &viewer, notes)?
    } else {
        let file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
        let mut archive = zip::ZipArchive::new(file)
            .with_context(|| format!("{} is not a folder or a zip file", path.display()))?;
        bring(app.memory(), &viewer, zipped(&mut archive))?
    };
    println!(
        "{} brought in, {} already here.",
        brought.stored, brought.unchanged
    );
    for path in &brought.secrets {
        println!("Left out because it holds a secret: {path}");
    }
    for path in &brought.unreadable {
        println!("Left out because it is not text or is too large: {path}");
    }
    Ok(())
}
