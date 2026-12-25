use std::collections::{HashMap, HashSet};

use axum::response::Html;
use maud::html;

use crate::failure::Failure;
use crate::memory::{ENDED, Line, State};
use crate::told::title;
use crate::web::Screen;
use crate::web::home::by_subject;
use crate::web::long::fold;
use crate::web::page::{Frame, page};
use crate::web::pieces::{Marks, Row, cut, link, plural};

const MOST: usize = 40;
const MOST_OVER: usize = 10;
const EXCERPT: usize = 180;
const QUERY: usize = 300;

// The part of a note around the first word asked for.
fn excerpt(text: &str, query: &str) -> String {
    let first = query.split_whitespace().next().unwrap_or_default();
    let found = Marks::first(first, text).unwrap_or(0);
    let before = text.get(..found).unwrap_or_default();
    let skip = before.chars().count().saturating_sub(60);
    let from: String = text.chars().skip(skip).take(EXCERPT).collect();
    from.split_whitespace().collect::<Vec<_>>().join(" ")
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
            if old.state == State::Over {
                before.entry(line.id).or_insert(old);
            }
            if seen.insert(line.id) {
                now.push(line);
            }
        }
    }
    let found = now.len();
    now.truncate(MOST);
    let over: Vec<&Line> = past
        .into_iter()
        .filter(|line| line.text != ENDED && line.state == State::Over)
        .take(MOST_OVER)
        .collect();
    let marks = Marks::new(query);
    let row = |line: &Line| -> Result<maud::Html, Failure> {
        let mut row = Row::of(line, &marks);
        let full = screen.app.memory().text(line)?;
        let text;
        if line.is_note() {
            text = excerpt(&full, query);
            row.text = &text;
        }
        if let Some(old) = before.get(&line.id) {
            let old = screen.app.memory().text(old)?;
            let shown = format!("{} {} {full}", line.subject, line.label);
            // A word that only the old value holds is why the line was found.
            let lost = query.split_whitespace().find(|word| {
                Marks::first(word, &old).is_some() && Marks::first(word, &shown).is_none()
            });
            if let Some(word) = lost {
                row.under = html! { p.dim { "Was: " (marks.show(&excerpt(&old, word))) } };
            }
        }
        Ok(row.show(view))
    };
    let groups = by_subject(&now);
    let content = html! {
        h1 {
            @if found > MOST { "The " (MOST) " closest" }
            @else if found > 0 { (plural(found, "fact")) " about “" (query) "”" }
            @else if !over.is_empty() { "Nothing that is still true about “" (query) "”" }
            @else { "Nothing about “" (query) "”" }
        }
        @if found > MOST { p.dim { "Add a word to narrow it down." } }
        @if found == 0 && over.is_empty() {
            p.dim { "Try another word, or " a href="/all" { "see everything" } "." }
        }
        @for (subject, lines) in groups {
            section {
                h2 { a href=(link(subject)) { (marks.show(title(subject))) } }
                ul { @for line in lines { (row(line)?) } }
            }
        }
        (fold(over.len(), "no longer true", found == 0, &html! {
            @for &line in &over {
                @let mut row = Row::of(line, &marks);
                ({
                    row.lead = format!("{} · {}", title(&line.subject), line.label);
                    row.actions = maud::Html::default();
                    row.show(view)
                })
            }
        }))
    };
    let frame = Frame {
        title: Some(query),
        query: Some(query),
        ..Frame::default()
    };
    Ok(page(frame, content))
}
