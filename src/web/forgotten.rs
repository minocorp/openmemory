use axum::extract::{Query, State};
use axum::response::Html;
use maud::html;
use serde::Deserialize;

use crate::access::browsers::Visitor;
use crate::app::App;
use crate::failure::Failure;
use crate::memory::{Event, Line, State as Holding, View};
use crate::told::{date, title, value};
use crate::web::long::Paged;
use crate::web::page::{Frame, page};
use crate::web::pieces::{cut, undo_button};
use crate::web::screen;

const PER_PAGE: usize = 50;
const SHOWN: usize = 10;

// The forgettings that can still be taken back.
fn forgettings(view: &View) -> Vec<Event<'_>> {
    let mut events = view.events();
    for event in &mut events {
        event.forgot.retain(|line| line.state == Holding::Removed);
    }
    events.retain(|event| !event.change.undone && !event.forgot.is_empty());
    events
}

pub(super) fn count(view: &View) -> usize {
    forgettings(view).len()
}

#[derive(Debug, Deserialize)]
pub(super) struct Asked {
    #[serde(default)]
    page: usize,
}

pub(super) async fn show(
    State(app): State<App>,
    visitor: Visitor,
    Query(asked): Query<Asked>,
) -> Result<Html<String>, Failure> {
    screen(app, visitor, move |screen| {
        let view = &screen.view;
        let events = forgettings(view);
        let paged = Paged::new(events.len(), PER_PAGE, asked.page);
        let content = html! {
            h1 { "Forgotten" }
            p.dim { "No agent sees these. They are deleted 30 days after they were forgotten." }
            @if events.is_empty() { p.empty { "Nothing is forgotten." } }
            ul.record {
                @for event in paged.of(&events) {
                    li.row {
                        div {
                            @for line in event.forgot.iter().take(SHOWN) {
                                @let (text, long) = cut(value(line), 160);
                                p {
                                    b { (title(&line.subject)) " · " (line.label) } " "
                                    @if !line.is_note() { (text) @if long { "…" } }
                                    @if line.person == view.person() {
                                        " " a.dim href={ "/erase?id=" (line.id) } aria-label={ "Erase " (line.label) } { "Erase" }
                                    }
                                }
                            }
                            @if event.forgot.len() > SHOWN { p.dim { "and " (event.forgot.len() - SHOWN) " more" } }
                            small { "Forgotten by " (event.change.agent) ", " (date(event.change.at)) }
                        }
                        @if view.may_turn(event.change.id) {
                            (undo_button(event.change.id, "Restore", &about(&event.forgot)))
                        }
                    }
                }
            }
            (paged.turns("/forgotten"))
        };
        Ok(page(Frame::titled("Forgotten"), content))
    })
    .await
}

// What a button brings back, for whoever hears it instead of seeing it.
fn about(lines: &[&Line]) -> String {
    let first = lines.first().map_or_else(String::new, |line| {
        format!("{} {}", title(&line.subject), line.label)
    });
    match lines.len() {
        0 | 1 => first,
        count => format!("{first} and {} more", count - 1),
    }
}
