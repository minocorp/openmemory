use rusqlite::{Connection, OptionalExtension, params};

use crate::memory::PersonId;

pub(crate) fn add(db: &Connection, name: &str, owner: bool) -> rusqlite::Result<PersonId> {
    db.prepare_cached("INSERT INTO person (name, handle, owner) VALUES (?1, ?2, ?3)")?
        .execute(params![name, new_handle(), owner])?;
    Ok(PersonId(db.last_insert_rowid()))
}

// Stub until the access builder's work is merged.
pub(crate) fn first_owner(db: &Connection, name: &str) -> rusqlite::Result<PersonId> {
    let owner = db
        .query_row("SELECT id FROM person WHERE owner = 1", [], |row| {
            row.get(0)
        })
        .optional()?;
    match owner {
        Some(owner) => Ok(owner),
        None => add(db, name, true),
    }
}

fn new_handle() -> String {
    rand::random::<[u8; 16]>()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
