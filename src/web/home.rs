use axum::extract::{Query, State};
use axum::response::Html;
use maud::{Html as Markup, html};
use serde::Deserialize;

use crate::access::browsers::Visitor;
use crate::app::App;
use crate::clock::Moment;
use crate::failure::Failure;
use crate::memory::{ChangeId, Line, ME, TEAM, WEB};
use crate::told::{ENDED, date, title};
use crate::web::news::News;
use crate::web::page::{Frame, page};
use crate::web::pieces::{
    brief, changed, cut, label_of, link, plural, some_then_more, undo_button,
};
use crate::web::{Screen, first, forgotten, screen, search};

const CHANGED: (usize, usize) = (8, 30);
const GROUPS: (usize, usize) = (10, 40);
const RULES: (usize, usize) = (5, 25);
const IN_GROUP: usize = 3;
const NEW_IN_GROUP: usize = 10;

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
    let rest = Rest::of(&screen, &news);
    let trash = forgotten::count(view);
    let content = html! {
        div.home {
            @if let Some(done) = done { (notice(&screen, done)) }
            h1 { (headline(&news)) }
            p.dim {
                @match since {
                    Some(at) => { "since your visit on " (date(at)) }
                    None => { "in the last 30 days" }
                }
                @if rest.total > 0 {
                    span.jump { " · " a href="#rest" { (rest.total) " unchanged" } }
                }
            }
            (changes(&screen, &news))
            (new(&screen, &news, !news.changed.is_empty()))
            (rest.show(&screen))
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
        parts.push(html! { a href="/forgotten" { (news.forgotten) " forgotten" } });
    }
    html! {
        @if parts.is_empty() { "Nothing new" }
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
    let whose = if change.agent == WEB {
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

fn changes(screen: &Screen<'_>, news: &News<'_>) -> Markup {
    let draw = |lines: &[&Line]| {
        html! {
            ul.changed {
                @for &line in lines { (changed(&screen.view, line, &undo_of(news, line))) }
            }
        }
    };
    html! {
        @if !news.changed.is_empty() {
            (some_then_more(&news.changed, CHANGED.0, CHANGED.1, draw, rest_of_changes))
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

// A note's text is on disk, and only its beginning is shown.
pub(super) fn line_brief(screen: &Screen<'_>, line: &Line, lead: &str, actions: &Markup) -> Markup {
    if !line.is_note() {
        return brief(&screen.view, line, lead, crate::told::value(line), actions);
    }
    let text = screen.app.memory().text(line).unwrap_or_default();
    let text = cut(&text, 300).0;
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c == '#' || c == '*')
        .filter(|word| !word.is_empty())
        .collect();
    brief(&screen.view, line, lead, &words.join(" "), actions)
}

fn new(screen: &Screen<'_>, news: &News<'_>, headed: bool) -> Markup {
    let groups = by_subject(&news.fresh);
    let draw = |groups: &[(&str, Vec<&Line>)]| {
        html! {
            @for (subject, lines) in groups {
                (group(&name(subject), &html! {
                    @for &line in lines.iter().take(NEW_IN_GROUP) {
                        (line_brief(screen, line, &label_of(line), &undo_of(news, line)))
                    }
                    @if lines.len() > NEW_IN_GROUP {
                        a.dim href=(link(subject)) { (lines.len() - NEW_IN_GROUP) " more" }
                    }
                }))
            }
        }
    };
    html! {
        @if !news.fresh.is_empty() || !news.brought.is_empty() {
            @if headed { h2 { "New" } }
            @for &(change, files) in news.brought.iter().take(5) {
                (group(&html! { b { "From files" } }, &html! {
                    div.brought {
                        span { (plural(files, "file")) " brought in, " (date(change.at)) }
                        @if screen.view.may_toggle(change.id) {
                            (undo_button(change.id, "Undo", "the files brought in"))
                        }
                    }
                }))
            }
            (some_then_more(&groups, GROUPS.0, GROUPS.1, draw, rest_of_changes))
        }
    }
}

// Everything that holds and is not news.
struct Rest<'a> {
    rules: Vec<&'a Line>,
    work: Vec<&'a Line>,
    facts: Vec<&'a Line>,
    files: Vec<&'a Line>,
    total: usize,
}

impl<'a> Rest<'a> {
    fn of(screen: &'a Screen<'_>, news: &News<'a>) -> Self {
        let mut rest = Self {
            rules: Vec::new(),
            work: Vec::new(),
            facts: Vec::new(),
            files: Vec::new(),
            total: 0,
        };
        let fresh: std::collections::HashSet<_> = news
            .changed
            .iter()
            .chain(&news.fresh)
            .map(|line| line.id)
            .chain(news.files.iter().copied())
            .collect();
        for line in screen.view.holding().rev() {
            if line.text == ENDED || fresh.contains(&line.id) {
                continue;
            }
            rest.total += 1;
            if line.is_note() {
                rest.files.push(line);
            } else if matches!(line.subject.as_str(), ME | TEAM) {
                rest.rules.push(line);
            } else if line.unfinished {
                rest.work.push(line);
            } else {
                rest.facts.push(line);
            }
        }
        rest
    }

    fn show(&self, screen: &Screen<'_>) -> Markup {
        let all = |more: usize| html! { p { a href="/all" { "Everything (" (more) " more)" } } };
        let short = |heading: &str, lines: &[&Line], with_subject: bool| {
            let draw = |lines: &[&Line]| {
                html! {
                    @for &line in lines {
                        @let lead = if with_subject {
                            format!("{} · {}", line.subject, line.label)
                        } else {
                            crate::told::capitalized(&line.label)
                        };
                        (line_brief(screen, line, &lead, &Markup::default()))
                    }
                }
            };
            html! {
                @if !lines.is_empty() {
                    (group(
                        &html! { b { (heading) } " " span.dim { (lines.len()) } },
                        &some_then_more(lines, RULES.0, RULES.1, draw, all),
                    ))
                }
            }
        };
        let known = |groups: &[(&str, Vec<&Line>)]| {
            html! {
                @for (subject, lines) in groups {
                    (group(&name(subject), &html! {
                        @for &line in lines.iter().take(IN_GROUP) {
                            (line_brief(screen, line, &label_of(line), &Markup::default()))
                        }
                        @if lines.len() > IN_GROUP {
                            a.dim href=(link(subject)) { (lines.len() - IN_GROUP) " more" }
                        }
                    }))
                }
            }
        };
        let groups = by_subject(&self.facts);
        let subjects = |more: usize| {
            html! { p { a href="/all" { "Everything (" (plural(more, "more subject")) ")" } } }
        };
        html! {
            @if self.total > 0 {
                h2 id="rest" { (self.total) " unchanged" }
                (short("How you want things done", &self.rules, false))
                (short("Unfinished", &self.work, true))
                (some_then_more(&groups, GROUPS.0, GROUPS.1, known, subjects))
                (files(screen, &self.files))
            }
        }
    }
}

fn files(screen: &Screen<'_>, files: &[&Line]) -> Markup {
    let shown = files.iter().take(IN_GROUP);
    html! {
        @if !files.is_empty() {
            (group(&html! { b { "From files" } " " span.dim { (files.len()) } }, &html! {
                @for &line in shown {
                    (line_brief(screen, line, &line.subject, &Markup::default()))
                }
                @if files.len() > IN_GROUP {
                    a.dim href="/all?files=true" { "All " (files.len()) " files" }
                }
            }))
        }
    }
}
