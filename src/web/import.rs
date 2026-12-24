use axum::extract::{DefaultBodyLimit, FromRequest, Multipart, Request, State};
use axum::response::Html;
use axum::routing::{MethodRouter, get};
use maud::html;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use crate::access::browsers::Visitor;
use crate::app::App;
use crate::bring::{BringError, Brought, Spool, bring, zipped};
use crate::failure::Failure;
use crate::web::page::{Frame, page};
use crate::web::pieces::{plural, undo_button};
use crate::web::screen;

const UPLOAD_BYTES: usize = 256 * 1024 * 1024;
const PATH_BYTES: usize = 4096;
const NAMED: usize = 100;
const BROKEN: Failure = Failure::Refused("the upload did not arrive whole");

pub(super) fn route() -> MethodRouter<App> {
    get(ask)
        .post(receive)
        .layer(DefaultBodyLimit::max(UPLOAD_BYTES))
}

fn framed(content: maud::Html) -> Html<String> {
    let frame = Frame {
        title: Some("Bring your notes"),
        query: Some(""),
        script: true,
        ..Frame::default()
    };
    page(frame, content)
}

async fn ask(_visitor: Visitor) -> Html<String> {
    framed(html! {
        div.first {
            h1 { "Bring your notes" }
            p { "Markdown and text files arrive as they are, each under its own path. What you say later outranks them." }
            div.step {
                label.pick { "Choose a folder" input id="folder" type="file" webkitdirectory multiple; }
                p id="status" role="status" {}
            }
            form.step method="post" action="/import" enctype="multipart/form-data" {
                label.pick { "Or one zip file of them" input type="file" name="zip" accept=".zip,application/zip" required; }
                button.primary { "Bring them in" }
            }
            p.dim { "In a terminal: " code { "openmemory import <folder or zip>" } }
        }
    })
}

enum Upload {
    Folder(Spool),
    Zip(std::fs::File),
}

// Everything goes to disk first, so that no save waits for the network.
async fn spool(app: &App, mut form: Multipart) -> Result<Upload, Failure> {
    let data = app.config().data.clone();
    let folder = data.clone();
    let mut files = app.run(move |_| Spool::new(&folder)).await?;
    let mut path = None;
    while let Some(mut field) = form.next_field().await.map_err(|_| BROKEN)? {
        match field.name().unwrap_or_default() {
            "path" => {
                let text = field.text().await.map_err(|_| BROKEN)?;
                path = (text.len() <= PATH_BYTES).then_some(text);
            }
            "file" => {
                let Some(path) = path.take() else { continue };
                files.start(path);
                while let Some(piece) = field.chunk().await.map_err(|_| BROKEN)? {
                    files = app.run(move |_| files.add(&piece).map(|()| files)).await?;
                }
            }
            "zip" => {
                let folder = data.clone();
                let file = app.run(move |_| tempfile::tempfile_in(folder)).await?;
                let mut file = tokio::fs::File::from_std(file);
                while let Some(piece) = field.chunk().await.map_err(|_| BROKEN)? {
                    file.write_all(&piece).await?;
                }
                file.flush().await?;
                file.rewind().await?;
                return Ok(Upload::Zip(file.into_std().await));
            }
            _ => {}
        }
    }
    Ok(Upload::Folder(files))
}

async fn receive(
    State(app): State<App>,
    visitor: Visitor,
    request: Request,
) -> Result<Html<String>, Failure> {
    let form = Multipart::from_request(request, &app)
        .await
        .map_err(|_| BROKEN)?;
    let upload = spool(&app, form).await?;
    screen(app, visitor, move |screen| {
        let memory = screen.app.memory();
        let brought = match upload {
            Upload::Folder(files) => bring(memory, &screen.viewer, files.entries()),
            Upload::Zip(file) => {
                let mut archive = zip::ZipArchive::new(file)
                    .map_err(|_| Failure::Refused("this is not a zip file that can be read"))?;
                bring(memory, &screen.viewer, zipped(&mut archive))
            }
        };
        let brought = brought.map_err(|error| match error {
            BringError::Read(_) => Failure::Refused("a file in the upload could not be read"),
            BringError::Database(error) => Failure::Database(error),
        })?;
        Ok(framed(report(&brought)))
    })
    .await
}

fn left_out(one: &str, more: &str, paths: &[String]) -> maud::Html {
    let why = if paths.len() == 1 { one } else { more };
    html! {
        @if !paths.is_empty() {
            div.note.problem {
                div {
                    p { b { (plural(paths.len(), "file")) " left out" } " " (why) }
                    ul { @for path in paths.iter().take(NAMED) { li { (path) } } }
                    @if paths.len() > NAMED { p.dim { "and " (paths.len() - NAMED) " more" } }
                }
            }
        }
    }
}

fn report(brought: &Brought) -> maud::Html {
    let found = brought.stored + brought.unchanged;
    let found = found + brought.secrets.len() + brought.unreadable.len();
    html! {
        div.first {
            h1 {
                @if found == 0 { "No Markdown or text files there" }
                @else { (plural(brought.stored, "file")) " brought in" }
            }
            @if brought.unchanged > 0 { p { (brought.unchanged) " already here." } }
            (left_out("because it holds a secret:", "because they hold a secret:", &brought.secrets))
            (left_out(
                "because it is not text, or larger than 5 MB:",
                "because they are not text, or larger than 5 MB:",
                &brought.unreadable,
            ))
            div.line {
                a.button href="/" { "Open the memory" }
                a.button href="/import" { "Bring more" }
                @if let Some(change) = brought.change {
                    (undo_button(change, "Undo", "the files just brought in"))
                }
            }
        }
    }
}
