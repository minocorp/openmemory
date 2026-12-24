use axum::extract::{Form, State};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;

use crate::access::browsers::Visitor;
use crate::app::App;
use crate::failure::Failure;
use crate::memory::{
    Attached, ChangeId, Line, LineId, ME, NewLine, TEAM, WEB, Writing, composed, secret_in, spelled,
};
use crate::told::ENDED;
use crate::web::pieces::link;
use crate::web::{Screen, record, screen};

// What a person typed, as it is stored.
pub(super) fn typed(text: &str) -> String {
    composed(text.replace("\r\n", "\n").trim())
}

#[derive(Debug, Deserialize)]
pub(super) struct Undo {
    change: i64,
}

pub(super) async fn undo(
    State(app): State<App>,
    visitor: Visitor,
    Form(form): Form<Undo>,
) -> Result<Redirect, Failure> {
    let change = ChangeId(form.change);
    screen(app, visitor, move |screen| {
        let done = write(&screen, |writing| writing.toggle(change))?;
        if done {
            Ok(Redirect::to(&format!("/?done={change}")))
        } else {
            Err(Failure::NotFound)
        }
    })
    .await
}

// A change made on a page is a save like any other, and can be undone.
pub(super) fn write<T>(
    screen: &Screen<'_>,
    work: impl FnOnce(&mut Writing<'_>) -> rusqlite::Result<T>,
) -> rusqlite::Result<T> {
    screen.app.memory().write(&screen.viewer, WEB, work)
}

// The line a form was about, as long as it still holds.
fn standing(writing: &Writing<'_>, id: LineId) -> Option<Line> {
    writing
        .view()
        .get(id)
        .filter(|line| line.is_now() && !line.is_note())
        .cloned()
}

#[derive(Debug, Deserialize)]
pub(super) struct Fix {
    id: i64,
    text: String,
    #[serde(default)]
    why: String,
}

pub(super) async fn fix(
    State(app): State<App>,
    visitor: Visitor,
    Form(form): Form<Fix>,
) -> Result<Response, Failure> {
    screen(app, visitor, move |screen| {
        let id = LineId(form.id);
        let Some(line) = screen.view.get(id).filter(|line| line.is_now()) else {
            return Ok(Redirect::to("/").into_response());
        };
        let (text, why) = (typed(&form.text), typed(&form.why));
        if let Some(secret) = secret_in(&format!("{}: {text}\n{why}", line.label)) {
            let problem = format!("Not saved: this looks like {secret}.");
            return Ok(record::refused(&screen, &line.subject, &problem)?.into_response());
        }
        write(&screen, |writing| {
            let Some(old) = standing(writing, id) else {
                return Ok(());
            };
            if text.is_empty() || (text == old.text && why == old.why.as_deref().unwrap_or("")) {
                return Ok(());
            }
            let new = NewLine {
                subject: &old.subject,
                label: &old.label,
                text: &text,
                why: Some(&why),
                unfinished: old.unfinished,
                file: old.filename.is_some().then_some(Attached::From(&old)),
            };
            writing.add(&new, &[id]).map(drop)
        })?;
        Ok(Redirect::to(&link(&line.subject)).into_response())
    })
    .await
}

#[derive(Debug, Deserialize)]
pub(super) struct End {
    id: Option<i64>,
    subject: Option<String>,
}

pub(super) async fn end(
    State(app): State<App>,
    visitor: Visitor,
    Form(form): Form<End>,
) -> Result<Redirect, Failure> {
    screen(app, visitor, move |screen| {
        let subject = write(&screen, |writing| {
            let (subject, label, olds) = match (form.id, &form.subject) {
                (Some(id), _) => {
                    let Some(line) = standing(writing, LineId(id)) else {
                        return Ok(None);
                    };
                    (line.subject.clone(), line.label.clone(), vec![line.id])
                }
                (None, Some(subject)) => {
                    let olds = writing
                        .view()
                        .holding()
                        .filter(|line| &line.subject == subject)
                        .filter(|line| !line.is_note() && line.text != ENDED)
                        .map(|line| line.id)
                        .collect();
                    (subject.clone(), "all of it".to_owned(), olds)
                }
                (None, None) => return Ok(None),
            };
            if !olds.is_empty() {
                let ending = NewLine {
                    subject: &subject,
                    label: &label,
                    text: ENDED,
                    ..NewLine::default()
                };
                writing.add(&ending, &olds)?;
            }
            Ok(Some(subject))
        })?;
        Ok(Redirect::to(
            &subject.map_or_else(|| "/".to_owned(), |subject| link(&subject)),
        ))
    })
    .await
}

#[derive(Debug, Deserialize)]
pub(super) struct Rename {
    subject: String,
    to: String,
}

pub(super) async fn rename(
    State(app): State<App>,
    visitor: Visitor,
    Form(form): Form<Rename>,
) -> Result<Redirect, Failure> {
    screen(app, visitor, move |screen| {
        let from = form.subject;
        let to = typed(&form.to).replace('\n', " ");
        let to = to.trim_matches('/');
        if to.is_empty() || spelled(to) == ME || matches!(from.as_str(), ME | TEAM) {
            return Ok(Redirect::to(&link(&from)));
        }
        // A name that is there already, written another way, is that subject.
        let to = screen
            .view
            .lines()
            .find(|line| line.subject != from && spelled(&line.subject) == spelled(to))
            .map_or_else(|| to.to_owned(), |line| line.subject.clone());
        write(&screen, |writing| writing.rename(&from, &to))?;
        Ok(Redirect::to(&link(&to)))
    })
    .await
}
