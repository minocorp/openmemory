use std::fs::File;
use std::io::{self, Read, Write};

use rusqlite::{Connection, OptionalExtension, params};

use crate::db::Db;
use crate::memory::line::LineId;

const PIECE: usize = 256 * 1024;

pub(super) fn unreadable(error: io::Error) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(error))
}

pub(super) fn size(db: &Connection, line: LineId) -> rusqlite::Result<u64> {
    let size: i64 = db
        .prepare_cached("SELECT length(file) FROM line WHERE id = ?1")?
        .query_row([line], |row| row.get(0))?;
    Ok(u64::try_from(size).unwrap_or_default())
}

pub(super) fn fill(db: &Connection, line: LineId, mut content: &File) -> rusqlite::Result<()> {
    let mut blob = db.blob_open("main", "line", "file", line.0, false)?;
    let (mut piece, mut at) = (vec![0; PIECE], 0);
    loop {
        let got = content.read(&mut piece).map_err(unreadable)?;
        if got == 0 {
            return Ok(());
        }
        blob.write_at(piece.get(..got).unwrap_or_default(), at)?;
        at += got;
    }
}

pub(super) fn copy(db: &Connection, from: LineId, to: LineId) -> rusqlite::Result<()> {
    let source = db.blob_open("main", "line", "file", from.0, true)?;
    let mut target = db.blob_open("main", "line", "file", to.0, false)?;
    let (mut piece, mut at) = (vec![0; PIECE], 0);
    loop {
        let got = source.read_at(&mut piece, at)?;
        if got == 0 {
            return Ok(());
        }
        target.write_at(piece.get(..got).unwrap_or_default(), at)?;
        at += got;
    }
}

fn piece_of(db: &Db, line: LineId, at: usize, into: &mut [u8]) -> rusqlite::Result<usize> {
    let reader = db.read();
    let held = reader
        .prepare_cached("SELECT 1 FROM line WHERE id = ?1 AND file IS NOT NULL")?
        .query_row(params![line], |_| Ok(()))
        .optional()?;
    if held.is_none() {
        return Ok(0);
    }
    reader
        .blob_open("main", "line", "file", line.0, true)?
        .read_at(into, at)
}

pub(super) fn read(db: &Db, line: LineId, out: &mut impl Write) -> io::Result<()> {
    let (mut piece, mut at) = (vec![0; PIECE], 0);
    loop {
        let got = piece_of(db, line, at, &mut piece).map_err(io::Error::other)?;
        if got == 0 {
            return Ok(());
        }
        out.write_all(piece.get(..got).unwrap_or_default())?;
        at += got;
    }
}
