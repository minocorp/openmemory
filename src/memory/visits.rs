use jiff::SignedDuration;
use rusqlite::{Connection, OptionalExtension, params};

use crate::clock::Moment;
use crate::memory::line::PersonId;

fn seen(db: &Connection, person: PersonId) -> rusqlite::Result<(Option<Moment>, Option<Moment>)> {
    Ok(db
        .prepare_cached("SELECT seen_at, seen_before FROM person WHERE id = ?1")?
        .query_row([person], |row| Ok((row.get(0)?, row.get(1)?)))
        .optional()?
        .unwrap_or_default())
}

pub(super) fn last_visit(db: &Connection, person: PersonId) -> rusqlite::Result<Option<Moment>> {
    Ok(seen(db, person)?.1)
}

pub(super) fn visit(db: &Connection, person: PersonId) -> rusqlite::Result<Option<Moment>> {
    let now = Moment::now();
    // A visit in the future was on a clock that has been put right since.
    let (at, before) = seen(db, person)?;
    let (at, before) = (at.filter(|at| *at <= now), before.filter(|at| *at <= now));
    let before = match at {
        Some(at) if now.since(at) > SignedDuration::from_mins(30) => Some(at),
        _ => before,
    };
    db.prepare_cached("UPDATE person SET seen_at = ?1, seen_before = ?2 WHERE id = ?3")?
        .execute(params![now, before, person])?;
    Ok(before)
}
