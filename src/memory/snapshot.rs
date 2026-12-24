use std::collections::HashMap;

use rusqlite::Connection;

use crate::memory::line::{Change, ChangeId, Line, LineId, PersonId, State};

#[derive(Debug)]
pub(crate) struct Snapshot {
    lines: Vec<Line>,
    places: HashMap<LineId, usize>,
    changes: HashMap<ChangeId, Change>,
    people: HashMap<PersonId, String>,
}

impl Snapshot {
    pub(super) fn load(db: &Connection) -> rusqlite::Result<Self> {
        let changes = changes(db)?;
        let undone = |id: ChangeId| changes.get(&id).is_some_and(|change| change.undone);
        let mut lines = lines(db)?;
        for line in &mut lines {
            let forgotten = line.forgotten_by.is_some_and(|by| !undone(by));
            if forgotten || undone(line.change) {
                line.state = State::Removed;
            }
        }
        let places: HashMap<LineId, usize> = lines
            .iter()
            .enumerate()
            .map(|(place, line)| (line.id, place))
            .collect();
        for (old_id, by_id) in endings(db)? {
            let Some(&old) = places.get(&old_id) else {
                continue;
            };
            let by = places.get(&by_id).copied();
            // Only undoing the save that ended a line brings it back; forgetting or erasing that save does not.
            let ender_undone = by
                .and_then(|by| lines.get(by))
                .is_some_and(|by| undone(by.change));
            if let Some(by) = by.and_then(|by| lines.get_mut(by)) {
                by.ended.push(old_id);
            }
            if let Some(old) = lines.get_mut(old) {
                if by.is_some() {
                    old.enders.push(by_id);
                }
                if old.state == State::Now && !ender_undone {
                    old.state = State::Over;
                }
            }
        }
        Ok(Self {
            lines,
            places,
            changes,
            people: people(db)?,
        })
    }

    pub(super) fn lines(&self) -> &[Line] {
        &self.lines
    }

    pub(super) fn line(&self, id: LineId) -> Option<&Line> {
        self.places
            .get(&id)
            .and_then(|&place| self.lines.get(place))
    }

    pub(super) fn change(&self, id: ChangeId) -> Option<&Change> {
        self.changes.get(&id)
    }

    pub(super) fn is_undone(&self, id: ChangeId) -> bool {
        self.change(id).is_some_and(|change| change.undone)
    }

    pub(super) fn name_of(&self, person: PersonId) -> &str {
        self.people.get(&person).map_or("Somebody", String::as_str)
    }
}

fn lines(db: &Connection) -> rusqlite::Result<Vec<Line>> {
    db.prepare_cached(
        "SELECT id, subject, label, CASE WHEN agent = 'import' THEN '' ELSE text END, why,
                unfinished, person, agent, at, change, forgotten_by, filename
         FROM line
         ORDER BY id",
    )?
    .query_map([], |row| {
        Ok(Line {
            id: row.get(0)?,
            subject: row.get(1)?,
            label: row.get(2)?,
            text: row.get(3)?,
            why: row.get(4)?,
            unfinished: row.get(5)?,
            person: row.get(6)?,
            agent: row.get(7)?,
            at: row.get(8)?,
            change: row.get(9)?,
            forgotten_by: row.get(10)?,
            filename: row.get(11)?,
            state: State::Now,
            ended: Vec::new(),
            enders: Vec::new(),
        })
    })?
    .collect()
}

fn changes(db: &Connection) -> rusqlite::Result<HashMap<ChangeId, Change>> {
    db.prepare_cached("SELECT id, person, agent, at, undone_at IS NOT NULL FROM change")?
        .query_map([], |row| {
            let id = row.get(0)?;
            Ok((
                id,
                Change {
                    id,
                    person: row.get(1)?,
                    agent: row.get(2)?,
                    at: row.get(3)?,
                    undone: row.get(4)?,
                },
            ))
        })?
        .collect()
}

fn endings(db: &Connection) -> rusqlite::Result<Vec<(LineId, LineId)>> {
    db.prepare_cached("SELECT line, by FROM ending ORDER BY by, line")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

fn people(db: &Connection) -> rusqlite::Result<HashMap<PersonId, String>> {
    db.prepare_cached("SELECT id, name FROM person")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}
