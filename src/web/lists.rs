// The rest of what home cuts short.
use axum::extract::{Query, State};
use axum::response::Html;
use maud::html;
use serde::Deserialize;

use crate::access::browsers::Visitor;
use crate::app::App;
use crate::clock::Moment;
use crate::failure::Failure;
use crate::memory::Line;
use crate::told::{ENDED, title, value};
use crate::web::changed::changed;
use crate::web::home::{by_subject, name, undo_of};
use crate::web::long::Paged;
use crate::web::news::News;
use crate::web::page::{Frame, page};
use crate::web::pieces::{Marks, Row, brief, cut, label_of, link};
use crate::web::screen;

const PER_PAGE: usize = 100;
const CHANGES_PER_PAGE: usize = 50;

#[derive(Debug, Deserialize)]
pub(super) struct Asked {
    #[serde(default)]
    files: bool,
    #[serde(default)]
    page: usize,
}

fn framed(title: &str, content: maud::Html) -> Html<String> {
    let frame = Frame {
        title: Some(title),
        query: Some(""),
        ..Frame::default()
    };
    page(frame, content)
}

// The first words of a file as one line, without its Markdown marks.
fn opening(text: &str) -> String {
    let words: Vec<&str> = cut(text, 300)
        .0
        .split(|c: char| c.is_whitespace() || c == '#' || c == '*')
        .filter(|word| !word.is_empty())
        .collect();
    cut(&words.join(" "), 160).0.to_owned()
}

pub(super) async fn all(
    State(app): State<App>,
    visitor: Visitor,
    Query(asked): Query<Asked>,
) -> Result<Html<String>, Failure> {
    screen(app, visitor, move |screen| {
        let mut lines: Vec<&Line> = screen
            .view
            .holding()
            .filter(|line| line.text != ENDED && line.is_note() == asked.files)
            .collect();
        lines.sort_by_cached_key(|line| {
            (title(&line.subject).to_lowercase(), std::cmp::Reverse(line.id))
        });
        let paged = Paged::new(lines.len(), PER_PAGE, asked.page);
        let shown = paged.of(&lines);
        let marks = Marks::default();
        let (heading, address) = if asked.files {
            ("From files", "/all?files=true")
        } else {
            ("Everything", "/all")
        };
        let content = html! {
            h1 { (heading) }
            p.dim { (lines.len()) @if asked.files { " from files" } @else { " true now" } }
            @if asked.files {
                ul.record {
                    @for &line in shown {
                        @let text = screen.app.memory().text(line)?;
                        li.row {
                            div {
                                p { b { a href=(link(&line.subject)) { (line.subject) } } " " (opening(&text)) }
                            }
                            div.by { span { (crate::told::told(&screen.view, line, "You")) } }
                        }
                    }
                }
            } @else {
                @for (subject, lines) in by_subject(shown) {
                    section {
                        h2 { a href=(link(subject)) { (title(subject)) } }
                        ul { @for line in lines { (Row::of(line, &marks).show(&screen.view)) } }
                    }
                }
            }
            (paged.turns(address))
        };
        Ok(framed(heading, content))
    })
    .await
}

pub(super) async fn changes(
    State(app): State<App>,
    visitor: Visitor,
    Query(asked): Query<Asked>,
) -> Result<Html<String>, Failure> {
    screen(app, visitor, move |screen| {
        let since = screen.app.memory().last_visit(screen.view.person())?;
        let news = News::since(&screen.view, since.unwrap_or_else(|| Moment::days_ago(30)));
        let lines: Vec<&Line> = news.changed.iter().chain(&news.fresh).copied().collect();
        let paged = Paged::new(lines.len(), CHANGES_PER_PAGE, asked.page);
        let (olds, fresh): (Vec<&Line>, Vec<&Line>) = paged
            .of(&lines)
            .iter()
            .partition(|line| news.changed.iter().any(|changed| changed.id == line.id));
        let content = html! {
            div.home {
                h1 { "Changed and new" }
                p.dim { (lines.len()) " since your last visit" }
                @if !olds.is_empty() {
                    ul.changed {
                        @for line in olds { (changed(&screen.view, line, &undo_of(&news, line))) }
                    }
                }
                @for line in fresh {
                    div.group {
                        div { (name(&line.subject)) }
                        div { (brief(&screen.view, line, &label_of(line), value(line), &undo_of(&news, line))) }
                    }
                }
                (paged.turns("/changes"))
            }
        };
        Ok(framed("Changes", content))
    })
    .await
}
