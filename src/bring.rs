mod facts;
mod sources;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::Path;

use anyhow::Context;

use crate::access::people;
use crate::app::App;
use crate::memory::{
    ChangeId, IMPORT, LineId, Memory, NewLine, PATH, Viewer, one_line, secret_in, shortened,
};
use crate::told::plural;

pub(crate) use facts::{FACTS, Fact, Facts};
pub(crate) use sources::{Spool, folder, zipped};

pub(crate) const NOTE_BYTES: u64 = 5 * 1024 * 1024;
// A small zip file can unpack into more than the disk holds.
const IMPORT_BYTES: u64 = 500 * 1024 * 1024;
const IMPORT_FILES: usize = 50_000;
pub(crate) const TOO_MUCH: &str =
    "an import takes at most 500 MB unpacked and 50,000 files, so nothing was brought in";
const PRIVATE_FILE: &str = "me.md";

// The content of one file, or nothing if it is too large to be a note.
pub(crate) type Entry = io::Result<(String, Option<Vec<u8>>)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Reason {
    Secret,
    NotText,
    Private,
}

impl Reason {
    pub(crate) fn why(self) -> &'static str {
        match self {
            Self::Secret => "a secret inside",
            Self::NotText => "not text, or larger than 5 MB",
            Self::Private => "private lines of a memory, and notes are shared",
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Brought {
    pub(crate) facts: usize,
    pub(crate) files: usize,
    pub(crate) unchanged: usize,
    pub(crate) left_out: BTreeMap<Reason, Vec<String>>,
    pub(crate) change: Option<ChangeId>,
}

impl Brought {
    pub(crate) fn counted(&self) -> String {
        let files = plural(self.files, "file");
        match self.facts {
            0 => files,
            facts if self.files == 0 => plural(facts, "fact"),
            facts => format!("{} and {files}", plural(facts, "fact")),
        }
    }

    fn leave(&mut self, path: String, reason: Reason) {
        self.left_out.entry(reason).or_default().push(path);
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum BringError {
    #[error("a file could not be read")]
    Read(#[from] io::Error),
    #[error("the database failed")]
    Database(#[from] rusqlite::Error),
    #[error("{TOO_MUCH}")]
    TooMuch,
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

fn clean_path(path: &str) -> String {
    let parts: Vec<&str> = path
        .split(['/', '\\'])
        .filter(|part| !matches!(*part, "" | "." | ".."))
        .collect();
    one_line(&parts.join("/"))
}

fn label(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

// One line per file, its text unchanged. The same file or fact again changes nothing.
pub(crate) fn bring(
    memory: &Memory,
    viewer: &Viewer,
    facts: &Facts,
    notes: impl Iterator<Item = Entry>,
) -> Result<Brought, BringError> {
    memory.write(viewer, IMPORT, |writing| {
        let view = writing.view().clone();
        // Also one that was forgotten, or restoring it would bring back a second version.
        let before: HashMap<&str, LineId> = view
            .said()
            .filter(|line| line.is_note() && !line.is_past())
            .map(|line| (line.subject.as_str(), line.id))
            .collect();
        let mut out = Brought::default();
        facts.bring(writing, &view, &mut out)?;
        let mut taken = HashSet::new();
        let (mut files, mut bytes) = (0, 0);
        for entry in notes {
            let (path, content) = entry?;
            files += 1;
            bytes += content
                .as_ref()
                .map_or(NOTE_BYTES, |content| content.len() as u64);
            if files > IMPORT_FILES || bytes > IMPORT_BYTES {
                return Err(BringError::TooMuch);
            }
            let whole = clean_path(&path);
            let path = shortened(whole.clone(), PATH);
            let known = facts.pages.contains(&path) || !taken.insert(path.clone());
            if known || !is_note_name(&whole) || !view.may_write(&path) {
                continue;
            }
            // What "Download everything" writes for the lines on "me".
            if path == PRIVATE_FILE {
                out.leave(path, Reason::Private);
                continue;
            }
            let Some(Ok(body)) = content.map(String::from_utf8) else {
                out.leave(path, Reason::NotText);
                continue;
            };
            if secret_in(&format!("{path}\n{body}")).is_some() {
                out.leave(path, Reason::Secret);
                continue;
            }
            let old = before.get(path.as_str()).and_then(|&id| view.get(id));
            if let Some(old) = old.filter(|old| old.is_now())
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
            writing.add_without_refresh(&note, old.map(|old| old.id))?;
            out.files += 1;
        }
        out.change = writing.made();
        Ok(out)
    })
}

pub fn import(app: &App, path: &Path) -> anyhow::Result<()> {
    let viewer = people::owner_viewer(&app.db().read())?;
    let brought = if path.is_dir() {
        let notes = folder(path).with_context(|| format!("read {}", path.display()))?;
        bring(app.memory(), &viewer, &Facts::default(), notes)?
    } else {
        let file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
        let mut archive = zip::ZipArchive::new(file)
            .with_context(|| format!("{} is not a folder or a zip file", path.display()))?;
        let facts = Facts::within(&mut archive);
        bring(app.memory(), &viewer, &facts, zipped(&mut archive))?
    };
    println!(
        "{} brought in, {} already here.",
        brought.counted(),
        brought.unchanged
    );
    for (reason, paths) in &brought.left_out {
        for path in paths {
            println!("Left out ({}): {path}", reason.why());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn imported(app: &App, count: usize, size: usize) -> Result<Brought, BringError> {
        let owner = people::owner_viewer(&app.db().read()).unwrap();
        let entries = (0..count).map(move |_| Ok(("a.md".to_owned(), Some(vec![b'a'; size]))));
        bring(app.memory(), &owner, &Facts::default(), entries)
    }

    #[test]
    fn an_import_takes_only_so_many_files_and_bytes() {
        let folder = tempfile::tempdir().unwrap();
        let app = App::open(Config::in_folder(folder.path()).unwrap()).unwrap();
        app.db().write(|tx| people::first_owner(tx, "Kim")).unwrap();
        for (count, size) in [(IMPORT_FILES + 1, 1), (101, 5 * 1024 * 1024)] {
            let refused = imported(&app, count, size);
            assert!(matches!(refused, Err(BringError::TooMuch)), "{count}");
        }
        assert_eq!(imported(&app, 1, 1).unwrap().files, 1);
    }
}
