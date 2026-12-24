use rusqlite::{Connection, params};

use crate::memory::PersonId;

pub(crate) fn add(db: &Connection, name: &str, owner: bool) -> rusqlite::Result<PersonId> {
    db.prepare_cached("INSERT INTO person (name, handle, owner) VALUES (?1, ?2, ?3)")?
        .execute(params![name, new_handle(), owner])?;
    Ok(PersonId(db.last_insert_rowid()))
}

fn new_handle() -> String {
    rand::random::<[u8; 16]>()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
