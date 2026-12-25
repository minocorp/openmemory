use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::io::{self, Seek, Write};
use std::path::Path;

use anyhow::Context;
use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{DateTime, ZipWriter};

use crate::access::people;
use crate::app::App;
use crate::bring::{FACTS, Fact, Facts};
use crate::clock::Moment;
use crate::memory::{ENDED, Line, Memory, State, View};
use crate::told::{capitalized, told, value};

const NAME_BYTES: usize = 200;

#[derive(Debug, thiserror::Error)]
pub(crate) enum LeaveError {
    #[error("the zip file could not be written")]
    Write(#[from] io::Error),
    #[error("the zip file could not be written")]
    Zip(#[from] ZipError),
    #[error("the database failed")]
    Database(#[from] rusqlite::Error),
}

#[derive(Default)]
struct Names(HashSet<String>);

impl Names {
    // A path that every system can write, and that no other entry has.
    fn free(&mut self, wanted: &str) -> String {
        let parts: Vec<String> = wanted
            .split('/')
            .filter(|part| !part.is_empty())
            .map(safe)
            .collect();
        let path = parts.join("/");
        let dot = path
            .rfind('.')
            .filter(|&dot| !path.get(dot..).unwrap_or_default().contains('/'))
            .unwrap_or(path.len());
        let (stem, ending) = path.split_at_checked(dot).unwrap_or((&path, ""));
        let mut name = path.clone();
        let mut number = 1;
        while !self.0.insert(name.to_lowercase()) {
            number += 1;
            name = format!("{stem} {number}{ending}");
        }
        name
    }
}

fn safe(part: &str) -> String {
    if matches!(part, "." | "..") {
        return "-".to_owned();
    }
    // A long name is cut before its ending.
    let dot = part.rfind('.').filter(|dot| part.len() - dot <= 10);
    let (stem, ending) = part.split_at(dot.unwrap_or(part.len()));
    let mut out = String::new();
    for c in stem.chars() {
        if out.len() + c.len_utf8() + ending.len() > NAME_BYTES {
            break;
        }
        let odd = c.is_control() || "\\:*?\"<>|".contains(c);
        out.push(if odd { '-' } else { c });
    }
    out + ending
}

fn bullet(view: &View, line: &Line) -> String {
    let state = if line.unfinished { " (unfinished)" } else { "" };
    let mut out = format!("- **{}**{state}: {}", line.label, value(line));
    if let Some(why) = &line.why {
        let _ = write!(out, " (why: {why})");
    }
    if let Some(filename) = &line.filename {
        let _ = write!(out, " [file: {filename}]");
    }
    let who = capitalized(view.name_of(line.person));
    let _ = write!(out, " · {}", told(view, line, &who));
    out
}

fn markdown(view: &View, subject: &str, lines: &[&Line]) -> String {
    let under = |state| {
        let lines: Vec<String> = lines
            .iter()
            .filter(|line| line.state == state)
            .map(|line| bullet(view, line))
            .collect();
        lines.join("\n")
    };
    let mut out = format!("# {subject}\n\n{}\n", under(State::Now));
    for (heading, state) in [
        ("No longer true", State::Over),
        ("Saved wrong and corrected", State::Wrong),
    ] {
        let past = under(state);
        if !past.is_empty() {
            let _ = write!(out, "\n## {heading}\n\n{past}\n");
        }
    }
    out
}

// A file is as old as what it holds.
fn dated(at: Option<Moment>) -> SimpleFileOptions {
    let options = SimpleFileOptions::default();
    let date = at.and_then(|at| {
        let at = at.local();
        DateTime::from_date_and_time(
            u16::try_from(at.year()).ok()?,
            at.month().unsigned_abs(),
            at.day().unsigned_abs(),
            at.hour().unsigned_abs(),
            at.minute().unsigned_abs(),
            at.second().unsigned_abs(),
        )
        .ok()
    });
    date.map_or(options, |date| options.last_modified_time(date))
}

// One Markdown file for each subject, notes unchanged under their paths, kept files beside them.
pub(crate) fn write_zip<W: Write + Seek>(
    memory: &Memory,
    view: &View,
    zip: &mut ZipWriter<W>,
) -> Result<(), LeaveError> {
    let mut names = Names::default();
    for line in view.holding().filter(|line| line.is_note()) {
        zip.start_file(names.free(&line.subject), dated(Some(line.at)))?;
        zip.write_all(memory.text(line)?.as_bytes())?;
    }
    let mut subjects: BTreeMap<&str, Vec<&Line>> = BTreeMap::new();
    for line in view.lines().filter(|line| !line.is_note()) {
        subjects.entry(&line.subject).or_default().push(line);
    }
    let mut facts = Facts::default();
    for (subject, lines) in &subjects {
        let newest = lines.iter().map(|line| line.at).max();
        let name = names.free(&format!("{subject}.md"));
        zip.start_file(&*name, dated(newest))?;
        zip.write_all(markdown(view, subject, lines).as_bytes())?;
        for line in lines {
            if let Some(filename) = &line.filename {
                let path = format!("files/{subject}/{}", filename.replace('/', "-"));
                zip.start_file(names.free(&path), dated(Some(line.at)))?;
                memory.copy_file(line.id, zip)?;
            }
        }
        let holding = lines
            .iter()
            .filter(|line| line.is_now() && line.text != ENDED);
        let (kept, alone): (Vec<&&Line>, Vec<&&Line>) =
            holding.partition(|line| line.filename.is_some());
        facts
            .facts
            .extend(alone.into_iter().map(|line| Fact::of(view, line)));
        // A line with a file of its own is only on the page.
        if kept.is_empty() {
            facts.pages.insert(name);
        }
    }
    zip.start_file(FACTS, dated(Some(Moment::now())))?;
    serde_json::to_writer(zip, &facts).map_err(io::Error::from)?;
    Ok(())
}

pub fn export(app: &App, path: &Path) -> anyhow::Result<()> {
    let view = app
        .memory()
        .view(&people::owner_viewer(&app.db().read())?)?;
    let file =
        std::fs::File::create_new(path).with_context(|| format!("create {}", path.display()))?;
    let mut zip = ZipWriter::new(file);
    write_zip(app.memory(), &view, &mut zip)?;
    zip.finish()?.sync_all()?;
    println!("Everything is in {}", path.display());
    Ok(())
}
