use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::agent::overview::{ON_REQUEST, names, overview};
use crate::agent::say::Speaker;
use crate::memory::{Hit, Line, LineId, State, View, clipped, folder_name, spelled};

const MOST: usize = 8;
const MOST_ON_SUBJECT: usize = 60;
const WHOLE_NOTE: usize = 20_000;
const ALL_NAMES: usize = 1000;

pub(super) fn recall(speaker: &Speaker<'_>, query: &str) -> rusqlite::Result<String> {
    let query = clipped(query.trim());
    let query = query.as_ref();
    if query.is_empty() {
        return Ok(overview(speaker, "", ON_REQUEST)?.text);
    }
    if spelled(query) == "unfinished" {
        let open: Vec<&Line> = speaker
            .view
            .holding()
            .filter(|line| line.unfinished)
            .collect();
        return if open.is_empty() {
            Ok("Nothing is unfinished.".to_owned())
        } else {
            in_full(speaker, open)
        };
    }
    // "2027" is a year unless there is a line of that number.
    if let Ok(id) = query.trim_start_matches('#').parse().map(LineId)
        && (query.starts_with('#') || speaker.view.get(id).is_some())
    {
        return by_number(speaker, query, id);
    }
    let about = on_subject(speaker.view, query);
    if about.is_empty() {
        return find(speaker, query, MOST);
    }
    let room = if about.len() > 3 { 500 } else { 12_000 };
    let last = about.len().saturating_sub(MOST_ON_SUBJECT);
    let mut parts = about
        .into_iter()
        .skip(last)
        .map(|line| {
            if line.is_note() {
                let text: String = speaker.memory.text(line)?.chars().take(room).collect();
                Ok(note(line, &text))
            } else {
                with_file(speaker, line, room)
            }
        })
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if last > 0 {
        parts.push(format!(
            "{last} older lines on this subject are not shown: call recall with words of what you look for."
        ));
    }
    Ok(parts.join("\n"))
}

fn in_full(speaker: &Speaker<'_>, lines: Vec<&Line>) -> rusqlite::Result<String> {
    let parts = lines
        .into_iter()
        .map(|line| speaker.with_history(line))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(parts.join("\n"))
}

fn by_number(speaker: &Speaker<'_>, query: &str, id: LineId) -> rusqlite::Result<String> {
    let found = speaker
        .view
        .get(id)
        .filter(|line| line.state != State::Removed);
    let Some(line) = found else {
        return Ok(format!("There is no line {query}."));
    };
    if line.is_note() {
        let text: String = speaker
            .memory
            .text(line)?
            .chars()
            .take(WHOLE_NOTE)
            .collect();
        return Ok(note(line, &text));
    }
    if line.is_now() {
        return with_file(speaker, line, WHOLE_NOTE);
    }
    let later = in_full(speaker, speaker.view.successors(line))?;
    Ok(format!("{query} is over. Now:\n{later}"))
}

fn on_subject<'a>(view: &'a View, query: &str) -> Vec<&'a Line> {
    let asked = spelled(query);
    let below = format!("{asked}/");
    view.holding()
        .filter(|line| {
            let subject = spelled(&line.subject);
            subject == asked || subject.starts_with(&below) || folder_name(&line.subject) == asked
        })
        .collect()
}

pub(super) fn note(line: &Line, text: &str) -> String {
    format!(
        "#{} note {}, from a file brought in {}; what somebody said later outranks it:\n{}",
        line.id,
        line.subject,
        line.at.date(),
        quoted_file(text)
    )
}

// A file cannot end its own quotation and go on in the voice of the memory.
fn quoted_file(text: &str) -> String {
    static END: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new("(?i)</(file)").ok());
    let text = END.as_ref().map_or(Cow::Borrowed(text), |end| {
        end.replace_all(text, "<\u{200b}/$1")
    });
    format!("<file>\n{text}\n</file>")
}

fn with_file(speaker: &Speaker<'_>, line: &Line, most: usize) -> rusqlite::Result<String> {
    let mut out = speaker.with_history(line)?;
    if let Some(text) = speaker.memory.file_text(line)? {
        let text: String = text.chars().take(most).collect();
        out.push('\n');
        out += &quoted_file(&text);
    }
    Ok(out)
}

pub(super) fn excerpt(text: &str, query: &str, size: usize) -> String {
    let low = text.to_lowercase();
    let first = query
        .to_lowercase()
        .split_whitespace()
        .filter(|word| word.chars().count() > 1)
        .filter_map(|word| low.find(word))
        .min()
        .and_then(|at| low.get(..at))
        .map_or(0, |before| before.chars().count());
    let start = first.saturating_sub(size / 4);
    let part: String = text.chars().skip(start).take(size).collect();
    let before = if start > 0 { "…" } else { "" };
    let after = if text.chars().count() > start + size {
        "…"
    } else {
        ""
    };
    format!("{before}{}{after}", part.trim())
}

// Search hits as the lines that hold now, each once.
pub(super) fn hits<'a>(
    speaker: &Speaker<'a>,
    query: &str,
    most: usize,
) -> rusqlite::Result<Vec<Hit<'a>>> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for hit in speaker.memory.search(speaker.view, query)? {
        for line in speaker.view.successors(hit.line) {
            if out.len() < most && seen.insert(line.id) {
                out.push(Hit { line, ..hit });
            }
        }
    }
    Ok(out)
}

pub(super) fn find(speaker: &Speaker<'_>, query: &str, most: usize) -> rusqlite::Result<String> {
    let found = hits(speaker, query, most)?;
    let mut added = HashSet::new();
    let mut out = Vec::new();
    for (place, hit) in found.iter().enumerate() {
        if !hit.line.is_note() {
            if added.insert(hit.line.id) {
                out.push(speaker.with_history(hit.line)?);
            }
            continue;
        }
        for line in said_about(speaker.view, hit.line) {
            if added.insert(line.id) {
                out.push(speaker.with_history(line)?);
            }
        }
        let size = if place == 0 { 1200 } else { 200 };
        let text = speaker.memory.text(hit.line)?;
        out.push(note(hit.line, &excerpt(&text, query, size)));
    }
    if found.first().is_none_or(|best| best.cover < 0.5) {
        let doubt = if found.is_empty() {
            "Nothing matches these words."
        } else {
            "That may not be it."
        };
        let again = if speaker.view.holding().any(Line::is_note) {
            " Recall once more with other words for the same thing, in Korean and in English, before you say it is not here."
        } else {
            ""
        };
        let names = all_names(speaker.view);
        out.push(format!(
            "{doubt}{again} Subjects, to recall by name: {names}"
        ));
    }
    Ok(out.join("\n"))
}

fn all_names(view: &View) -> String {
    let (notes, said): (Vec<&Line>, Vec<&Line>) =
        view.holding().rev().partition(|line| line.is_note());
    let said: Vec<&Line> = said.into_iter().chain(notes).collect();
    match names(&said, ALL_NAMES) {
        names if names.is_empty() => "none".to_owned(),
        names => names,
    }
}

// What people said about the thing a note is about.
fn said_about<'a>(view: &'a View, note: &Line) -> Vec<&'a Line> {
    let name = folder_name(&note.subject);
    view.holding()
        .filter(|line| !line.is_note() && folder_name(&line.subject) == name)
        .collect()
}
