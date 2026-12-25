use std::process::Command;

use anyhow::Context;
use rusqlite::{Connection, OptionalExtension, params};

use crate::clock::Moment;
use crate::failure::Failure;
use crate::memory::{PersonId, Viewer, erase_private};

pub(crate) const LONGEST_NAME: usize = 40;
pub(crate) const BAD_NAME: Failure = Failure::Refused("a name is 1 to 40 characters");

#[derive(Debug)]
pub(crate) struct Person {
    pub(crate) id: PersonId,
    pub(crate) name: String,
    pub(crate) handle: String,
    pub(crate) owner: bool,
}

pub(crate) fn add(db: &Connection, name: &str, owner: bool) -> rusqlite::Result<PersonId> {
    add_with_handle(db, name, owner, &new_handle())
}

pub(crate) fn add_with_handle(
    db: &Connection,
    name: &str,
    owner: bool,
    handle: &str,
) -> rusqlite::Result<PersonId> {
    db.prepare_cached("INSERT INTO person (name, handle, owner) VALUES (?1, ?2, ?3)")?
        .execute(params![name, handle, owner])?;
    Ok(PersonId(db.last_insert_rowid()))
}

pub(crate) fn first_owner(db: &Connection, name: &str) -> rusqlite::Result<PersonId> {
    match owner(db)? {
        Some(owner) => Ok(owner),
        None => add(db, name, true),
    }
}

pub(crate) fn owner(db: &Connection) -> rusqlite::Result<Option<PersonId>> {
    db.query_row(
        "SELECT id FROM person WHERE owner = 1 AND removed_at IS NULL ORDER BY id LIMIT 1",
        [],
        |row| row.get(0),
    )
    .optional()
}

// The memory as the commands of this machine see it: all that its owner may.
pub(crate) fn owner_viewer(db: &Connection) -> anyhow::Result<Viewer> {
    let person = owner(db)?.context("nobody owns this memory yet; run `openmemory open` first")?;
    Ok(Viewer {
        person,
        limits: None,
    })
}

pub(crate) fn any(db: &Connection) -> rusqlite::Result<bool> {
    db.query_row("SELECT EXISTS (SELECT 1 FROM person)", [], |row| row.get(0))
}

pub(crate) fn all(db: &Connection) -> rusqlite::Result<Vec<Person>> {
    db.prepare_cached(
        "SELECT id, name, handle, owner FROM person WHERE removed_at IS NULL ORDER BY id",
    )?
    .query_map([], |row| {
        Ok(Person {
            id: row.get(0)?,
            name: row.get(1)?,
            handle: row.get(2)?,
            owner: row.get(3)?,
        })
    })?
    .collect()
}

pub(crate) fn get(db: &Connection, id: PersonId) -> rusqlite::Result<Option<Person>> {
    Ok(all(db)?.into_iter().find(|person| person.id == id))
}

pub(crate) fn rename(db: &Connection, id: PersonId, name: &str) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE person SET name = ?1 WHERE id = ?2",
        params![name, id],
    )?;
    Ok(())
}

// What the person shared stays under their name; what was only theirs is erased.
pub(crate) fn remove(db: &Connection, id: PersonId) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE person SET removed_at = ?1 WHERE id = ?2",
        params![Moment::now(), id],
    )?;
    for table in ["browser", "connection", "passkey", "link"] {
        db.execute(&format!("DELETE FROM {table} WHERE person = ?1"), [id])?;
    }
    erase_private(db, id)
}

pub(crate) fn clean_name(text: &str) -> Option<String> {
    let name = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let fits = !name.is_empty() && name.chars().count() <= LONGEST_NAME;
    (fits && !name.chars().any(char::is_control)).then_some(name)
}

pub(crate) fn account_name() -> String {
    let id = |flag: &str| {
        let out = Command::new("id").arg(flag).output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8(out.stdout).ok())?
    };
    // `-F` is the full name on a Mac; elsewhere it fails and the login name has to do.
    id("-F")
        .as_deref()
        .and_then(clean_name)
        .or_else(|| clean_name(&id("-un")?))
        .unwrap_or_else(|| "Me".to_owned())
}

pub(crate) fn new_handle() -> String {
    format!("{:032x}", rand::random::<u128>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_short_line() {
        assert_eq!(
            clean_name("  Ada \n Lovelace "),
            Some("Ada Lovelace".to_owned())
        );
        assert_eq!(clean_name(" "), None);
        assert_eq!(clean_name(&"a".repeat(41)), None);
        assert_eq!(clean_name("a\u{7}"), None);
    }
}
