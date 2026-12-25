use std::collections::HashSet;

use axum::extract::{Query, State};
use axum::response::Html;
use maud::{Html as Markup, html};
use serde::Deserialize;

use crate::access::browsers::Visitor;
use crate::app::App;
use crate::failure::Failure;
use crate::memory::{ChangeId, ENDED, Line, LineId, ME, State as Holds};
use crate::told::{plural, title, value};
use crate::web::editor::{editor, erase_link, files, tools};
use crate::web::long::{Paged, fold};
use crate::web::page::{Frame, page};
use crate::web::pieces::{Marks, Row, change_link, cut, fate, label_of, link, reason, undo_button};
use crate::web::{Screen, screen};

const PER_PAGE: usize = 100;
const EARLIER: usize = 20;
const GONE: usize = 50;
const BEFORE: usize = 120;

#[derive(Debug, Default, Deserialize)]
pub(super) struct Asked {
    #[serde(default)]
    name: String,
    change: Option<i64>,
    #[serde(default)]
    page: usize,
    // Every earlier value, however many.
    #[serde(default)]
    all: bool,
    // The save that led here.
    saved: Option<i64>,
}

// What somebody typed into a form that was refused, and why it was.
pub(super) struct Refused<'a> {
    pub(super) problem: &'a str,
    // The line they were changing; without one they were adding a line.
    pub(super) change: Option<LineId>,
    pub(super) label: &'a str,
    pub(super) text: &'a str,
    pub(super) why: &'a str,
}

pub(super) async fn show(
    State(app): State<App>,
    visitor: Visitor,
    Query(asked): Query<Asked>,
) -> Result<Html<String>, Failure> {
    screen(app, visitor, move |screen| record(&screen, &asked, None)).await
}

// The same page with the same form open, and what kept it from being saved.
pub(super) fn refused(
    screen: &Screen<'_>,
    subject: &str,
    refused: &Refused<'_>,
) -> Result<Html<String>, Failure> {
    let asked = Asked {
        name: subject.to_owned(),
        change: refused.change.map(|id| id.0),
        ..Asked::default()
    };
    record(screen, &asked, Some(refused))
}

fn saved(screen: &Screen<'_>, change: ChangeId) -> Markup {
    html! {
        div.note role="status" {
            b { "Saved." }
            @if screen.view.may_turn(change) { (undo_button(change, "Undo", "what was just saved")) }
        }
    }
}

fn record(
    screen: &Screen<'_>,
    asked: &Asked,
    refused: Option<&Refused<'_>>,
) -> Result<Html<String>, Failure> {
    let subject = asked.name.as_str();
    let view = &screen.view;
    let lines: Vec<&Line> = view
        .lines()
        .filter(|line| line.subject == subject)
        .collect();
    let (notes, said): (Vec<&Line>, Vec<&Line>) =
        lines.iter().copied().partition(|line| line.is_note());
    let changing = asked.change.map(LineId);
    let mut current: Vec<&Line> = said
        .iter()
        .rev()
        .copied()
        .filter(|line| line.is_now() && line.text != ENDED)
        .collect();
    // An entry is looked up by its name; where work stopped comes first.
    current.sort_by_cached_key(|line| (!line.unfinished, line.label.to_lowercase()));
    let holding = current.len();
    let place = changing.and_then(|id| current.iter().position(|line| line.id == id));
    let wanted = place.map_or(asked.page, |place| place / PER_PAGE + 1);
    let paged = Paged::new(current.len(), PER_PAGE, wanted);
    current = paged.of(&current).to_vec();

    let mut placed = HashSet::new();
    let now = rows(screen, &current, asked, refused, &mut placed);
    let (gone, endings) = ended(screen, &said, asked, placed);
    let editing_an_ending = endings.iter().any(|line| Some(line.id) == changing);

    let content = html! {
        div.reference {
            h1 { (title(subject)) }
            @if subject == ME { p.dim { "Only you and your agents see this." } }
            @if holding == 0 && notes.is_empty() { p.dim { "Nothing holds here now." } }
            @if let Some(refused) = refused { div.note.problem role="alert" { (refused.problem) } }
            @if let Some(change) = asked.saved { (saved(screen, ChangeId(change))) }
            @if !now.is_empty() { dl.holds { @for row in &now { (row) } } }
            (paged.turns(&link(subject)))
            (fold(gone.0, "no longer true", holding == 0 || editing_an_ending, &gone.1))
            (files(screen, &notes)?)
            (tools(screen, subject, &said, !notes.is_empty(), holding, refused.filter(|refused| refused.change.is_none())))
        }
    };
    Ok(page(Frame::titled(title(subject)), content))
}

fn past(screen: &Screen<'_>, line: &Line) -> Markup {
    let marks = Marks::default();
    let mut row = Row::of(&screen.view, line, &marks);
    row.under = reason(line);
    row.actions = erase_link(screen, line);
    row.show()
}

fn most(asked: &Asked, most: usize) -> usize {
    if asked.all { usize::MAX } else { most }
}

// The lines that hold, each with what it said before.
fn rows(
    screen: &Screen<'_>,
    current: &[&Line],
    asked: &Asked,
    refused: Option<&Refused<'_>>,
    placed: &mut HashSet<LineId>,
) -> Vec<Markup> {
    let view = &screen.view;
    let marks = Marks::default();
    current
        .iter()
        .map(|&line| {
            let olds: Vec<&Line> = view
                .history(line)
                .into_iter()
                .map(|step| step.line)
                .filter(|old| old.text != ENDED && placed.insert(old.id))
                .collect();
            if asked.change == Some(line.id.0) {
                return editor(screen, line, refused);
            }
            let mut row = Row::of(view, line, &marks);
            row.under = reason(line);
            row.history = earlier(screen, line, &olds, asked);
            row.actions = change_link(line, None);
            row.show()
        })
        .collect()
}

// The last value that was true stands in view; the whole history opens from it.
fn earlier(screen: &Screen<'_>, line: &Line, olds: &[&Line], asked: &Asked) -> Markup {
    if olds.is_empty() {
        return Markup::default();
    }
    let view = &screen.view;
    let marks = Marks::default();
    let before = olds.iter().find(|old| old.state == Holds::Over);
    let shown = most(asked, EARLIER);
    html! {
        details.earlier open[asked.all] {
            summary {
                span.closed {
                    @if let Some(before) = before {
                        @let (start, long) = cut(value(before), BEFORE);
                        "Before: " (start) @if long { "…" }
                        @if olds.len() > 1 { " · " (olds.len() - 1) " more" }
                    } @else {
                        (plural(olds.len(), "earlier value")) ", saved wrong"
                    }
                }
                span.opened { "Earlier values" }
            }
            dl {
                @for &old in olds.iter().take(shown) {
                    @let mut row = Row::of(view, old, &marks);
                    ({
                        let until = fate(view, old).unwrap_or_default();
                        row.lead = if old.label == line.label {
                            until
                        } else {
                            format!("{}, {}", label_of(old), until.to_lowercase())
                        };
                        row.source = crate::told::told(view, old, "You");
                        row.under = reason(old);
                        row.actions = erase_link(screen, old);
                        row.show()
                    })
                }
            }
            @if olds.len() > shown { (all_link(&asked.name)) }
        }
    }
}

// Whatever ended without a successor, and lines ended from another subject, come after.
fn ended<'a>(
    screen: &'a Screen<'_>,
    said: &[&'a Line],
    asked: &Asked,
    mut placed: HashSet<LineId>,
) -> ((usize, Markup), Vec<&'a Line>) {
    let view = &screen.view;
    let subject = asked.name.as_str();
    let endings: Vec<&Line> = said
        .iter()
        .rev()
        .copied()
        .filter(|line| line.is_now() && line.text == ENDED)
        .collect();
    let mut gone: Vec<&Line> = endings
        .iter()
        .flat_map(|&line| view.history(line))
        .map(|step| step.line)
        .filter(|old| old.text != ENDED && placed.insert(old.id))
        .collect();
    let elsewhere = said
        .iter()
        .copied()
        .filter(|line| line.is_past() && line.text != ENDED);
    // What a line on another page of this subject ended belongs to that page.
    gone.extend(elsewhere.filter(|line| {
        !view
            .successors(line)
            .iter()
            .any(|later| later.subject == subject && later.text != ENDED)
            && placed.insert(line.id)
    }));
    gone.sort_by_key(|line| std::cmp::Reverse(line.id));
    let marks = Marks::default();
    let shown = most(asked, GONE);
    let markup = html! {
        dl {
            @for &line in endings.iter().take(shown) {
                @if asked.change == Some(line.id.0) { (editor(screen, line, None)) }
                @else { (Row::of(view, line, &marks).show()) }
            }
            @for &line in gone.iter().take(shown) { (past(screen, line)) }
        }
        @if gone.len() > shown || endings.len() > shown { (all_link(subject)) }
    };
    ((gone.len() + endings.len(), markup), endings)
}

fn all_link(subject: &str) -> Markup {
    html! { a href={ (link(subject)) "&all=true" } { "Show all earlier values" } }
}
