use std::cell::OnceCell;
use std::sync::Arc;

use rusqlite::blob::ZeroBlob;
use rusqlite::{Connection, params};

use crate::clock::Moment;
use crate::memory::files::{self, unreadable};
use crate::memory::index;
use crate::memory::line::{Attached, ChangeId, IMPORT, Line, LineId, ME, NewLine, PersonId};
use crate::memory::snapshot::Snapshot;
use crate::memory::view::{View, Viewer};
use crate::memory::words::{one_line, shortened};

pub(crate) const NAME: usize = 200;
// The whole path of a file.
pub(crate) const PATH: usize = 1000;

#[derive(Debug)]
pub(crate) struct Writing<'tx> {
    tx: &'tx Connection,
    viewer: Viewer,
    agent: String,
    change: OnceCell<ChangeId>,
    view: View,
    pub(super) erased: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Turn {
    Undone,
    Standing,
}

impl<'tx> Writing<'tx> {
    pub(super) fn begin(
        tx: &'tx Connection,
        viewer: &Viewer,
        agent: &str,
        earlier: &Snapshot,
    ) -> rusqlite::Result<Self> {
        Ok(Self {
            tx,
            viewer: viewer.clone(),
            agent: agent.to_owned(),
            change: OnceCell::new(),
            view: view_of(tx, viewer, earlier)?,
            erased: false,
        })
    }

    pub(crate) fn view(&self) -> &View {
        &self.view
    }

    pub(crate) fn text(&self, line: &Line) -> rusqlite::Result<String> {
        text_of(self.tx, line)
    }

    fn refresh(&mut self) -> rusqlite::Result<()> {
        self.view = view_of(self.tx, &self.viewer, &self.view.snapshot)?;
        Ok(())
    }

    fn change(&self) -> rusqlite::Result<ChangeId> {
        if let Some(&id) = self.change.get() {
            return Ok(id);
        }
        self.tx
            .prepare_cached("INSERT INTO change (person, agent, at) VALUES (?1, ?2, ?3)")?
            .execute(params![self.viewer.person, self.agent, Moment::now()])?;
        let id = ChangeId(self.tx.last_insert_rowid());
        Ok(*self.change.get_or_init(|| id))
    }

    pub(crate) fn add(&mut self, new: &NewLine<'_>, ends: &[LineId]) -> rusqlite::Result<LineId> {
        let id = self.put(new, ends)?;
        self.refresh()?;
        Ok(id)
    }

    // Takes the place of a line that had been saved wrong.
    pub(crate) fn correct(&mut self, new: &NewLine<'_>, wrong: LineId) -> rusqlite::Result<LineId> {
        let id = self.put(new, &[wrong])?;
        self.tx
            .prepare_cached("UPDATE ending SET wrong = 1 WHERE by = ?1")?
            .execute([id])?;
        self.refresh()?;
        Ok(id)
    }

    fn put(&self, new: &NewLine<'_>, ends: &[LineId]) -> rusqlite::Result<LineId> {
        let (filename, size) = match new.file {
            Some(Attached::Upload { name, content }) => (
                Some(name),
                Some(content.metadata().map_err(unreadable)?.len()),
            ),
            Some(Attached::From(old)) => {
                (old.filename.as_deref(), Some(files::size(self.tx, old.id)?))
            }
            None => (None, None),
        };
        let (agent, at) = match &new.told {
            Some(told) => (&told.agent, told.at),
            None => (&self.agent, Moment::now()),
        };
        self.tx
            .prepare_cached(
                "INSERT INTO line
                   (subject, label, text, why, unfinished, person, agent, at, change, filename, file)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )?
            .execute(params![
                shortened(one_line(new.subject), self.longest_subject()),
                shortened(one_line(new.label), NAME),
                new.text,
                new.why.filter(|why| !why.is_empty()),
                new.unfinished,
                self.viewer.person,
                agent,
                at,
                self.change()?,
                filename.map(one_line),
                size.map(ZeroBlob),
            ])?;
        let id = LineId(self.tx.last_insert_rowid());
        match new.file {
            Some(Attached::Upload { content, .. }) => files::fill(self.tx, id, content)?,
            Some(Attached::From(old)) => files::copy(self.tx, old.id, id)?,
            None => {}
        }
        index::add(self.tx, id)?;
        self.end(id, ends)?;
        Ok(id)
    }

    // Reading the view again after each of many notes would take as long as all before it.
    pub(crate) fn add_without_refresh(
        &mut self,
        new: &NewLine<'_>,
        ends: Option<LineId>,
    ) -> rusqlite::Result<LineId> {
        self.put(new, ends.as_slice())
    }

    // The save of this writing, once it has added or forgotten something.
    pub(crate) fn made(&self) -> Option<ChangeId> {
        self.change.get().copied()
    }

    fn end(&self, by: LineId, olds: &[LineId]) -> rusqlite::Result<()> {
        let mut insert = self
            .tx
            .prepare_cached("INSERT OR IGNORE INTO ending (line, by) VALUES (?1, ?2)")?;
        for &old in olds {
            insert.execute(params![old, by])?;
        }
        Ok(())
    }

    pub(crate) fn forget(&mut self, lines: &[LineId]) -> rusqlite::Result<()> {
        let change = self.change()?;
        for &line in lines {
            self.tx
                .prepare_cached(
                    "UPDATE line SET forgotten_by = ?1
                     WHERE id = ?2 AND NOT EXISTS (
                       SELECT 1 FROM change
                       WHERE change.id = line.forgotten_by AND change.undone_at IS NULL)",
                )?
                .execute(params![change, line])?;
        }
        self.refresh()
    }

    pub(crate) fn erase(&mut self, lines: &[LineId]) -> rusqlite::Result<()> {
        for &line in lines {
            erase(self.tx, line)?;
        }
        // A name leaves with the last line on it.
        self.tx.execute(
            "DELETE FROM connection_subject WHERE NOT EXISTS (
               SELECT 1 FROM line
               WHERE line.subject = connection_subject.subject
                  OR substr(line.subject, 1, length(connection_subject.subject) + 1)
                     = connection_subject.subject || '/')",
            [],
        )?;
        self.erased = true;
        self.refresh()
    }

    fn longest_subject(&self) -> usize {
        if self.agent == IMPORT { PATH } else { NAME }
    }

    pub(crate) fn rename(&mut self, from: &str, to: &str) -> rusqlite::Result<()> {
        let to = shortened(one_line(to), NAME);
        let lines: Vec<LineId> = self
            .view
            .said()
            .filter(|line| line.subject == from && !line.is_note())
            .map(|line| line.id)
            .collect();
        for line in lines {
            index::remove(self.tx, line)?;
            self.tx
                .prepare_cached("UPDATE line SET subject = ?1 WHERE id = ?2")?
                .execute(params![to, line])?;
            index::add(self.tx, line)?;
        }
        // Whoever was limited to the old name follows it, but not into what stood there before.
        if self.view.said().any(|line| line.subject == to) {
            self.tx
                .prepare_cached("DELETE FROM connection_subject WHERE subject = ?1")?
                .execute([from])?;
        } else {
            self.tx
                .prepare_cached("UPDATE connection_subject SET subject = ?2 WHERE subject = ?1")?
                .execute(params![from, to])?;
        }
        self.refresh()
    }

    // Somebody else's save can be undone only if it holds nothing of theirs that is private.
    pub(crate) fn turn(&mut self, id: ChangeId, to: Turn) -> rusqlite::Result<bool> {
        if !self.view.may_turn(id) {
            return Ok(false);
        }
        let undone_at = match to {
            Turn::Undone => Some(Moment::now()),
            Turn::Standing => None,
        };
        self.tx
            .prepare_cached("UPDATE change SET undone_at = ?1 WHERE id = ?2")?
            .execute(params![undone_at, id])?;
        self.refresh()?;
        Ok(true)
    }
}

fn view_of(db: &Connection, viewer: &Viewer, earlier: &Snapshot) -> rusqlite::Result<View> {
    Ok(View {
        viewer: viewer.clone(),
        snapshot: Arc::new(Snapshot::load(db, earlier)?),
    })
}

pub(super) fn text_of(db: &Connection, line: &Line) -> rusqlite::Result<String> {
    if !line.is_note() {
        return Ok(line.text.clone());
    }
    db.prepare_cached("SELECT text FROM line WHERE id = ?1")?
        .query_row([line.id], |row| row.get(0))
}

pub(crate) fn erase_private(db: &Connection, person: PersonId) -> rusqlite::Result<()> {
    let lines: Vec<LineId> = db
        .prepare_cached("SELECT id FROM line WHERE person = ?1 AND subject = ?2")?
        .query_map(params![person, ME], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in lines {
        erase(db, id)?;
    }
    Ok(())
}

pub(super) fn erase(db: &Connection, id: LineId) -> rusqlite::Result<()> {
    index::remove(db, id)?;
    // What stood before the erased line now leads to what came after it.
    db.prepare_cached(
        "INSERT OR IGNORE INTO ending (line, by, wrong)
         SELECT before.line, after.by, before.wrong
         FROM ending AS before
         JOIN ending AS after ON after.line = before.by
         WHERE before.by = ?1",
    )?
    .execute([id])?;
    // An undone line had let go of what it ended, and must not take hold of it again by leaving.
    db.prepare_cached(
        "DELETE FROM ending
         WHERE line = ?1 OR (by = ?1 AND EXISTS (
           SELECT 1
           FROM line
           JOIN change ON change.id = line.change
           WHERE line.id = ?1 AND change.undone_at IS NOT NULL
         ))",
    )?
    .execute([id])?;
    db.prepare_cached("DELETE FROM line WHERE id = ?1")?
        .execute([id])?;
    Ok(())
}
