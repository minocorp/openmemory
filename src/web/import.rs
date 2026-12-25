use axum::extract::{DefaultBodyLimit, FromRequest, Multipart, Request, State};
use axum::response::Html;
use axum::routing::{MethodRouter, get};
use maud::html;

use crate::access::browsers::Visitor;
use crate::access::people;
use crate::app::App;
use crate::bring::{BringError, Brought, Facts, Reason, Spool, TOO_MUCH, bring, zipped};
use crate::failure::Failure;
use crate::told::capitalized;
use crate::told::plural;
use crate::web::page::{Frame, page};
use crate::web::pieces::undo_button;
use crate::web::screen;
use crate::web::upload::{BROKEN, on_disk};

const UPLOAD_BYTES: usize = 256 * 1024 * 1024;
const PATH_BYTES: usize = 4096;
const NAMED: usize = 100;

pub(super) fn route() -> MethodRouter<App> {
    get(ask)
        .post(receive)
        .layer(DefaultBodyLimit::max(UPLOAD_BYTES))
}

fn framed(content: maud::Html) -> Html<String> {
    let frame = Frame {
        script: true,
        ..Frame::titled("Bring your notes")
    };
    page(frame, content)
}

async fn ask(State(app): State<App>, visitor: Visitor) -> Result<Html<String>, Failure> {
    let me = visitor.viewer.person;
    let others = app
        .run(move |app| {
            let everyone = people::all(&app.db().read())?;
            Ok::<_, rusqlite::Error>(
                everyone
                    .into_iter()
                    .filter(|person| person.id != me)
                    .map(|person| capitalized(&person.name))
                    .collect::<Vec<_>>(),
            )
        })
        .await?;
    Ok(framed(html! {
        div.first {
            h1 { "Bring your notes" }
            p { "Only Markdown and text files (.md, .markdown, .txt) are taken; anything else stays behind. Each arrives as it is, under its own path. What you say later outranks them. The zip that “Download everything” made in another openmemory brings its facts as facts." }
            @if !others.is_empty() { p { (others.join(" and ")) " will see them too." } }
            div.step {
                label.pick { "Choose a folder" input id="folder" type="file" webkitdirectory multiple; }
                noscript { p { "Choosing a folder needs JavaScript. A zip file works without." } }
                p id="status" role="status" {}
            }
            form.step method="post" action="/import" enctype="multipart/form-data" {
                label.pick { "Or one zip file of them" input type="file" name="zip" accept=".zip,application/zip" required; }
                button.primary { "Bring them in" }
            }
            p.dim { "In a terminal: " code { "openmemory import <folder or zip>" } }
        }
    }))
}

enum Upload {
    Folder(Spool),
    Zip(std::fs::File),
}

// Everything goes to disk first, so that no save waits for the network.
async fn spool(app: &App, mut form: Multipart) -> Result<Upload, Failure> {
    let folder = app.config().data.clone();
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
                // The limit on the whole request is the only one an archive has.
                if let Some((file, _)) = on_disk(app, field, u64::MAX).await? {
                    return Ok(Upload::Zip(file));
                }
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
            Upload::Folder(files) => {
                bring(memory, &screen.viewer, &Facts::default(), files.entries())
            }
            Upload::Zip(file) => {
                let mut archive = zip::ZipArchive::new(file)
                    .map_err(|_| Failure::Refused("this is not a zip file that can be read"))?;
                let facts = Facts::within(&mut archive);
                bring(memory, &screen.viewer, &facts, zipped(&mut archive))
            }
        };
        let brought = brought.map_err(|error| match error {
            BringError::Read(_) => Failure::Refused("a file in the upload could not be read"),
            BringError::Database(error) => Failure::Database(error),
            BringError::TooMuch => Failure::Refused(TOO_MUCH),
        })?;
        Ok(framed(report(&brought)))
    })
    .await
}

fn left_out(reason: Reason, paths: &[String]) -> maud::Html {
    html! {
        div.note.problem {
            div {
                p { b { (plural(paths.len(), "file")) " left out" } ": " (reason.why()) }
                ul { @for path in paths.iter().take(NAMED) { li { (path) } } }
                @if paths.len() > NAMED { p.dim { "and " (paths.len() - NAMED) " more" } }
            }
        }
    }
}

fn report(brought: &Brought) -> maud::Html {
    let found = brought.facts + brought.files + brought.unchanged;
    let found = found + brought.left_out.values().map(Vec::len).sum::<usize>();
    html! {
        div.first {
            h1 {
                @if found == 0 { "No Markdown or text files there" }
                @else { (brought.counted()) " brought in" }
            }
            @if brought.unchanged > 0 { p { (brought.unchanged) " already here." } }
            @for (&reason, paths) in &brought.left_out { (left_out(reason, paths)) }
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
