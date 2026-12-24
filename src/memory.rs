mod index;
mod line;
mod search;
mod secrets;
mod snapshot;
mod view;
mod words;
mod writing;

use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::params;

use crate::clock::Moment;
use crate::db::Db;

pub(crate) use line::{
    Change, ChangeId, IMPORT, Line, LineId, ME, NewLine, PersonId, State, TEAM, WEB,
};
pub(crate) use search::Hit;
pub(crate) use secrets::secret_in;
use snapshot::Snapshot;
pub(crate) use view::{Event, Past, View, Viewer};
pub(crate) use words::{composed, folder_name, spelled};
pub(crate) use writing::{Writing, erase_private};

const FORGOTTEN_DAYS: i64 = 30;

#[derive(Debug)]
pub(crate) struct Memory {
    db: Arc<Db>,
    watch: Mutex<rusqlite::Connection>,
    latest: Mutex<Option<(i64, Arc<Snapshot>)>>,
}

impl Memory {
    pub(crate) fn new(db: Arc<Db>, watch: rusqlite::Connection) -> rusqlite::Result<Self> {
        db.write(|tx| index::bring_up_to_date(tx))?;
        Ok(Self {
            db,
            watch: Mutex::new(watch),
            latest: Mutex::new(None),
        })
    }

    // The version moves whenever any other connection commits, also one of another process.
    fn snapshot(&self) -> rusqlite::Result<Arc<Snapshot>> {
        let watch = self.watch.lock().unwrap_or_else(PoisonError::into_inner);
        let version = watch.query_row("PRAGMA data_version", [], |row| row.get(0))?;
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((seen, snapshot)) = latest.as_ref()
            && *seen == version
        {
            return Ok(Arc::clone(snapshot));
        }
        let snapshot = Arc::new(Snapshot::load(&watch)?);
        *latest = Some((version, Arc::clone(&snapshot)));
        Ok(snapshot)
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

    pub(crate) fn file(&self, line: &Line) -> rusqlite::Result<Option<Vec<u8>>> {
        self.db
            .read()
            .prepare_cached("SELECT file FROM line WHERE id = ?1")?
            .query_row([line.id], |row| row.get(0))
    }

    pub(crate) fn write<T, E: From<rusqlite::Error>>(
        &self,
        viewer: &Viewer,
        agent: &str,
        work: impl FnOnce(&mut Writing<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        let (out, erased) = self.db.write(|tx| {
            let mut writing = Writing::begin(tx, viewer, agent)?;
            let out = work(&mut writing)?;
            Ok::<_, E>((out, writing.erased))
        })?;
        if erased {
            self.db.scrub()?;
        }
        Ok(out)
    }

    // What was forgotten can be brought back for a month, then it is deleted.
    pub(crate) fn empty_trash(&self) -> rusqlite::Result<()> {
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
