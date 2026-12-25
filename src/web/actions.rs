use axum::extract::{Form, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;

use crate::access::browsers::Visitor;
use crate::app::App;
use crate::failure::Failure;
use crate::memory::{
    Attached, ChangeId, ENDED, Line, LineId, ME, NewLine, TEAM, Turn, WEB, Writing, composed,
    one_line, reserved, secret_in, spelled,
};
use crate::told::title;
use crate::web::pieces::link;
use crate::web::record::Refused;
use crate::web::unsaved::{signed_out, unsaved};
use crate::web::{Screen, record, screen};

// What a person typed, as it is stored.
pub(super) fn typed(text: &str) -> String {
    composed(text.replace("\r\n", "\n").trim())
}

#[derive(Debug, Deserialize)]
pub(super) struct Undo {
    change: i64,
    // Sent by "Put it back". A second press of either asks for the same again.
    back: Option<String>,
}

pub(super) async fn undo(
    State(app): State<App>,
    visitor: Visitor,
    Form(form): Form<Undo>,
) -> Result<Redirect, Failure> {
    let change = ChangeId(form.change);
    let to = if form.back.is_some() {
        Turn::Standing
    } else {
        Turn::Undone
    };
    screen(app, visitor, move |screen| {
        let done = write(&screen, |writing| writing.turn(change, to))?;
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

// The page of a subject, which says there that something was saved.
pub(super) fn saved_at(subject: &str, change: Option<ChangeId>) -> String {
    let page = link(subject);
    change.map_or_else(|| page.clone(), |change| format!("{page}&saved={change}"))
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
    // Sent by "Save change": what stood there was right until now.
    changed: Option<String>,
}

pub(super) async fn fix(
    State(app): State<App>,
    visitor: Option<Visitor>,
    Form(form): Form<Fix>,
) -> Result<Response, Failure> {
    let (text, why) = (typed(&form.text), typed(&form.why));
    let Some(visitor) = visitor else {
        return Ok(signed_out(&[&text, &why]));
    };
    screen(app, visitor, move |screen| {
        let id = LineId(form.id);
        let Some(line) = screen.view.get(id) else {
            let problem = "The line you were correcting is gone.";
            let home = ("/", "Open the memory");
            let page = unsaved(problem, &[&text, &why], home);
            return Ok((StatusCode::NOT_FOUND, page).into_response());
        };
        if let Some(secret) = secret_in(&format!("{}: {text}\n{why}", line.label)) {
            let problem = format!("Not saved: this looks like {secret}.");
            let refused = Refused {
                problem: &problem,
                change: Some(id),
                label: &line.label,
                text: &text,
                why: &why,
            };
            return Ok(record::refused(&screen, &line.subject, &refused)?.into_response());
        }
        let (still_there, change) = write(&screen, |writing| {
            let Some(old) = standing(writing, id) else {
                // The same form sent twice has done its work the first time.
                let now = writing.view().successors(line);
                return Ok((now.iter().any(|line| line.text == text), None));
            };
            if text.is_empty() || (text == old.text && why == old.why.as_deref().unwrap_or("")) {
                return Ok((true, None));
            }
            let new = NewLine {
                subject: &old.subject,
                label: &old.label,
                text: &text,
                why: Some(&why),
                unfinished: old.unfinished,
                file: old.filename.is_some().then_some(Attached::From(&old)),
                told: None,
            };
            if form.changed.is_some() || text == old.text {
                writing.add(&new, &[id])?;
            } else {
                writing.correct(&new, id)?;
            }
            Ok((true, writing.made()))
        })?;
        if !still_there {
            let label = &line.label;
            let Some(&later) = screen.view.successors(line).first() else {
                let problem = format!("“{label}” ended while you were writing.");
                let onward = (&*link(&line.subject), title(&line.subject));
                let page = unsaved(&problem, &[&text, &why], onward);
                return Ok((StatusCode::CONFLICT, page).into_response());
            };
            let problem = format!(
                "Not saved: “{label}” became “{}” while you were writing. What you wrote is still here.",
                later.text
            );
            let refused = Refused {
                problem: &problem,
                change: Some(later.id),
                label: &later.label,
                text: &text,
                why: &why,
            };
            return Ok(record::refused(&screen, &later.subject, &refused)?.into_response());
        }
        Ok(Redirect::to(&saved_at(&line.subject, change)).into_response())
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
        let ended = write(&screen, |writing| {
            let (subject, label, olds) = match (form.id, &form.subject) {
                (Some(id), _) => {
                    let Some(line) = writing.view().get(LineId(id)).cloned() else {
                        return Ok(None);
                    };
                    let olds: Vec<LineId> = standing(writing, line.id)
                        .map(|line| line.id)
                        .into_iter()
                        .collect();
                    (line.subject.clone(), line.label.clone(), olds)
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
            Ok(Some((subject, writing.made())))
        })?;
        let page = ended.map_or_else(
            || "/".to_owned(),
            |(subject, change)| saved_at(&subject, change),
        );
        Ok(Redirect::to(&page))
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
        let to = one_line(&form.to);
        let to = to.trim_matches('/').trim();
        if to.is_empty() || reserved(to) == Some(ME) || matches!(from.as_str(), ME | TEAM) {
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
