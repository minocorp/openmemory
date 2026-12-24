use std::fs::File;

use axum::extract::multipart::Field;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use crate::app::App;
use crate::failure::Failure;

pub(super) const BROKEN: Failure = Failure::Refused("the upload did not arrive whole");

// The file waits on disk, not in memory. Nothing comes back if it is larger than `most`.
pub(super) async fn on_disk(
    app: &App,
    mut field: Field<'_>,
    most: u64,
) -> Result<Option<(File, u64)>, Failure> {
    let folder = app.config().data.clone();
    let file = app.run(move |_| tempfile::tempfile_in(folder)).await?;
    let mut file = tokio::fs::File::from_std(file);
    let mut size = 0;
    while let Some(piece) = field.chunk().await.map_err(|_| BROKEN)? {
        size += piece.len() as u64;
        if size > most {
            return Ok(None);
        }
        file.write_all(&piece).await?;
    }
    file.flush().await?;
    file.rewind().await?;
    Ok(Some((file.into_std().await, size)))
}
