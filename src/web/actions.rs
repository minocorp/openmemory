use std::fs::File;
use std::io::Read;

use axum::extract::multipart::Field;
use axum::extract::{DefaultBodyLimit, Form, Multipart, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{MethodRouter, post};
use serde::Deserialize;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use crate::access::browsers::Visitor;
use crate::app::App;
use crate::failure::Failure;
use crate::memory::{
    Attached, ChangeId, Line, LineId, ME, NewLine, TEAM, WEB, Writing, composed, secret_in, spelled,
};
use crate::told::ENDED;
use crate::web::pieces::link;
use crate::web::{Screen, record, screen};

const FILE_BYTES: u64 = 50 * 1024 * 1024;
const FIELD_BYTES: usize = 1024 * 1024;
const TEXT_FILES: [&str; 9] = [
    "md", "txt", "env", "json", "pem", "key", "csv", "yaml", "yml",
];

// What a person typed, as it is stored.
fn typed(text: &str) -> String {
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
fn write<T>(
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
                    (line.subject, line.label, vec![line.id])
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

struct Upload {
    name: String,
    content: tokio::fs::File,
    size: u64,
}

#[derive(Default)]
struct Added {
    subject: String,
    label: String,
    text: String,
    file: Option<Upload>,
}

async fn words(mut field: Field<'_>) -> Result<String, Failure> {
    let mut bytes = Vec::new();
    while let Some(piece) = field.chunk().await.map_err(|_| BROKEN)? {
        bytes.extend_from_slice(&piece);
        if bytes.len() > FIELD_BYTES {
            return Err(Failure::Refused("the text is too long"));
        }
    }
    Ok(typed(&String::from_utf8_lossy(&bytes)))
}

const BROKEN: Failure = Failure::Refused("the upload did not arrive whole");

// The file waits on disk, not in memory.
async fn upload(app: &App, mut field: Field<'_>) -> Result<Option<Upload>, Failure> {
    let name = field.file_name().unwrap_or_default();
    let name = composed(name.rsplit(['/', '\\']).next().unwrap_or_default());
    if name.is_empty() {
        return Ok(None);
    }
    let folder = app.config().data.clone();
    let file = app.run(move |_| tempfile::tempfile_in(folder)).await?;
    let mut content = tokio::fs::File::from_std(file);
    let mut size = 0;
    while let Some(piece) = field.chunk().await.map_err(|_| BROKEN)? {
        size += piece.len() as u64;
        if size > FILE_BYTES {
            return Err(Failure::Refused("a kept file may be 50 MB at most"));
        }
        content.write_all(&piece).await?;
    }
    content.flush().await?;
    content.rewind().await?;
    Ok(Some(Upload {
        name,
        content,
        size,
    }))
}

async fn read_form(app: &App, mut form: Multipart) -> Result<Added, Failure> {
    let mut added = Added::default();
    while let Some(field) = form.next_field().await.map_err(|_| BROKEN)? {
        match field.name().unwrap_or_default() {
            "subject" => added.subject = words(field).await?,
            "label" => added.label = words(field).await?,
            "text" => added.text = words(field).await?,
            "file" => added.file = upload(app, field).await?,
            _ => {}
        }
    }
    Ok(added)
}

async fn add(
    State(app): State<App>,
    visitor: Visitor,
    form: Multipart,
) -> Result<Response, Failure> {
    let added = read_form(&app, form).await?;
    let file = match added.file {
        Some(upload) => Some((upload.name, upload.content.into_std().await, upload.size)),
        None => None,
    };
    screen(app, visitor, move |screen| {
        save(&screen, added.subject, added.label, added.text, file)
    })
    .await
}

fn secret_in_file(name: &str, mut content: &File) -> std::io::Result<Option<&'static str>> {
    let ending = name
        .rsplit_once('.')
        .map(|(_, ending)| ending.to_lowercase());
    if !ending.is_some_and(|ending| TEXT_FILES.contains(&ending.as_str())) {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    content.read_to_end(&mut bytes)?;
    std::io::Seek::rewind(&mut content)?;
    Ok(secret_in(&String::from_utf8_lossy(&bytes)))
}

fn save(
    screen: &Screen<'_>,
    subject: String,
    label: String,
    text: String,
    file: Option<(String, File, u64)>,
) -> Result<Response, Failure> {
    let name = file.as_ref().map(|(name, ..)| name.clone());
    let label = Some(label)
        .filter(|label| !label.is_empty())
        .or_else(|| name.clone())
        .unwrap_or_default();
    let text = Some(text)
        .filter(|text| !text.is_empty())
        .or_else(|| name.map(|name| format!("{name}, kept as a file")))
        .unwrap_or_default();
    if subject.is_empty() {
        return Err(Failure::Refused("a line needs a subject"));
    }
    if label.is_empty() || text.is_empty() {
        let problem = "Nothing added: say what it is, or choose a file.";
        return Ok(record::refused(screen, &subject, problem)?.into_response());
    }
    let mut secret = secret_in(&format!("{label}: {text}"));
    if secret.is_none()
        && let Some((name, content, _)) = &file
    {
        secret = secret_in_file(name, content)?;
    }
    if let Some(secret) = secret {
        let problem = format!("Not added: this looks like {secret}.");
        return Ok(record::refused(screen, &subject, &problem)?.into_response());
    }
    write(screen, |writing| {
        let new = NewLine {
            subject: &subject,
            label: &label,
            text: &text,
            file: file
                .as_ref()
                .map(|(name, content, _)| Attached::Upload { name, content }),
            ..NewLine::default()
        };
        writing.add(&new, &[]).map(drop)
    })?;
    Ok(Redirect::to(&link(&subject)).into_response())
}

pub(super) fn add_route() -> MethodRouter<App> {
    #[expect(clippy::cast_possible_truncation, reason = "a few dozen megabytes")]
    let most = FILE_BYTES as usize + 3 * FIELD_BYTES;
    post(add).layer(DefaultBodyLimit::max(most))
}
