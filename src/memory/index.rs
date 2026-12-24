use rusqlite::{Connection, params};

use crate::memory::line::LineId;
use crate::memory::words::tokenized;

// Raise it when `tokenized` changes: every database then builds its index again.
const VERSION: &str = "1";

type Row = (String, String, String);

fn row(db: &Connection, id: LineId) -> rusqlite::Result<Row> {
    db.prepare_cached(
        "SELECT subject, label, text || ' ' || ifnull(why, '') || ' ' || ifnull(filename, '')
         FROM line
         WHERE id = ?1",
    )?
    .query_row([id], |row| {
        let part = |column| row.get::<_, String>(column).map(|text| tokenized(&text));
        Ok((part(0)?, part(1)?, part(2)?))
    })
}

pub(super) fn add(db: &Connection, id: LineId) -> rusqlite::Result<()> {
    let (subject, label, body) = row(db, id)?;
    db.prepare_cached("INSERT INTO word (rowid, subject, label, body) VALUES (?1, ?2, ?3, ?4)")?
        .execute(params![id, subject, label, body])?;
    Ok(())
}

// A contentless index forgets a row only when it is given the same words again.
pub(super) fn remove(db: &Connection, id: LineId) -> rusqlite::Result<()> {
    let (subject, label, body) = row(db, id)?;
    db.prepare_cached(
        "INSERT INTO word (word, rowid, subject, label, body) VALUES ('delete', ?1, ?2, ?3, ?4)",
    )?
    .execute(params![id, subject, label, body])?;
    Ok(())
}

pub(super) fn bring_up_to_date(db: &Connection) -> rusqlite::Result<()> {
    let current: bool = db.query_row(
        "SELECT EXISTS (SELECT 1 FROM setting WHERE name = 'index' AND value = ?1)",
        [VERSION],
        |row| row.get(0),
    )?;
    if current {
        return Ok(());
    }
    db.execute("INSERT INTO word (word) VALUES ('delete-all')", [])?;
    let ids: Vec<LineId> = db
        .prepare("SELECT id FROM line ORDER BY id")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in ids {
        add(db, id)?;
    }
    db.execute(
        "INSERT OR REPLACE INTO setting (name, value) VALUES ('index', ?1)",
        [VERSION],
    )?;
    Ok(())
}
