use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use encoding_rs::EUC_KR;
use zip::ZipArchive;

use crate::bring::{Entry, NOTE_BYTES, is_note_name};

fn limited(content: impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    content.take(NOTE_BYTES + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= NOTE_BYTES).then_some(bytes))
}

pub(crate) fn folder(root: &Path) -> io::Result<impl Iterator<Item = Entry>> {
    let mut found = Vec::new();
    walk(root, "", &mut found)?;
    found.sort();
    Ok(found
        .into_iter()
        .map(|(name, path)| Ok((name, limited(File::open(path)?)?))))
}

fn walk(folder: &Path, under: &str, found: &mut Vec<(String, PathBuf)>) -> io::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        // A link is not followed: it may lead outside the folder or in a circle.
        let kind = entry.file_type()?;
        let path = format!("{under}{name}");
        if kind.is_dir() {
            walk(&entry.path(), &format!("{path}/"), found)?;
        } else if kind.is_file() && is_note_name(&path) {
            found.push((path, entry.path()));
        }
    }
    Ok(())
}

pub(crate) fn zipped<R: Read + Seek>(archive: &mut ZipArchive<R>) -> impl Iterator<Item = Entry> {
    (0..archive.len()).filter_map(|place| {
        let entry = match archive.by_index(place) {
            Ok(entry) => entry,
            Err(error) => return Some(Err(io::Error::other(error))),
        };
        let name = decoded(entry.name_raw());
        (!entry.is_dir() && is_note_name(&name)).then(|| Ok((name, limited(entry)?)))
    })
}

// Explorer on a Korean Windows writes names in its own encoding and does not say so.
fn decoded(name: &[u8]) -> String {
    match std::str::from_utf8(name) {
        Ok(name) => name.to_owned(),
        Err(_) => EUC_KR.decode_without_bom_handling(name).0.into_owned(),
    }
}

// Files sent by a browser wait on disk until all have arrived.
#[derive(Debug)]
pub(crate) struct Spool {
    file: File,
    files: Vec<(String, u64, u64)>,
    end: u64,
}

impl Spool {
    pub(crate) fn new(folder: &Path) -> io::Result<Self> {
        Ok(Self {
            file: tempfile::tempfile_in(folder)?,
            files: Vec::new(),
            end: 0,
        })
    }

    pub(crate) fn start(&mut self, path: String) {
        self.files.push((path, self.end, 0));
    }

    pub(crate) fn add(&mut self, piece: &[u8]) -> io::Result<()> {
        let Some((_, _, length)) = self.files.last_mut() else {
            return Ok(());
        };
        // One byte past the limit is enough to know that a file is too large.
        let room = (NOTE_BYTES + 1).saturating_sub(*length);
        let take = usize::try_from(room).map_or(piece.len(), |room| room.min(piece.len()));
        self.file.write_all(piece.get(..take).unwrap_or_default())?;
        *length += take as u64;
        self.end += take as u64;
        Ok(())
    }

    pub(crate) fn entries(self) -> impl Iterator<Item = Entry> {
        let mut file = self.file;
        self.files.into_iter().map(move |(path, at, length)| {
            file.seek(SeekFrom::Start(at))?;
            Ok((path, limited((&mut file).take(length))?))
        })
    }
}
