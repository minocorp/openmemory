use axum::extract::{Query, State};
use axum::response::Html;
use maud::{Html as Markup, html};
use serde::Deserialize;

use crate::access::browsers::Visitor;
use crate::app::App;
use crate::clock::Moment;
use crate::copies;
use crate::failure::Failure;
use crate::memory::{ChangeId, Line, Turn, WEB};
use crate::told::{capitalized, date, title, told, value};
use crate::web::changed::changed;
use crate::web::long::some_then_more;
use crate::web::news::News;
use crate::web::page::{Frame, page};
use crate::web::pieces::{cut, fact, label_of, link, plural, turn_button, undo_button};
use crate::web::rest::Rest;
use crate::web::{Screen, first, forgotten, screen, search};

const CHANGED: (usize, usize) = (8, 30);
const NEW: (usize, usize) = (5, 30);
const NAMED: usize = 3;

#[derive(Debug, Deserialize)]
pub(super) struct Asked {
    q: Option<String>,
    done: Option<i64>,
}

pub(super) async fn front(
    State(app): State<App>,
    visitor: Visitor,
    Query(asked): Query<Asked>,
) -> Result<Html<String>, Failure> {
    screen(app, visitor, move |screen| {
        match asked.q.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
            Some(query) => search::results(&screen, query),
            None => home(screen, asked.done.map(ChangeId)),
        }
    })
    .await
}

fn home(mut screen: Screen<'_>, done: Option<ChangeId>) -> Result<Html<String>, Failure> {
    let since = screen.app.memory().visit(screen.view.person())?;
    screen.view = screen.app.memory().view(&screen.viewer)?;
    let view = &screen.view;
    let news = News::since(view, since.unwrap_or_else(|| Moment::days_ago(30)));
    if !news.events && view.lines().next().is_none() {
        return first::first(&screen);
    }
    // A first visit has nothing to compare with, so it opens with what is known.
    let news_shown: Vec<&Line> = match since {
        Some(_) => news.changed.iter().chain(&news.fresh).copied().collect(),
        None => Vec::new(),
    };
    let rest = Rest::of(&screen, &news_shown);
    let trash = forgotten::count(view);
    let content = html! {
        div.home {
            @if let Some(warning) = copies::warning(screen.app.config()) {
                div.note role="alert" { (warning) }
            }
            @if let Some(done) = done { (notice(&screen, done)) }
            @if let Some(since) = since {
                h1 { (headline(&news)) }
                p.dim {
                    "since your visit on " (date(since))
                    @if rest.total > 0 {
                        span.jump { " · " a href="#rest" { (rest.total) " unchanged" } }
                    }
                }
                (different(&screen, &news))
                (rest.show(&screen, &news))
            } @else {
                h1 { "What your agents know" }
                p.dim { (opening(&rest, &news)) }
                (rest.in_full(&screen, &news))
            }
        }
    };
    let footer = html! {
        a href="/import" { "Bring notes" }
        a href="/export" download { "Download everything" }
        @if trash > 0 && news.forgotten == 0 {
            a href="/forgotten" { "Forgotten (" (trash) ")" }
        }
    };
    let frame = Frame {
        query: Some(""),
        footer: Some(footer),
        ..Frame::default()
    };
    Ok(page(frame, content))
}

fn headline(news: &News<'_>) -> Markup {
    let files: usize = news.brought.iter().map(|(_, files)| files).sum();
    let mut parts = Vec::new();
    if !news.changed.is_empty() {
        parts.push(html! { (news.changed.len()) " changed" });
    }
    if !news.fresh.is_empty() {
        parts.push(html! { (news.fresh.len()) " new" });
    }
    if files > 0 {
        parts.push(html! { (plural(files, "file")) " brought in" });
    }
    if news.forgotten > 0 {
        parts.push(forgot(news.forgotten));
    }
    if parts.is_empty() {
        return html! { "Nothing new" };
    }
    joined(parts)
}

// What a first visit is told before the lines themselves.
fn opening(rest: &Rest<'_>, news: &News<'_>) -> Markup {
    let mut parts = Vec::new();
    if rest.total > 0 {
        parts.push(html! { (rest.counted()) });
    }
    if news.forgotten > 0 {
        parts.push(forgot(news.forgotten));
    }
    if !news.changed.is_empty() || !news.fresh.is_empty() {
        parts.push(html! { a href="/changes" { "Recent changes" } });
    }
    joined(parts)
}

fn forgot(count: usize) -> Markup {
    html! { a href="/forgotten" { (count) " forgotten" } }
}

fn joined(parts: Vec<Markup>) -> Markup {
    html! {
        @for (place, part) in parts.into_iter().enumerate() {
            @if place > 0 { " · " }
            (part)
        }
    }
}

fn notice(screen: &Screen<'_>, done: ChangeId) -> Markup {
    let view = &screen.view;
    let events = view.events();
    let Some(event) = events.iter().find(|event| event.change.id == done) else {
        return Markup::default();
    };
    let change = event.change;
    let (notes, gone): (Vec<&&Line>, Vec<&&Line>) = event
        .added
        .iter()
        .filter(|line| line.forgotten_by.is_none())
        .partition(|line| line.is_note());
    let whose = if &*change.agent == WEB {
        "Your change".to_owned()
    } else {
        format!("The save by {}", change.agent)
    };
    html! {
        div.note role="status" {
            span {
                b { @if change.undone { "Undone." } @else { "Put back." } }
                " " (whose) " from " (date(change.at))
                @if change.undone {
                    " is out of memory. Everything else stays."
                    @for line in gone.iter().take(NAMED) {
                        br;
                        (title(&line.subject)) " · " (capitalized(&line.label)) ": " (cut(value(line), 80).0)
                    }
                    @if gone.len() > NAMED { br; "and " (gone.len() - NAMED) " more" }
                    @if !notes.is_empty() { br; (plural(notes.len(), "file")) " brought in" }
                } @else { " is in memory again." }
            }
            @if view.may_turn(done) {
                @if change.undone {
                    (turn_button(done, "Put it back", &whose, Turn::Standing))
                } @else {
                    (undo_button(done, "Undo", &whose))
                }
            }
        }
    }
}

pub(super) fn undo_of(news: &News<'_>, line: &Line) -> Markup {
    html! {
        @if let Some(label) = news.undo(line) {
            (undo_button(line.change, &label, &format!("{} {}", title(&line.subject), line.label)))
        }
    }
}

// What replaced something stands apart from what was only added.
fn different(screen: &Screen<'_>, news: &News<'_>) -> Markup {
    let changes = |lines: &[&Line]| changed_rows(screen, news, lines);
    let added = |lines: &[&Line]| new_rows(screen, news, lines);
    html! {
        @if !news.changed.is_empty() {
            div.changed {
                (some_then_more(&news.changed, CHANGED.0, CHANGED.1, changes, rest_of_changes))
            }
        }
        @if !news.fresh.is_empty() || !news.brought.is_empty() {
            h2.added { "New" }
            (some_then_more(&news.fresh, NEW.0, NEW.1, added, rest_of_changes))
            (brought(screen, news))
        }
    }
}

pub(super) fn changed_rows(screen: &Screen<'_>, news: &News<'_>, lines: &[&Line]) -> Markup {
    html! {
        ul {
            @for &line in lines { (changed(&screen.view, line, &undo_of(news, line))) }
        }
    }
}

pub(super) fn new_rows(screen: &Screen<'_>, news: &News<'_>, lines: &[&Line]) -> Markup {
    html! {
        div.fresh {
            @for &line in lines {
                @let source = told(&screen.view, line, "You");
                (fact(&screen.view, line, &named(line), &source, false, &undo_of(news, line)))
            }
        }
    }
}

// The subject of a line, which opens it, and its label.
fn named(line: &Line) -> Markup {
    html! { (name(&line.subject)) " " span.label { (label_of(line)) } }
}

pub(super) fn brought(screen: &Screen<'_>, news: &News<'_>) -> Markup {
    html! {
        div.fresh {
            @for &(change, files) in news.brought.iter().take(5) {
                div.fact {
                    div.head {
                        div.lead { b { "From files" } }
                        div.by {
                            span { (date(change.at)) }
                            @if screen.view.may_turn(change.id) {
                                (undo_button(change.id, "Undo", "the files brought in"))
                            }
                        }
                    }
                    div.body { p { (plural(files, "file")) " brought in" } }
                }
            }
        }
    }
}

fn rest_of_changes(more: usize) -> Markup {
    html! { p { a href="/changes" { "All changes (" (more) " more)" } } }
}

pub(super) fn by_subject<'a>(lines: &[&'a Line]) -> Vec<(&'a str, Vec<&'a Line>)> {
    let mut groups: Vec<(&str, Vec<&Line>)> = Vec::new();
    let mut places = std::collections::HashMap::new();
    for &line in lines {
        let place = *places.entry(line.subject.as_str()).or_insert_with(|| {
            groups.push((&line.subject, Vec::new()));
            groups.len() - 1
        });
        if let Some(group) = groups.get_mut(place) {
            group.1.push(line);
        }
    }
    groups
}

pub(super) fn group(heading: &Markup, inner: &Markup) -> Markup {
    html! { div.group { div { (heading) } div { (inner) } } }
}

pub(super) fn name(subject: &str) -> Markup {
    html! { a.name href=(link(subject)) { (title(subject)) } }
}
