use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rusqlite::{Connection, Row};

use crate::memory::line::{Change, ChangeId, Line, LineId, PersonId, Said, State};

#[derive(Debug, Default)]
pub(crate) struct Snapshot {
    // Both in the order of their ids.
    lines: Vec<Line>,
    changes: Vec<Change>,
    people: HashMap<PersonId, String>,
}

impl Snapshot {
    // Thousands of lines are read again after every save, so what `earlier` holds is taken from there.
    pub(super) fn load(db: &Connection, earlier: &Self) -> rusqlite::Result<Self> {
        let mut agents = Agents::default();
        let mut now = Self {
            lines: Vec::new(),
            changes: changes(db, &mut agents)?,
            people: people(db)?,
        };
        now.lines = lines(db, earlier, &mut agents)?;
        for place in 0..now.lines.len() {
            let removed = now.lines.get(place).is_some_and(|line| {
                now.is_undone(line.change) || line.forgotten_by.is_some_and(|by| !now.is_undone(by))
            });
            if removed && let Some(line) = now.lines.get_mut(place) {
                line.state = State::Removed;
            }
        }
        for (old, by) in endings(db)? {
            now.end(old, by);
        }
        Ok(now)
    }

    fn end(&mut self, old: LineId, by: LineId) {
        let Some(old_place) = self.place(old) else {
            return;
        };
        let by_place = self.place(by);
        // Only undoing the save that ended a line brings it back; forgetting or erasing that save does not.
        let ender_undone = self.line(by).is_some_and(|by| self.is_undone(by.change));
        if let Some(by) = by_place.and_then(|place| self.lines.get_mut(place)) {
            by.ended.push(old);
        }
        if let Some(line) = self.lines.get_mut(old_place) {
            if by_place.is_some() {
                line.enders.push(by);
            }
            if line.state == State::Now && !ender_undone {
                line.state = State::Over;
            }
        }
    }

    fn place(&self, id: LineId) -> Option<usize> {
        self.lines.binary_search_by_key(&id, |line| line.id).ok()
    }

    pub(super) fn lines(&self) -> &[Line] {
        &self.lines
    }

    pub(super) fn line(&self, id: LineId) -> Option<&Line> {
        self.lines.get(self.place(id)?)
    }

    pub(super) fn change(&self, id: ChangeId) -> Option<&Change> {
        let place = self.changes.binary_search_by_key(&id, |change| change.id);
        self.changes.get(place.ok()?)
    }

    pub(super) fn is_undone(&self, id: ChangeId) -> bool {
        self.change(id).is_some_and(|change| change.undone)
    }

    pub(super) fn name_of(&self, person: PersonId) -> &str {
        self.people.get(&person).map_or("Somebody", String::as_str)
    }
}

#[derive(Default)]
struct Agents(HashSet<Arc<str>>);

impl Agents {
    fn name(&mut self, name: &str) -> Arc<str> {
        if let Some(known) = self.0.get(name) {
            return Arc::clone(known);
        }
        let name: Arc<str> = name.into();
        self.0.insert(Arc::clone(&name));
        name
    }
}

fn lines(db: &Connection, earlier: &Snapshot, agents: &mut Agents) -> rusqlite::Result<Vec<Line>> {
    let mut lines = Vec::with_capacity(earlier.lines.len() + 8);
    let mut query = db.prepare_cached(
        "SELECT id, subject, label, CASE WHEN agent = 'import' THEN '' ELSE text END, why,
                unfinished, person, agent, at, change, filename, forgotten_by
         FROM line
         ORDER BY id",
    )?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let subject = row.get_ref(1)?.as_str()?;
        let said = match earlier.line(row.get(0)?) {
            Some(known) if known.subject == subject => Arc::clone(&known.said),
            _ => Arc::new(said(row, agents)?),
        };
        lines.push(Line {
            said,
            forgotten_by: row.get(11)?,
            state: State::Now,
            ended: Vec::new(),
            enders: Vec::new(),
        });
    }
    Ok(lines)
}

fn said(row: &Row<'_>, agents: &mut Agents) -> rusqlite::Result<Said> {
    Ok(Said {
        id: row.get(0)?,
        subject: row.get(1)?,
        label: row.get(2)?,
        text: row.get(3)?,
        why: row.get(4)?,
        unfinished: row.get(5)?,
        person: row.get(6)?,
        agent: agents.name(row.get_ref(7)?.as_str()?),
        at: row.get(8)?,
        change: row.get(9)?,
        filename: row.get(10)?,
    })
}

fn changes(db: &Connection, agents: &mut Agents) -> rusqlite::Result<Vec<Change>> {
    db.prepare_cached(
        "SELECT id, person, agent, at, undone_at IS NOT NULL
         FROM change
         ORDER BY id",
    )?
    .query_map([], |row| {
        Ok(Change {
            id: row.get(0)?,
            person: row.get(1)?,
            agent: agents.name(row.get_ref(2)?.as_str()?),
            at: row.get(3)?,
            undone: row.get(4)?,
        })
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
