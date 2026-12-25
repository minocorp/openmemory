use std::fs::File;
use std::ops::Deref;
use std::sync::Arc;

use rusqlite::types::{Assign, FromSql, FromSqlResult, ToSql, ValueRef};

use crate::clock::Moment;
use crate::memory::words::spelled;

macro_rules! id {
    ($name:ident) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub(crate) struct $name(pub(crate) i64);

        impl std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0.fmt(formatter)
            }
        }

        impl ToSql for $name {
            fn to_sql(&self, column: Assign) -> rusqlite::Result<()> {
                self.0.to_sql(column)
            }
        }

        impl FromSql for $name {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                i64::column_result(value).map(Self)
            }
        }
    };
}

id!(LineId);
id!(ChangeId);
id!(PersonId);

pub(crate) const ME: &str = "me";
pub(crate) const TEAM: &str = "team";
pub(crate) const WEB: &str = "web";
pub(crate) const IMPORT: &str = "import";
// The two subjects that mean something, however they are written. What stands below "me" is as private.
pub(crate) fn reserved(subject: &str) -> Option<&'static str> {
    match spelled(subject).split('/').next() {
        Some(ME) => Some(ME),
        Some(TEAM) if !subject.contains('/') => Some(TEAM),
        _ => None,
    }
}

// What a line says once something ended on a page and nothing took its place.
pub(crate) const ENDED: &str = "no longer true";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Now,
    Over,
    // Saved wrong and corrected since, so it was never true.
    Wrong,
    Removed,
}

// Shared by every snapshot that holds the line.
#[derive(Debug)]
pub(crate) struct Fixed {
    pub(crate) id: LineId,
    pub(crate) subject: String,
    pub(crate) label: String,
    // Empty for a note: it can be large, so it stays on disk until somebody reads it.
    pub(crate) text: String,
    pub(crate) why: Option<String>,
    pub(crate) unfinished: bool,
    pub(crate) person: PersonId,
    pub(crate) agent: Arc<str>,
    pub(crate) at: Moment,
    pub(crate) change: ChangeId,
    pub(crate) filename: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct Line {
    pub(super) fixed: Arc<Fixed>,
    pub(crate) forgotten_by: Option<ChangeId>,
    pub(crate) state: State,
    pub(super) ended: Vec<LineId>,
    pub(super) enders: Vec<LineId>,
}

impl Deref for Line {
    type Target = Fixed;

    fn deref(&self) -> &Fixed {
        &self.fixed
    }
}

impl Line {
    pub(crate) fn is_note(&self) -> bool {
        &*self.agent == IMPORT
    }

    pub(crate) fn only_ends(&self) -> bool {
        &*self.agent == WEB && self.text == ENDED
    }

    pub(crate) fn is_now(&self) -> bool {
        self.state == State::Now
    }

    pub(crate) fn is_past(&self) -> bool {
        matches!(self.state, State::Over | State::Wrong)
    }

    pub(crate) fn is_private(&self) -> bool {
        self.subject == ME
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Change {
    pub(crate) id: ChangeId,
    pub(crate) person: PersonId,
    pub(crate) agent: Arc<str>,
    pub(crate) at: Moment,
    pub(crate) undone: bool,
}

#[derive(Debug, Default)]
pub(crate) struct NewLine<'a> {
    pub(crate) subject: &'a str,
    pub(crate) label: &'a str,
    pub(crate) text: &'a str,
    pub(crate) why: Option<&'a str>,
    pub(crate) unfinished: bool,
    pub(crate) file: Option<Attached<'a>>,
    // For a line that comes from another memory; otherwise it is told here and now.
    pub(crate) told: Option<Told>,
}

#[derive(Debug, Clone)]
pub(crate) struct Told {
    pub(crate) agent: String,
    pub(crate) at: Moment,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Attached<'a> {
    Upload { name: &'a str, content: &'a File },
    // The file of an earlier line, for a correction of it.
    From(&'a Line),
}
