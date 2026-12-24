// What leaves as a file: everything as one zip, or one kept file.
use std::fmt::Write as _;
use std::io::{self, BufWriter, Write};

use axum::body::{Body, Bytes};
use axum::extract::{Query, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use tokio::sync::mpsc;
use zip::ZipWriter;

use crate::access::browsers::Visitor;
use crate::app::App;
use crate::clock::today;
use crate::failure::Failure;
use crate::leave::write_zip;
use crate::memory::{LineId, State as Holding};
use crate::web::screen;

const PIECE: usize = 64 * 1024;

struct Sender(mpsc::Sender<io::Result<Bytes>>);

impl Write for Sender {
    fn write(&mut self, piece: &[u8]) -> io::Result<usize> {
        self.0
            .blocking_send(Ok(Bytes::copy_from_slice(piece)))
            .map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?;
        Ok(piece.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// A download made as it is read, so that its size does not matter.
fn download(
    name: &str,
    kind: &'static str,
    make: impl FnOnce(&mut BufWriter<Sender>) -> Result<(), String> + Send + 'static,
) -> Response {
    let (sender, mut receiver) = mpsc::channel(4);
    tokio::task::spawn_blocking(move || {
        let mut out = BufWriter::with_capacity(PIECE, Sender(sender.clone()));
        let done = make(&mut out).and_then(|()| out.flush().map_err(|error| error.to_string()));
        if let Err(error) = done {
            tracing::warn!(%error, "a download stopped");
            // The reader must not take half a file for a whole one.
            sender.blocking_send(Err(io::Error::other(error))).ok();
        }
    });
    let pieces = futures_util::stream::poll_fn(move |context| receiver.poll_recv(context));
    (
        [
            (CONTENT_TYPE, kind.to_owned()),
            (CONTENT_DISPOSITION, attachment(name)),
        ],
        Body::from_stream(pieces),
    )
        .into_response()
}

// RFC 8187: a name that is not plain ASCII is sent as percent-encoded UTF-8.
fn attachment(name: &str) -> String {
    let mut encoded = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            write!(encoded, "%{byte:02X}").ok();
        }
    }
    format!("attachment; filename*=UTF-8''{encoded}")
}

pub(super) async fn everything(
    State(app): State<App>,
    visitor: Visitor,
) -> Result<Response, Failure> {
    screen(app, visitor, |screen| {
        let (app, view) = (screen.app.clone(), screen.view);
        let name = format!("memory-{}.zip", today());
        Ok((app, view, name))
    })
    .await
    .map(|(app, view, name)| {
        download(&name, "application/zip", move |out| {
            let mut zip = ZipWriter::new_stream(out);
            write_zip(app.memory(), &view, &mut zip).map_err(|error| error.to_string())?;
            zip.finish().map_err(|error| error.to_string())?;
            Ok(())
        })
    })
}

#[derive(Debug, Deserialize)]
pub(super) struct Asked {
    id: i64,
}

pub(super) async fn file(
    State(app): State<App>,
    visitor: Visitor,
    Query(asked): Query<Asked>,
) -> Result<Response, Failure> {
    let id = LineId(asked.id);
    let (name, note) = screen(app.clone(), visitor, move |screen| {
        let line = screen
            .view
            .get(id)
            .filter(|line| line.state != Holding::Removed)
            .ok_or(Failure::NotFound)?;
        if line.is_note() {
            let name = line.subject.rsplit('/').next().unwrap_or(&line.subject);
            return Ok((name.to_owned(), Some(screen.app.memory().text(line)?)));
        }
        let name = line.filename.clone().ok_or(Failure::NotFound)?;
        Ok((name, None))
    })
    .await?;
    Ok(download(&name, "application/octet-stream", move |out| {
        let written = match note {
            Some(text) => out.write_all(text.as_bytes()),
            None => app.memory().copy_file(id, out),
        };
        written.map_err(|error| error.to_string())
    }))
}
