use std::cell::OnceCell;
use std::sync::Arc;

use rusqlite::blob::ZeroBlob;
use rusqlite::{Connection, params};

use crate::clock::Moment;
use crate::memory::files::{self, unreadable};
use crate::memory::line::{Attached, ChangeId, Line, LineId, NewLine};
use crate::memory::snapshot::Snapshot;
use crate::memory::view::{View, Viewer};
use crate::memory::words::tokenized;

#[derive(Debug)]
pub(crate) struct Writing<'tx> {
    tx: &'tx Connection,
    viewer: Viewer,
    agent: String,
    change: OnceCell<ChangeId>,
    view: View,
    pub(super) erased: bool,
}

impl<'tx> Writing<'tx> {
    pub(super) fn begin(
        tx: &'tx Connection,
        viewer: &Viewer,
        agent: &str,
    ) -> rusqlite::Result<Self> {
        Ok(Self {
            tx,
            viewer: viewer.clone(),
            agent: agent.to_owned(),
            change: OnceCell::new(),
            view: look(tx, viewer)?,
            erased: false,
        })
    }

    pub(crate) fn view(&self) -> &View {
        &self.view
    }

    pub(crate) fn text(&self, line: &Line) -> rusqlite::Result<String> {
        text_of(self.tx, line)
    }

    fn look_again(&mut self) -> rusqlite::Result<()> {
        self.view = look(self.tx, &self.viewer)?;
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
        self.look_again()?;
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
        self.tx
            .prepare_cached(
                "INSERT INTO line
                   (subject, label, text, why, unfinished, person, agent, at, change, filename, file)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            )?
            .execute(params![
                new.subject,
                new.label,
                new.text,
                new.why.filter(|why| !why.is_empty()),
                new.unfinished,
                self.viewer.person,
                self.agent,
                Moment::now(),
                self.change()?,
                filename,
                size.map(ZeroBlob),
            ])?;
        let id = LineId(self.tx.last_insert_rowid());
        match new.file {
            Some(Attached::Upload { content, .. }) => files::fill(self.tx, id, content)?,
            Some(Attached::From(old)) => files::copy(self.tx, old.id, id)?,
            None => {}
        }
        index(self.tx, id)?;
        self.end(id, ends)?;
        Ok(id)
    }

    // A note of many: the view is not read again, which would take as long as all before it.
    pub(crate) fn bring(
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

    pub(crate) fn end_with(&mut self, by: LineId, olds: &[LineId]) -> rusqlite::Result<()> {
        self.end(by, olds)?;
        self.look_again()
    }

    pub(crate) fn forget(&mut self, lines: &[LineId]) -> rusqlite::Result<()> {
        let change = self.change()?;
        for &line in lines {
            self.tx
                .prepare_cached("UPDATE line SET forgotten_by = ?1 WHERE id = ?2")?
                .execute(params![change, line])?;
        }
        self.look_again()
    }

    pub(crate) fn erase(&mut self, lines: &[LineId]) -> rusqlite::Result<()> {
        for &line in lines {
            erase(self.tx, line)?;
        }
        self.erased = true;
        self.look_again()
    }

    pub(crate) fn rename(&mut self, from: &str, to: &str) -> rusqlite::Result<()> {
        let lines: Vec<LineId> = self
            .view
            .said()
            .filter(|line| line.subject == from && !line.is_note())
            .map(|line| line.id)
            .collect();
        for line in lines {
            unindex(self.tx, line)?;
            self.tx
                .prepare_cached("UPDATE line SET subject = ?1 WHERE id = ?2")?
                .execute(params![to, line])?;
            index(self.tx, line)?;
        }
        self.look_again()
    }

    // Somebody else's save can be undone only if it holds nothing of theirs that is private.
    pub(crate) fn toggle(&mut self, id: ChangeId) -> rusqlite::Result<bool> {
        if !self.view.may_toggle(id) {
            return Ok(false);
        }
        self.tx
            .prepare_cached(
                "UPDATE change
                 SET undone_at = CASE WHEN undone_at IS NULL THEN ?1 END
                 WHERE id = ?2",
            )?
            .execute(params![Moment::now(), id])?;
        self.look_again()?;
        Ok(true)
    }
}

fn look(db: &Connection, viewer: &Viewer) -> rusqlite::Result<View> {
    Ok(View {
        viewer: viewer.clone(),
        snapshot: Arc::new(Snapshot::load(db)?),
    })
}

pub(super) fn text_of(db: &Connection, line: &Line) -> rusqlite::Result<String> {
    if !line.is_note() {
        return Ok(line.text.clone());
    }
    db.prepare_cached("SELECT text FROM line WHERE id = ?1")?
        .query_row([line.id], |row| row.get(0))
}

type Indexed = (String, String, String);

fn indexed(db: &Connection, id: LineId) -> rusqlite::Result<Indexed> {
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

fn index(db: &Connection, id: LineId) -> rusqlite::Result<()> {
    let (subject, label, body) = indexed(db, id)?;
    db.prepare_cached("INSERT INTO word (rowid, subject, label, body) VALUES (?1, ?2, ?3, ?4)")?
        .execute(params![id, subject, label, body])?;
    Ok(())
}

// A contentless index forgets a row only when it is given the same words again.
fn unindex(db: &Connection, id: LineId) -> rusqlite::Result<()> {
    let (subject, label, body) = indexed(db, id)?;
    db.prepare_cached(
        "INSERT INTO word (word, rowid, subject, label, body) VALUES ('delete', ?1, ?2, ?3, ?4)",
    )?
    .execute(params![id, subject, label, body])?;
    Ok(())
}

pub(super) fn erase(db: &Connection, id: LineId) -> rusqlite::Result<()> {
    unindex(db, id)?;
    db.prepare_cached("DELETE FROM ending WHERE line = ?1")?
        .execute([id])?;
    db.prepare_cached("DELETE FROM line WHERE id = ?1")?
        .execute([id])?;
    Ok(())
}
