mod files;
mod index;
mod line;
mod search;
mod secrets;
mod snapshot;
mod view;
mod visits;
mod words;
mod writing;

use std::io::Write;
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::params;

use crate::clock::Moment;
use crate::db::Db;

pub(crate) use line::{
    Attached, Change, ChangeId, ENDED, IMPORT, Line, LineId, ME, NewLine, PersonId, State, TEAM,
    Told, WEB, reserved,
};
pub(crate) use search::Hit;
pub(crate) use secrets::secret_in;
use snapshot::Snapshot;
pub(crate) use view::{Event, View, Viewer};
pub(crate) use words::{clipped, composed, folder_name, one_line, shortened, spelled};
pub(crate) use writing::{NAME, PATH, Turn, Writing, erase_private};

const FORGOTTEN_DAYS: i64 = 30;
const READABLE_BYTES: u64 = 1024 * 1024;

#[derive(Debug)]
pub(crate) struct Memory {
    db: Arc<Db>,
    watch: Mutex<rusqlite::Connection>,
    latest: Mutex<(Option<i64>, Arc<Snapshot>)>,
}

impl Memory {
    pub(crate) fn new(db: Arc<Db>, watch: rusqlite::Connection) -> rusqlite::Result<Self> {
        db.write(|tx| index::bring_up_to_date(tx))?;
        Ok(Self {
            db,
            watch: Mutex::new(watch),
            latest: Mutex::default(),
        })
    }

    // The version moves whenever any other connection commits, also one of another process.
    fn snapshot(&self) -> rusqlite::Result<Arc<Snapshot>> {
        let watch = self.watch.lock().unwrap_or_else(PoisonError::into_inner);
        let version = watch.query_row("PRAGMA data_version", [], |row| row.get(0))?;
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        if latest.0 != Some(version) {
            // All of it is read as of one moment, also while somebody is saving.
            let moment = watch.unchecked_transaction()?;
            *latest = (Some(version), Arc::new(Snapshot::load(&moment, &latest.1)?));
        }
        Ok(Arc::clone(&latest.1))
    }

    pub(crate) fn view(&self, viewer: &Viewer) -> rusqlite::Result<View> {
        Ok(View {
            viewer: viewer.clone(),
            snapshot: self.snapshot()?,
        })
    }

    pub(crate) fn search<'a>(&self, view: &'a View, query: &str) -> rusqlite::Result<Vec<Hit<'a>>> {
        search::search(&self.db.read(), view, query)
    }

    pub(crate) fn text(&self, line: &Line) -> rusqlite::Result<String> {
        writing::text_of(&self.db.read(), line)
    }

    // One piece at a time, so that neither the memory nor a reader is held for a large file.
    pub(crate) fn copy_file(&self, line: LineId, out: &mut impl Write) -> std::io::Result<()> {
        files::read(&self.db, line, out)
    }

    // The file kept with a line, if it is text that an agent can read.
    pub(crate) fn file_text(&self, line: &Line) -> rusqlite::Result<Option<String>> {
        if line.filename.is_none() || files::size(&self.db.read(), line.id)? > READABLE_BYTES {
            return Ok(None);
        }
        let mut content = Vec::new();
        self.copy_file(line.id, &mut content)
            .map_err(files::unreadable)?;
        Ok(String::from_utf8(content).ok())
    }

    // When the person was here before, not counting the last half hour.
    pub(crate) fn visit(&self, person: PersonId) -> rusqlite::Result<Option<Moment>> {
        self.db.write(|tx| visits::visit(tx, person))
    }

    pub(crate) fn last_visit(&self, person: PersonId) -> rusqlite::Result<Option<Moment>> {
        visits::last_visit(&self.db.read(), person)
    }

    pub(crate) fn write<T, E: From<rusqlite::Error>>(
        &self,
        viewer: &Viewer,
        agent: &str,
        work: impl FnOnce(&mut Writing<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        let earlier = self.snapshot()?;
        let (out, erased) = self.db.write(|tx| {
            let mut writing = Writing::begin(tx, viewer, agent, &earlier)?;
            let out = work(&mut writing)?;
            Ok::<_, E>((out, writing.erased))
        })?;
        if erased {
            self.db.scrub()?;
        }
        Ok(out)
    }

    // What was forgotten can be brought back for a month, then it is deleted.
    pub(crate) fn delete_long_forgotten(&self) -> rusqlite::Result<()> {
        let erased = self.db.write(|tx| {
            let old: Vec<LineId> = tx
                .prepare_cached(
                    "SELECT line.id
                     FROM line
                     JOIN change ON change.id = line.forgotten_by
                     WHERE change.undone_at IS NULL AND change.at < ?1",
                )?
                .query_map(params![Moment::days_ago(FORGOTTEN_DAYS)], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            for &id in &old {
                writing::erase(tx, id)?;
            }
            Ok::<_, rusqlite::Error>(!old.is_empty())
        })?;
        if erased { self.db.scrub() } else { Ok(()) }
    }
}
