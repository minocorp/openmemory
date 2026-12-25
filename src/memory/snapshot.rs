use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rusqlite::{Connection, Row};

use crate::memory::line::{Change, ChangeId, Fixed, Line, LineId, PersonId, State};

#[derive(Debug, Default)]
pub(crate) struct Snapshot {
    // Both in the order of their ids.
    lines: Vec<Line>,
    changes: Vec<Change>,
    people: HashMap<PersonId, String>,
    identity: String,
}

#[derive(Debug, Clone, Copy)]
struct Ending {
    line: LineId,
    by: LineId,
    wrong: bool,
}

impl Snapshot {
    // Thousands of lines are read again after every save, so what `earlier` holds is taken from there.
    pub(super) fn load(db: &Connection, earlier: &Self) -> rusqlite::Result<Self> {
        let mut names = AgentNames::default();
        let mut snapshot = Self {
            lines: Vec::new(),
            changes: changes(db, &mut names)?,
            people: people(db)?,
            identity: db.query_row("SELECT id FROM identity", [], |row| row.get(0))?,
        };
        // After a restore the same number is another line.
        let nothing = Self::default();
        let same = earlier.identity == snapshot.identity;
        snapshot.lines = lines(db, if same { earlier } else { &nothing }, &mut names)?;
        for place in 0..snapshot.lines.len() {
            let removed = snapshot.lines.get(place).is_some_and(|line| {
                snapshot.is_undone(line.change)
                    || line.forgotten_by.is_some_and(|by| !snapshot.is_undone(by))
            });
            if removed && let Some(line) = snapshot.lines.get_mut(place) {
                line.state = State::Removed;
            }
        }
        let endings = endings(db)?;
        for ending in &endings {
            snapshot.apply(*ending);
        }
        for ending in snapshot.passed_on(&endings) {
            snapshot.apply(ending);
        }
        Ok(snapshot)
    }

    // An undone line lets go of what it ended, unless a line that stands has ended it since: then
    // that one has ended both.
    fn passed_on(&self, endings: &[Ending]) -> Vec<Ending> {
        let let_go = |by: LineId| {
            self.line(by)
                .is_some_and(|line| self.is_undone(line.change))
        };
        let released: Vec<Ending> = endings
            .iter()
            .filter(|ending| let_go(ending.by))
            .copied()
            .collect();
        if released.is_empty() {
            return released;
        }
        let mut by_line: HashMap<LineId, Vec<LineId>> = HashMap::new();
        for ending in endings {
            by_line.entry(ending.line).or_default().push(ending.by);
        }
        let mut out: Vec<Ending> = Vec::new();
        for Ending { line, by, .. } in released {
            let (mut queue, mut seen) = (vec![by], HashSet::from([by]));
            while let Some(undone) = queue.pop() {
                for &later in by_line.get(&undone).into_iter().flatten() {
                    if !seen.insert(later) {
                        continue;
                    }
                    let same = |ending: &Ending| ending.line == line && ending.by == later;
                    if let_go(later) {
                        queue.push(later);
                    } else if !endings.iter().chain(&out).any(same) {
                        out.push(Ending {
                            line,
                            by: later,
                            wrong: false,
                        });
                    }
                }
            }
        }
        out
    }

    fn apply(&mut self, Ending { line, by, wrong }: Ending) {
        let Some(old_place) = self.place(line) else {
            return;
        };
        let by_place = self.place(by);
        // Only undoing the save that ended a line brings it back; forgetting or erasing that save does not.
        let ender_undone = self.line(by).is_some_and(|by| self.is_undone(by.change));
        if let Some(by) = by_place.and_then(|place| self.lines.get_mut(place)) {
            by.ended.push(line);
        }
        if let Some(line) = self.lines.get_mut(old_place) {
            if by_place.is_some() {
                line.enders.push(by);
            }
            if line.state == State::Now && !ender_undone {
                line.state = if wrong { State::Wrong } else { State::Over };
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
struct AgentNames(HashSet<Arc<str>>);

impl AgentNames {
    fn name(&mut self, name: &str) -> Arc<str> {
        if let Some(known) = self.0.get(name) {
            return Arc::clone(known);
        }
        let name: Arc<str> = name.into();
        self.0.insert(Arc::clone(&name));
        name
    }
}

fn lines(
    db: &Connection,
    earlier: &Snapshot,
    names: &mut AgentNames,
) -> rusqlite::Result<Vec<Line>> {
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
        let fixed = match earlier.line(row.get(0)?) {
            Some(known) if known.subject == subject => Arc::clone(&known.fixed),
            _ => Arc::new(fixed(row, names)?),
        };
        lines.push(Line {
            fixed,
            forgotten_by: row.get(11)?,
            state: State::Now,
            ended: Vec::new(),
            enders: Vec::new(),
        });
    }
    Ok(lines)
}

fn fixed(row: &Row<'_>, names: &mut AgentNames) -> rusqlite::Result<Fixed> {
    Ok(Fixed {
        id: row.get(0)?,
        subject: row.get(1)?,
        label: row.get(2)?,
        text: row.get(3)?,
        why: row.get(4)?,
        unfinished: row.get(5)?,
        person: row.get(6)?,
        agent: names.name(row.get_ref(7)?.as_str()?),
        at: row.get(8)?,
        change: row.get(9)?,
        filename: row.get(10)?,
    })
}

fn changes(db: &Connection, names: &mut AgentNames) -> rusqlite::Result<Vec<Change>> {
    db.prepare_cached(
        "SELECT id, person, agent, at, undone_at IS NOT NULL
         FROM change
         ORDER BY id",
    )?
    .query_map([], |row| {
        Ok(Change {
            id: row.get(0)?,
            person: row.get(1)?,
            agent: names.name(row.get_ref(2)?.as_str()?),
            at: row.get(3)?,
            undone: row.get(4)?,
        })
    })?
    .collect()
}

fn endings(db: &Connection) -> rusqlite::Result<Vec<Ending>> {
    db.prepare_cached("SELECT line, by, wrong FROM ending ORDER BY by, line")?
        .query_map([], |row| {
            Ok(Ending {
                line: row.get(0)?,
                by: row.get(1)?,
                wrong: row.get(2)?,
            })
        })?
        .collect()
}

fn people(db: &Connection) -> rusqlite::Result<HashMap<PersonId, String>> {
    db.prepare_cached("SELECT id, name FROM person")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}
