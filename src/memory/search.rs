use std::collections::HashSet;

use rusqlite::Connection;

use crate::memory::line::{Line, LineId};
use crate::memory::view::View;
use crate::memory::words::{clipped, folder_name, grams, is_cjk, is_stop, near, words};

const MOST_WORDS: usize = 40;
const MOST_HITS: usize = 200;
const MOST_RANKED: usize = 2000;
// Every part of a word is a look into the index: a pasted page must not become thousands.
const MOST_PARTS: usize = 200;
const WIDENED: usize = 4;
// What somebody said outranks what was brought in from a file.
const SAID: f64 = 1.0;
const NOTE_ABOUT_SAID: f64 = 0.5;
const NOTE: f64 = 0.1;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Hit<'a> {
    pub(crate) line: &'a Line,
    // How much of the question the line covers, from 0 to 1.
    pub(crate) cover: f64,
    pub(crate) score: f64,
}

struct Term {
    cjk: bool,
    weight: f64,
    parts: Vec<(String, HashSet<LineId>)>,
}

impl Term {
    fn covered_by(&self, line: LineId) -> f64 {
        let hit = self
            .parts
            .iter()
            .filter(|(_, lines)| lines.contains(&line))
            .count();
        if self.cjk {
            share(hit, self.parts.len())
        } else if hit > 0 {
            1.0
        } else {
            0.0
        }
    }
}

pub(super) fn search<'a>(
    db: &Connection,
    view: &'a View,
    query: &str,
) -> rusqlite::Result<Vec<Hit<'a>>> {
    let visible: HashSet<LineId> = view.lines().map(|line| line.id).collect();
    let mut vocabulary = None;
    let mut room = MOST_PARTS;
    let mut terms = Vec::new();
    for word in asked(query) {
        let mut parts = grams(&word);
        parts.truncate(room);
        room -= parts.len();
        if !parts.is_empty() {
            terms.push(term(db, &word, parts, &visible, &mut vocabulary)?);
        }
    }
    let mut either: Vec<String> = terms
        .iter()
        .flat_map(|term| &term.parts)
        .filter(|(_, lines)| !lines.is_empty())
        .map(|(part, _)| quoted(part))
        .collect();
    either.sort();
    either.dedup();
    if either.is_empty() {
        return Ok(Vec::new());
    }
    let all: f64 = terms.iter().map(|term| term.weight).sum();
    let spoken_of: HashSet<String> = view
        .holding()
        .filter(|line| !line.is_note())
        .map(|line| folder_name(&line.subject))
        .collect();
    // The rank counts words in all lines, and so would tell what stands in those of others.
    let alone = !view.hides_lines();
    let mut hits: Vec<Hit<'a>> = ranked(db, &either.join(" OR "), &visible)?
        .into_iter()
        .filter_map(|(id, rank)| {
            let got: f64 = terms
                .iter()
                .map(|term| term.weight * term.covered_by(id))
                .sum();
            let cover = got / all;
            let line = view.get(id)?;
            let weight = if !line.is_note() {
                SAID
            } else if spoken_of.contains(&folder_name(&line.subject)) {
                NOTE_ABOUT_SAID
            } else {
                NOTE
            };
            Some(Hit {
                line,
                cover,
                score: if alone { rank } else { got } * (0.2 + cover * cover) * weight,
            })
        })
        .collect();
    // Of two that match as well the newer one comes first.
    hits.sort_by(|a, b| (b.score.total_cmp(&a.score)).then(b.line.id.cmp(&a.line.id)));
    hits.truncate(MOST_HITS);
    Ok(hits)
}

fn asked(query: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut asked: Vec<String> = words(&clipped(query))
        .into_iter()
        .filter(|word| seen.insert(word.clone()))
        .collect();
    if asked.iter().any(|word| !is_stop(word)) {
        asked.retain(|word| !is_stop(word));
    }
    asked.truncate(MOST_WORDS);
    asked
}

fn term(
    db: &Connection,
    word: &str,
    parts: Vec<String>,
    visible: &HashSet<LineId>,
    vocabulary: &mut Option<Vec<String>>,
) -> rusqlite::Result<Term> {
    let cjk = is_cjk(word);
    let mut parts = lines_with(db, parts, visible)?;
    let missing = parts.iter().all(|(_, lines)| lines.is_empty());
    if missing && !cjk && word.chars().count() > 3 {
        if vocabulary.is_none() {
            *vocabulary = Some(indexed_words(db)?);
        }
        let close = vocabulary
            .iter()
            .flatten()
            .filter(|other| near(word, other))
            .cloned()
            .collect();
        // Words of lines that this viewer may not see must not take a place, or they could be guessed.
        let mut close = lines_with(db, close, visible)?;
        close.retain(|(_, lines)| !lines.is_empty());
        close.truncate(WIDENED);
        if !close.is_empty() {
            parts = close;
        }
    }
    let weight = parts
        .iter()
        .filter(|(_, lines)| !lines.is_empty())
        .map(|(_, lines)| (1.0 + share(visible.len(), lines.len())).ln())
        .fold(0.3, f64::max);
    Ok(Term { cjk, weight, parts })
}

fn lines_with(
    db: &Connection,
    parts: Vec<String>,
    visible: &HashSet<LineId>,
) -> rusqlite::Result<Vec<(String, HashSet<LineId>)>> {
    let mut query = db.prepare_cached("SELECT rowid FROM word WHERE word MATCH ?1")?;
    parts
        .into_iter()
        .map(|part| {
            let lines = query
                .query_map([quoted(&part)], |row| row.get(0))?
                .filter(|id| id.as_ref().is_ok_and(|id| visible.contains(id)) || id.is_err())
                .collect::<rusqlite::Result<_>>()?;
            Ok((part, lines))
        })
        .collect()
}

fn indexed_words(db: &Connection) -> rusqlite::Result<Vec<String>> {
    db.prepare_cached("SELECT term FROM vocabulary")?
        .query_map([], |row| row.get(0))?
        .collect()
}

fn ranked(
    db: &Connection,
    either: &str,
    visible: &HashSet<LineId>,
) -> rusqlite::Result<Vec<(LineId, f64)>> {
    let mut query = db.prepare_cached(
        "SELECT rowid, -bm25(word, 3, 3, 1)
         FROM word
         WHERE word MATCH ?1
         ORDER BY bm25(word, 3, 3, 1)",
    )?;
    let mut rows = query.query([either])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let id = row.get(0)?;
        if visible.contains(&id) {
            out.push((id, row.get(1)?));
        }
        if out.len() == MOST_RANKED {
            break;
        }
    }
    Ok(out)
}

fn quoted(part: &str) -> String {
    format!("\"{part}\"")
}

#[expect(
    clippy::cast_precision_loss,
    reason = "counts of lines are far below 2^52"
)]
fn share(part: usize, whole: usize) -> f64 {
    part as f64 / whole.max(1) as f64
}
