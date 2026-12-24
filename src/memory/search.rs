use std::collections::HashSet;

use rusqlite::{Connection, params};

use crate::memory::line::{Line, LineId};
use crate::memory::view::View;
use crate::memory::words::{folder_name, grams, is_cjk, is_stop, near, words};

const MOST_WORDS: usize = 40;
const MOST_HITS: usize = 200;
const MOST_RANKED: i64 = 2000;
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
    let mine: HashSet<LineId> = view.lines().map(|line| line.id).collect();
    let mut known = None;
    let terms = asked(query)
        .into_iter()
        .map(|word| term(db, &word, &mine, &mut known))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut any: Vec<String> = terms
        .iter()
        .flat_map(|term| &term.parts)
        .filter(|(_, lines)| !lines.is_empty())
        .map(|(part, _)| quoted(part))
        .collect();
    any.sort();
    any.dedup();
    if any.is_empty() {
        return Ok(Vec::new());
    }
    let all: f64 = terms.iter().map(|term| term.weight).sum();
    let said: HashSet<String> = view
        .holding()
        .filter(|line| !line.is_note())
        .map(|line| folder_name(&line.subject))
        .collect();
    let mut hits: Vec<Hit<'a>> = ranked(db, &any.join(" OR "))?
        .into_iter()
        .filter(|(id, _)| mine.contains(id))
        .filter_map(|(id, rank)| {
            let got: f64 = terms
                .iter()
                .map(|term| term.weight * term.covered_by(id))
                .sum();
            let cover = got / all;
            let line = view.get(id)?;
            let weight = if !line.is_note() {
                SAID
            } else if said.contains(&folder_name(&line.subject)) {
                NOTE_ABOUT_SAID
            } else {
                NOTE
            };
            Some(Hit {
                line,
                cover,
                score: rank * (0.2 + cover * cover) * weight,
            })
        })
        .collect();
    hits.sort_by(|a, b| b.score.total_cmp(&a.score));
    hits.truncate(MOST_HITS);
    Ok(hits)
}

fn asked(query: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut asked: Vec<String> = words(query)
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
    mine: &HashSet<LineId>,
    known: &mut Option<Vec<String>>,
) -> rusqlite::Result<Term> {
    let cjk = is_cjk(word);
    let mut parts = found(db, grams(word), mine)?;
    let missing = parts.iter().all(|(_, lines)| lines.is_empty());
    if missing && !cjk && word.chars().count() > 3 {
        if known.is_none() {
            *known = Some(vocabulary(db)?);
        }
        let close: Vec<String> = known
            .iter()
            .flatten()
            .filter(|other| near(word, other))
            .take(WIDENED)
            .cloned()
            .collect();
        if !close.is_empty() {
            parts = found(db, close, mine)?;
        }
    }
    let weight = parts
        .iter()
        .filter(|(_, lines)| !lines.is_empty())
        .map(|(_, lines)| (1.0 + share(mine.len(), lines.len())).ln())
        .fold(0.3, f64::max);
    Ok(Term { cjk, weight, parts })
}

fn found(
    db: &Connection,
    parts: Vec<String>,
    mine: &HashSet<LineId>,
) -> rusqlite::Result<Vec<(String, HashSet<LineId>)>> {
    let mut query = db.prepare_cached("SELECT rowid FROM word WHERE word MATCH ?1")?;
    parts
        .into_iter()
        .map(|part| {
            let lines = query
                .query_map([quoted(&part)], |row| row.get(0))?
                .filter(|id| id.as_ref().is_ok_and(|id| mine.contains(id)) || id.is_err())
                .collect::<rusqlite::Result<_>>()?;
            Ok((part, lines))
        })
        .collect()
}

fn vocabulary(db: &Connection) -> rusqlite::Result<Vec<String>> {
    db.prepare_cached("SELECT term FROM vocabulary")?
        .query_map([], |row| row.get(0))?
        .collect()
}

fn ranked(db: &Connection, any: &str) -> rusqlite::Result<Vec<(LineId, f64)>> {
    db.prepare_cached(
        "SELECT rowid, -bm25(word, 3, 3, 1)
         FROM word
         WHERE word MATCH ?1
         ORDER BY bm25(word, 3, 3, 1)
         LIMIT ?2",
    )?
    .query_map(params![any, MOST_RANKED], |row| {
        Ok((row.get(0)?, row.get(1)?))
    })?
    .collect()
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
