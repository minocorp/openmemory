use std::collections::{HashMap, HashSet};

use axum::response::Html;
use maud::{Html as Markup, html};

use crate::failure::Failure;
use crate::memory::{ENDED, Line, State, View};
use crate::told::{plural, title};
use crate::web::Screen;
use crate::web::home::by_subject;
use crate::web::long::fold;
use crate::web::page::{Frame, page};
use crate::web::pieces::{Marks, Row, cut, link, plain, reason};

const MOST: usize = 40;
const MOST_OVER: usize = 10;
const EXCERPT: usize = 180;
const QUERY: usize = 300;
const BEFORE: usize = 120;

// The part of a text around the first of these words that is in it.
fn excerpt(text: &str, query: &str) -> String {
    let found = query
        .split_whitespace()
        .find_map(|word| Marks::first(word, text))
        .unwrap_or(0);
    let before = text.get(..found).unwrap_or_default();
    let skip = before.chars().count().saturating_sub(60);
    let from: String = text.chars().skip(skip).take(EXCERPT).collect();
    let from = from.trim();
    // Begins with a whole word.
    let from = if skip == 0 {
        from
    } else {
        from.split_once(' ').map_or(from, |(_, rest)| rest)
    };
    from.to_owned()
}

// What a line says; a file without its marks.
fn words(screen: &Screen<'_>, line: &Line) -> rusqlite::Result<String> {
    let text = screen.app.memory().text(line)?;
    Ok(if line.is_note() { plain(&text) } else { text })
}

fn counted(found: &[&Line]) -> String {
    let files = found.iter().filter(|line| line.is_note()).count();
    match (found.len() - files, files) {
        (facts, 0) => plural(facts, "fact"),
        (0, files) => plural(files, "file"),
        (facts, files) => format!("{} and {}", plural(facts, "fact"), plural(files, "file")),
    }
}

// What held once and matches too, each named with its subject.
fn ended(view: &View, over: &[&Line], marks: &Marks) -> Markup {
    html! {
        dl {
            @for &line in over {
                @let mut row = Row::of(view, line, marks);
                ({
                    row.lead = format!("{} · {}", title(&line.subject), line.label);
                    row.actions = Markup::default();
                    row.show()
                })
            }
        }
    }
}

// What holds, why, and what it was before: the old value that was asked for, or else the last one.
fn row(
    screen: &Screen<'_>,
    line: &Line,
    asked: Option<&Line>,
    query: &str,
    marks: &Marks,
) -> Result<Markup, Failure> {
    let view = &screen.view;
    let mut row = Row::of(view, line, marks);
    let full = words(screen, line)?;
    let text;
    if line.is_note() {
        text = excerpt(&full, query);
        row.text = &text;
    }
    let mut before = view
        .ended(line)
        .find(|old| !line.is_note() && old.state == State::Over && old.text != line.text)
        .map(|old| {
            let (start, long) = cut(&old.text, BEFORE);
            (old, format!("{start}{}", if long { "…" } else { "" }))
        });
    if let Some(old) = asked {
        let said = words(screen, old)?;
        let shown = format!("{} {} {full}", line.subject, line.label);
        // A word that only the old value holds is why the line was found.
        let lost = query.split_whitespace().find(|word| {
            Marks::first(word, &said).is_some() && Marks::first(word, &shown).is_none()
        });
        if let Some(word) = lost {
            before = Some((old, excerpt(&said, word)));
        }
    }
    row.under = reason(line);
    row.history = html! {
        @if let Some((old, said)) = before {
            p.source {
                @if old.state == State::Wrong { "Saved wrong: " } @else { "Before: " }
                (marks.show(&said))
            }
        }
    };
    Ok(row.show())
}

pub(super) fn results(screen: &Screen<'_>, query: &str) -> Result<Html<String>, Failure> {
    let query = cut(query, QUERY).0;
    let view = &screen.view;
    let (mut now, mut past, mut seen) = (Vec::new(), Vec::new(), HashSet::new());
    for hit in screen.app.memory().search(view, query)? {
        if hit.cover < 0.3 {
            continue;
        }
        if hit.line.is_now() && hit.line.text != ENDED {
            if seen.insert(hit.line.id) {
                now.push(hit.line);
            }
        } else {
            past.push(hit.line);
        }
    }
    // A hit on an old value leads to what holds now.
    let mut before = HashMap::new();
    for &old in &past {
        for line in view.successors(old) {
            if line.text == ENDED {
                continue;
            }
            if old.is_past() {
                before.entry(line.id).or_insert(old);
            }
            if seen.insert(line.id) {
                now.push(line);
            }
        }
    }
    let found = now.len();
    let counted = counted(&now);
    now.truncate(MOST);
    let over: Vec<&Line> = past
        .into_iter()
        .filter(|line| line.text != ENDED && line.state == State::Over)
        .take(MOST_OVER)
        .collect();
    let marks = Marks::new(query);
    let row = |line: &Line| row(screen, line, before.get(&line.id).copied(), query, &marks);
    let groups = by_subject(&now);
    let content = html! {
        div.reference {
            h1.count[found > 0] {
                @if found > MOST { "The " (MOST) " closest" }
                @else if found > 0 { (counted) " about “" (query) "”" }
                @else if !over.is_empty() { "Nothing that is still true about “" (query) "”" }
                @else { "Nothing about “" (query) "”" }
            }
            @if found > MOST { p.dim { "Add a word to narrow it down." } }
            @if found == 0 && over.is_empty() {
                p.dim { "Try another word, or " a href="/all" { "see everything" } "." }
            }
            @for (subject, lines) in groups {
                section {
                    h2.head { a href=(link(subject)) { (marks.show(title(subject))) } }
                    dl { @for line in lines { (row(line)?) } }
                }
            }
            (fold(over.len(), "no longer true", found == 0, &ended(view, &over, &marks)))
        }
    };
    let frame = Frame {
        title: Some(query),
        query: Some(query),
        ..Frame::default()
    };
    Ok(page(frame, content))
}
