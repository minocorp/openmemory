use axum::extract::{Query, State};
use axum::response::Html;
use maud::{Html as Markup, html};
use serde::Deserialize;

use crate::access::browsers::Visitor;
use crate::app::App;
use crate::clock::Moment;
use crate::failure::Failure;
use crate::memory::{ChangeId, Line, WEB};
use crate::told::{date, title, value};
use crate::web::changed::changed;
use crate::web::long::some_then_more;
use crate::web::news::News;
use crate::web::page::{Frame, page};
use crate::web::pieces::{
    LONG_BRIEF, by, change_link, cut, file_link, label_of, link, plural, undo_button,
};
use crate::web::rest::Rest;
use crate::web::{Screen, first, forgotten, screen, search};

const CHANGED: (usize, usize) = (8, 30);
const NEW: (usize, usize) = (5, 30);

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
    // On a first visit everything is new, so only what replaced something is told apart.
    let added: &[&Line] = if since.is_some() { &news.fresh } else { &[] };
    let rest = Rest::of(&screen, &news, added);
    let trash = forgotten::count(view);
    let headline = headline(&news, added.len());
    let quiet = headline.is_none() && since.is_none();
    let content = html! {
        div.home {
            @if let Some(done) = done { (notice(&screen, done)) }
            h1 {
                @match &headline {
                    Some(headline) => { (headline) }
                    None if quiet => { "What your agents know" }
                    None => { "Nothing new" }
                }
            }
            @if !quiet {
                p.dim {
                    @match since {
                        Some(at) => { "since your visit on " (date(at)) }
                        None => { "in the last 30 days" }
                    }
                    @if rest.total > 0 {
                        span.jump {
                            " · " a href="#rest" {
                                (rest.total) @if since.is_some() { " unchanged" } @else { " more" }
                            }
                        }
                    }
                }
            }
            (different(&screen, &news, added))
            (rest.show(&screen, &news, since.is_some(), quiet))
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

fn headline(news: &News<'_>, added: usize) -> Option<Markup> {
    let files: usize = news.brought.iter().map(|(_, files)| files).sum();
    let mut parts = Vec::new();
    if !news.changed.is_empty() {
        parts.push(html! { (news.changed.len()) " changed" });
    }
    if added > 0 {
        parts.push(html! { (added) " new" });
    }
    if files > 0 {
        parts.push(html! { (plural(files, "file")) " brought in" });
    }
    if news.forgotten > 0 {
        parts.push(html! { a href="/forgotten" { (news.forgotten) " forgotten" } });
    }
    (!parts.is_empty()).then(|| {
        html! {
            @for (place, part) in parts.into_iter().enumerate() {
                @if place > 0 { " · " }
                (part)
            }
        }
    })
}

fn notice(screen: &Screen<'_>, done: ChangeId) -> Markup {
    let view = &screen.view;
    let events = view.events();
    let Some(event) = events.iter().find(|event| event.change.id == done) else {
        return Markup::default();
    };
    let change = event.change;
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
                @if change.undone { " is out of memory. Everything else stays." }
                @else { " is in memory again." }
            }
            @if view.may_toggle(done) {
                (undo_button(done, if change.undone { "Put it back" } else { "Undo" }, &whose))
            }
        }
    }
}

pub(super) fn undo_of(news: &News<'_>, line: &Line) -> Markup {
    html! {
        @if let Some(label) = news.undo(line.change) {
            (undo_button(line.change, &label, &format!("{} {}", title(&line.subject), line.label)))
        }
    }
}

// Everything that is not as it was: what replaced something, what was added, and files.
fn different(screen: &Screen<'_>, news: &News<'_>, added: &[&Line]) -> Markup {
    let replaced = |lines: &[&Line]| {
        html! {
            ul {
                @for &line in lines { (changed(&screen.view, line, &undo_of(news, line))) }
            }
        }
    };
    let new = |lines: &[&Line]| {
        html! {
            ul {
                @for &line in lines { (fresh(screen, news, line)) }
            }
        }
    };
    html! {
        @if !news.changed.is_empty() || !added.is_empty() || !news.brought.is_empty() {
            div.changed {
                @if !news.changed.is_empty() {
                    (some_then_more(&news.changed, CHANGED.0, CHANGED.1, replaced, rest_of_changes))
                }
                @if !added.is_empty() {
                    (some_then_more(added, NEW.0, NEW.1, new, rest_of_changes))
                }
                @if !news.brought.is_empty() {
                    ul {
                        @for &(change, files) in news.brought.iter().take(5) {
                            li.change.added {
                                div { b { "From files" } }
                                p.old { "New" }
                                div.now {
                                    p { (plural(files, "file")) " brought in" }
                                    div.by {
                                        span { (date(change.at)) }
                                        @if screen.view.may_toggle(change.id) {
                                            (undo_button(change.id, "Undo", "the files brought in"))
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn fresh(screen: &Screen<'_>, news: &News<'_>, line: &Line) -> Markup {
    let (start, long) = cut(value(line), LONG_BRIEF);
    let actions = html! { (undo_of(news, line)) (change_link(line, None)) };
    html! {
        li.change.added {
            div {
                (name(&line.subject))
                div.dim { (label_of(line)) span.tag { " · new" } }
            }
            p.old { "New" }
            div.now {
                p { (start) @if long { "… " a href={ (link(&line.subject)) "#l" (line.id) } { "Read all" } } }
                (file_link(line))
                (by(&screen.view, line, &actions))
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
