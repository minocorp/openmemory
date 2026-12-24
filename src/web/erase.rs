use axum::extract::{Form, Query, State};
use axum::response::{Html, IntoResponse, Redirect, Response};
use jiff::SignedDuration;
use maud::html;
use serde::Deserialize;

use crate::access::browsers::Visitor;
use crate::app::App;
use crate::clock::Moment;
use crate::copies::KEPT_DAYS;
use crate::failure::Failure;
use crate::memory::{LineId, View, WEB};
use crate::told::title;
use crate::web::page::{Frame, page};
use crate::web::pieces::{link, plural};
use crate::web::screen;

// One line with its history, or all of one's own lines on a subject.
#[derive(Debug, Deserialize)]
pub(super) struct Asked {
    id: Option<i64>,
    subject: Option<String>,
}

struct Doomed {
    subject: String,
    name: String,
    lines: Vec<LineId>,
    others: usize,
}

fn doomed(view: &View, asked: &Asked) -> Option<Doomed> {
    let me = view.person();
    if let Some(subject) = &asked.subject {
        let (own, others): (Vec<_>, Vec<_>) = view
            .said()
            .filter(|line| &line.subject == subject)
            .partition(|line| line.person == me);
        return (!own.is_empty()).then(|| Doomed {
            subject: subject.clone(),
            name: format!("Everything you said about {}", title(subject)),
            lines: own.iter().map(|line| line.id).collect(),
            others: others.len(),
        });
    }
    let line = view.get(LineId(asked.id?))?;
    (line.person == me).then(|| Doomed {
        subject: line.subject.clone(),
        name: format!("{} · {}", title(&line.subject), line.label),
        lines: view
            .whole(line, |line| line.person == me)
            .iter()
            .map(|line| line.id)
            .collect(),
        others: 0,
    })
}

fn framed(content: maud::Html) -> Html<String> {
    let frame = Frame {
        title: Some("Erase"),
        query: Some(""),
        ..Frame::default()
    };
    page(frame, content)
}

pub(super) async fn ask(
    State(app): State<App>,
    visitor: Visitor,
    Query(asked): Query<Asked>,
) -> Result<Response, Failure> {
    screen(app, visitor, move |screen| {
        let Some(doomed) = doomed(&screen.view, &asked) else {
            return Ok(Redirect::to("/").into_response());
        };
        let count = doomed.lines.len();
        let content = html! {
            div.first {
                h1 { "Erase for good?" }
                p {
                    b { (doomed.name) } ": " (plural(count, "line")) ", older values included, "
                    @if count == 1 { "leaves" } @else { "leave" }
                    " memory, search and history. This cannot be undone."
                    @if doomed.others > 0 {
                        " " (plural(doomed.others, "line")) " said by others "
                        @if doomed.others == 1 { "stays." } @else { "stay." }
                    }
                }
                div.line {
                    form method="post" action="/erase" {
                        @if let Some(id) = asked.id {
                            input type="hidden" name="id" value=(id);
                        } @else {
                            input type="hidden" name="subject" value=(doomed.subject);
                        }
                        button.danger { "Erase" }
                    }
                    a.button href=(link(&doomed.subject)) { "Keep it" }
                }
            }
        };
        Ok(framed(content).into_response())
    })
    .await
}

pub(super) async fn erase(
    State(app): State<App>,
    visitor: Visitor,
    Form(asked): Form<Asked>,
) -> Result<Response, Failure> {
    screen(app, visitor, move |screen| {
        let gone = screen.app.memory().write(&screen.viewer, WEB, |writing| {
            let Some(doomed) = doomed(writing.view(), &asked) else {
                return Ok::<_, rusqlite::Error>(None);
            };
            writing.erase(&doomed.lines)?;
            Ok(Some(doomed.name))
        })?;
        let Some(name) = gone else {
            return Ok(Redirect::to("/").into_response());
        };
        let last = Moment::now()
            .plus(SignedDuration::from_hours(24 * KEPT_DAYS))
            .full_date();
        let content = html! {
            div.first {
                h1 { "Erased" }
                p {
                    (name) " is gone from memory, search and history today and from the backups on "
                    (last) ", but conversations your agents have already had still hold it."
                }
                a.button href="/" { "Back to the memory" }
            }
        };
        Ok(framed(content).into_response())
    })
    .await
}
