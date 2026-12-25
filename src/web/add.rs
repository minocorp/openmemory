// A line or a file added by hand on the page of its subject.
use std::fs::File;
use std::io::Read;

use axum::extract::multipart::Field;
use axum::extract::{DefaultBodyLimit, Multipart, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{MethodRouter, post};

use crate::access::browsers::Visitor;
use crate::app::App;
use crate::failure::Failure;
use crate::memory::{Attached, NewLine, composed, secret_in};
use crate::web::actions::{saved_at, typed, write};
use crate::web::pieces::link;
use crate::web::record::Refused;
use crate::web::unsaved::signed_out;
use crate::web::upload::{BROKEN, on_disk};
use crate::web::{Screen, record, screen};

const FILE_BYTES: u64 = 50 * 1024 * 1024;
const FIELD_BYTES: usize = 1024 * 1024;
const TEXT_BYTES: u64 = 5 * 1024 * 1024;

#[derive(Default)]
struct Added {
    subject: String,
    label: String,
    text: String,
    file: Option<(String, File, u64)>,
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

async fn kept(app: &App, field: Field<'_>) -> Result<Option<(String, File, u64)>, Failure> {
    let name = field.file_name().unwrap_or_default();
    let name = composed(name.rsplit(['/', '\\']).next().unwrap_or_default());
    if name.is_empty() {
        return Ok(None);
    }
    let (file, size) = on_disk(app, field, FILE_BYTES)
        .await?
        .ok_or(Failure::Refused("a kept file may be 50 MB at most"))?;
    Ok(Some((name, file, size)))
}

async fn read_form(app: &App, mut form: Multipart) -> Result<Added, Failure> {
    let mut added = Added::default();
    while let Some(field) = form.next_field().await.map_err(|_| BROKEN)? {
        match field.name().unwrap_or_default() {
            "subject" => added.subject = words(field).await?,
            "label" => added.label = words(field).await?,
            "text" => added.text = words(field).await?,
            "file" => added.file = kept(app, field).await?,
            _ => {}
        }
    }
    Ok(added)
}

async fn add(
    State(app): State<App>,
    visitor: Option<Visitor>,
    form: Multipart,
) -> Result<Response, Failure> {
    let added = read_form(&app, form).await?;
    let Some(visitor) = visitor else {
        return Ok(signed_out(&[&added.label, &added.text]));
    };
    screen(app, visitor, move |screen| {
        save(&screen, added.subject, added.label, added.text, added.file)
    })
    .await
}

// Whatever is written as text can hold a secret, whatever its name says.
fn secret_in_file(mut content: &File) -> std::io::Result<Option<&'static str>> {
    let mut bytes = Vec::new();
    content.take(TEXT_BYTES).read_to_end(&mut bytes)?;
    std::io::Seek::rewind(&mut content)?;
    Ok(std::str::from_utf8(&bytes).ok().and_then(secret_in))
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
    let refused = |problem: &str| {
        let refused = Refused {
            problem,
            change: None,
            label: &label,
            text: &text,
            why: "",
        };
        Ok(record::refused(screen, &subject, &refused)?.into_response())
    };
    if label.is_empty() || text.is_empty() {
        return refused("Nothing added: say what it is about and what is true, or choose a file.");
    }
    let mut secret = secret_in(&format!("{label}: {text}"));
    if secret.is_none()
        && let Some((_, content, _)) = &file
    {
        secret = secret_in_file(content)?;
    }
    if let Some(secret) = secret {
        return refused(&format!("Not added: this looks like {secret}."));
    }
    // The same form sent twice adds one line.
    let there = screen.view.holding().any(|line| {
        line.subject == subject && line.label == label && line.text == text && file.is_none()
    });
    if there {
        return Ok(Redirect::to(&link(&subject)).into_response());
    }
    let change = write(screen, |writing| {
        let new = NewLine {
            subject: &subject,
            label: &label,
            text: &text,
            file: file
                .as_ref()
                .map(|(name, content, _)| Attached::Upload { name, content }),
            ..NewLine::default()
        };
        writing.add(&new, &[])?;
        Ok(writing.made())
    })?;
    Ok(Redirect::to(&saved_at(&subject, change)).into_response())
}

pub(super) fn add_route() -> MethodRouter<App> {
    #[expect(clippy::cast_possible_truncation, reason = "a few dozen megabytes")]
    let most = FILE_BYTES as usize + 3 * FIELD_BYTES;
    post(add).layer(DefaultBodyLimit::max(most))
}
