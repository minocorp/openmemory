// A line or a file added by hand on the page of its subject.
use std::fs::File;
use std::io::Read;

use axum::extract::multipart::Field;
use axum::extract::{DefaultBodyLimit, Multipart, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{MethodRouter, post};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use crate::access::browsers::Visitor;
use crate::app::App;
use crate::failure::Failure;
use crate::memory::{Attached, NewLine, composed, secret_in};
use crate::web::actions::{typed, write};
use crate::web::pieces::link;
use crate::web::{Screen, record, screen};

const FILE_BYTES: u64 = 50 * 1024 * 1024;
const FIELD_BYTES: usize = 1024 * 1024;
const TEXT_FILES: [&str; 9] = [
    "md", "txt", "env", "json", "pem", "key", "csv", "yaml", "yml",
];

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
