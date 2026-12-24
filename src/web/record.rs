use std::collections::HashSet;

use axum::extract::{Query, State};
use axum::response::Html;
use maud::{Html as Markup, html};
use serde::Deserialize;

use crate::access::browsers::Visitor;
use crate::app::App;
use crate::copies::KEPT_DAYS;
use crate::failure::Failure;
use crate::memory::{Line, LineId, ME, State as Holding, TEAM};
use crate::told::{ENDED, date, title};
use crate::web::page::{Frame, page};
use crate::web::pieces::{Marks, Paged, Row, change_link, cut, file_link, fold, link, reason};
use crate::web::{Screen, screen};

const PER_PAGE: usize = 100;
const EARLIER: usize = 20;
const GONE: usize = 50;
const NOTE_SHOWN: usize = 20_000;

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
}

pub(super) async fn show(
    State(app): State<App>,
    visitor: Visitor,
    Query(asked): Query<Asked>,
) -> Result<Html<String>, Failure> {
    screen(app, visitor, move |screen| record(&screen, &asked, None)).await
}

// The same page, with what kept a save from happening.
pub(super) fn refused(
    screen: &Screen<'_>,
    subject: &str,
    problem: &str,
) -> Result<Html<String>, Failure> {
    let asked = Asked {
        name: subject.to_owned(),
        ..Asked::default()
    };
    record(screen, &asked, Some(problem))
}

fn record(
    screen: &Screen<'_>,
    asked: &Asked,
    problem: Option<&str>,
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
    let holding = current.len();
    let place = changing.and_then(|id| current.iter().position(|line| line.id == id));
    let wanted = place.map_or(asked.page, |place| place / PER_PAGE + 1);
    let paged = Paged::new(current.len(), PER_PAGE, wanted);
    current = paged.of(&current).to_vec();

    let mut placed = HashSet::new();
    let now = rows(screen, &current, asked, &mut placed);
    let (gone, endings) = ended(screen, &said, asked, placed);
    let editing_an_ending = endings.iter().any(|line| Some(line.id) == changing);

    let content = html! {
        h1 { (title(subject)) }
        p.dim {
            @if subject == ME { "Only you and your agents see this. " }
            @if holding > 0 { (holding) " true now" }
            @else if notes.is_empty() { "Nothing holds here now." }
            @else { "From a file." }
        }
        @if let Some(problem) = problem { div.note.problem role="alert" { (problem) } }
        ul.record { @for row in &now { (row) } }
        (paged.turns(&link(subject)))
        (fold(gone.0, "no longer true", holding == 0 || editing_an_ending, &gone.1))
        (files(screen, &notes)?)
        (tools(screen, subject, &said, !notes.is_empty(), holding, problem.is_some()))
    };
    let frame = Frame {
        title: Some(title(subject)),
        query: Some(""),
        ..Frame::default()
    };
    Ok(page(frame, content))
}

fn past(screen: &Screen<'_>, line: &Line) -> Markup {
    let marks = Marks::default();
    let mut row = Row::of(line, &marks);
    row.under = reason(line);
    row.actions = erase_link(screen, line);
    row.show(&screen.view)
}

fn most(asked: &Asked, most: usize) -> usize {
    if asked.all { usize::MAX } else { most }
}

// The lines that hold, each with what it said before.
fn rows(
    screen: &Screen<'_>,
    current: &[&Line],
    asked: &Asked,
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
                return editor(screen, line);
            }
            let mut row = Row::of(line, &marks);
            let what = if olds.len() == 1 {
                "earlier value"
            } else {
                "earlier values"
            };
            let shown = most(asked, EARLIER);
            let earlier = html! {
                @for &old in olds.iter().take(shown) { (past(screen, old)) }
                @if olds.len() > shown { li.row { (all_link(&asked.name)) } }
            };
            row.under = html! { (reason(line)) (fold(olds.len(), what, asked.all, &earlier)) };
            row.actions = change_link(line, Some("button"));
            row.show(view)
        })
        .collect()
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
        .filter(|line| line.state == Holding::Over && line.text != ENDED);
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
        @for &line in endings.iter().take(shown) {
            @if asked.change == Some(line.id.0) { (editor(screen, line)) }
            @else { (Row::of(line, &marks).show(view)) }
        }
        @for &line in gone.iter().take(shown) { (past(screen, line)) }
        @if gone.len() > shown || endings.len() > shown { li.row { (all_link(subject)) } }
    };
    ((gone.len() + endings.len(), markup), endings)
}

fn all_link(subject: &str) -> Markup {
    html! { a href={ (link(subject)) "&all=true" } { "Show all earlier values" } }
}

fn erase_link(screen: &Screen<'_>, line: &Line) -> Markup {
    html! {
        @if line.person == screen.view.person() {
            a href={ "/erase?id=" (line.id) } aria-label={ "Erase " (line.label) } { "Erase" }
        }
    }
}

fn editor(screen: &Screen<'_>, line: &Line) -> Markup {
    let own = line.person == screen.view.person();
    let gone = crate::clock::Moment::now()
        .plus(jiff::SignedDuration::from_hours(24 * KEPT_DAYS))
        .full_date();
    html! {
        li {
            div.editor id={ "l" (line.id) } {
                b { (crate::told::capitalized(&line.label)) }
                form method="post" action="/fix" {
                    input type="hidden" name="id" value=(line.id);
                    label { "What is true" textarea name="text" required autofocus { "\n" (line.text) } }
                    label { "Why" textarea name="why" { "\n" (line.why.as_deref().unwrap_or_default()) } }
                    div.choice {
                        span { button.primary { "Save correction" } }
                        small { "It was saved wrong." }
                    }
                }
                div.choice {
                    form method="post" action="/end" {
                        input type="hidden" name="id" value=(line.id);
                        button { "No longer true" }
                    }
                    small { "It was right until now. It stays in the history." }
                }
                @if own {
                    div.choice {
                        span { a.button.danger href={ "/erase?id=" (line.id) } { "Erase for good" } }
                        small { "It should never have been kept. The last backup holding it is gone on " (gone) "." }
                    }
                }
                div.choice { span { a.button href=(link(&line.subject)) { "Cancel" } } }
            }
        }
    }
}

// Each file as it is now, and behind one tap the versions it had before.
fn files(screen: &Screen<'_>, notes: &[&Line]) -> Result<Markup, Failure> {
    let (now, before): (Vec<&Line>, Vec<&Line>) =
        notes.iter().copied().partition(|line| line.is_now());
    let shown = if now.is_empty() { &before } else { &now };
    let mut out = Vec::new();
    for &line in shown {
        let text = screen.app.memory().text(line)?;
        let (start, long) = cut(&text, NOTE_SHOWN);
        out.push(html! {
            section {
                h2 { "From a file, brought in " (date(line.at)) }
                pre { "\n" (start) @if long { "…" } }
                div.line {
                    a.button href={ "/file?id=" (line.id) } download {
                        @if long { "Open the whole file" } @else { "Open the file" }
                    }
                    a.button.danger href={ "/erase?id=" (line.id) } { "Erase" }
                }
            }
        });
    }
    let older = if now.is_empty() { &[][..] } else { &before[..] };
    Ok(html! {
        @for section in &out { (section) }
        (fold(older.len(), if older.len() == 1 { "earlier version of the file" } else { "earlier versions of the file" }, false, &html! {
            @for &line in older {
                li.row {
                    div { p { a href={ "/file?id=" (line.id) } download { "Brought in " (date(line.at)) } } (file_link(line)) }
                    div.by { (erase_link(screen, line)) }
                }
            }
        }))
    })
}

fn tools(
    screen: &Screen<'_>,
    subject: &str,
    said: &[&Line],
    noted: bool,
    holding: usize,
    open: bool,
) -> Markup {
    let renames = !matches!(subject, ME | TEAM) && !noted && !said.is_empty();
    let own = screen
        .view
        .said()
        .any(|line| line.subject == subject && line.person == screen.view.person());
    html! {
        div.tools {
            details open[open] {
                summary { "Add a line or a file" }
                form.add method="post" action="/add" enctype="multipart/form-data" {
                    input type="hidden" name="subject" value=(subject);
                    label { "What it is about" input name="label" placeholder="contract"; }
                    label { "What is true" textarea name="text" placeholder="Signed on 3 March, runs for a year" {} }
                    label { "A file to keep with it" input type="file" name="file"; }
                    button.primary { "Add" }
                }
            }
            @if renames {
                details {
                    summary { "Rename" }
                    form.line method="post" action="/rename" {
                        input type="hidden" name="subject" value=(subject);
                        input name="to" value=(subject) aria-label="New name" required;
                        button { "Rename" }
                    }
                }
            }
            @if holding > 1 {
                details {
                    summary { "None of this is true any more" }
                    form.line method="post" action="/end" {
                        input type="hidden" name="subject" value=(subject);
                        button { "No longer true: all " (holding) " lines" }
                    }
                }
            }
            @if own {
                details {
                    summary { "Erase everything here" }
                    div.line {
                        @let name: String = url::form_urlencoded::byte_serialize(subject.as_bytes()).collect();
                        a.button.danger href={ "/erase?subject=" (name) } { "Erase…" }
                    }
                }
            }
        }
    }
}
