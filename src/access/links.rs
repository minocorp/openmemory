use jiff::SignedDuration;
use rusqlite::{Connection, OptionalExtension, params};

use crate::access::secret::Secret;
use crate::clock::Moment;
use crate::config::Config;
use crate::memory::PersonId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    Owner,
    Invitation,
    SignIn(PersonId),
    Machine(PersonId),
}

impl Purpose {
    fn parts(self) -> (&'static str, Option<PersonId>) {
        match self {
            Self::Owner => ("owner", None),
            Self::Invitation => ("invitation", None),
            Self::SignIn(person) => ("sign-in", Some(person)),
            Self::Machine(person) => ("machine", Some(person)),
        }
    }

    pub(crate) fn lifetime(self) -> SignedDuration {
        match self {
            Self::Owner | Self::SignIn(_) => SignedDuration::from_hours(24),
            Self::Invitation => SignedDuration::from_hours(7 * 24),
            Self::Machine(_) => SignedDuration::from_mins(15),
        }
    }
}

pub(crate) fn url(config: &Config, token: &Secret) -> String {
    config.public_url.join(&format!("/link/{}", token.expose()))
}

pub(super) fn remove_expired(db: &Connection) -> rusqlite::Result<()> {
    db.execute("DELETE FROM link WHERE expires_at <= ?1", [Moment::now()])?;
    Ok(())
}

pub(crate) fn make(db: &Connection, purpose: Purpose) -> rusqlite::Result<Secret> {
    let token = Secret::new();
    let (kind, person) = purpose.parts();
    if let Purpose::SignIn(person) = purpose {
        db.execute(
            "DELETE FROM link WHERE purpose = 'sign-in' AND person = ?1",
            [person],
        )?;
    }
    db.execute(
        "INSERT INTO link (hash, purpose, person, expires_at) VALUES (?1, ?2, ?3, ?4)",
        params![
            token.hash(),
            kind,
            person,
            Moment::now().plus(purpose.lifetime())
        ],
    )?;
    Ok(token)
}

pub(crate) fn find(db: &Connection, token: &Secret) -> rusqlite::Result<Option<Purpose>> {
    let found = db
        .query_row(
            "SELECT link.purpose, link.person
             FROM link
             LEFT JOIN person ON person.id = link.person
             WHERE link.hash = ?1 AND link.expires_at > ?2 AND person.removed_at IS NULL",
            params![token.hash(), Moment::now()],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<PersonId>>(1)?)),
        )
        .optional()?;
    Ok(
        found.and_then(|(kind, person)| match (kind.as_str(), person) {
            ("owner", None) => Some(Purpose::Owner),
            ("invitation", None) => Some(Purpose::Invitation),
            ("sign-in", Some(person)) => Some(Purpose::SignIn(person)),
            ("machine", Some(person)) => Some(Purpose::Machine(person)),
            _ => None,
        }),
    )
}

// Call inside a write: a link is used up in the same step as what it allows.
pub(crate) fn take(db: &Connection, token: &Secret) -> rusqlite::Result<Option<Purpose>> {
    let found = find(db, token)?;
    if found.is_some() {
        db.execute("DELETE FROM link WHERE hash = ?1", [token.hash()])?;
    }
    Ok(found)
}

pub(crate) fn invitations(db: &Connection) -> rusqlite::Result<i64> {
    db.query_row(
        "SELECT count(*) FROM link WHERE purpose = 'invitation' AND expires_at > ?1",
        [Moment::now()],
        |row| row.get(0),
    )
}

pub(crate) fn cancel_invitations(db: &Connection) -> rusqlite::Result<usize> {
    db.execute("DELETE FROM link WHERE purpose = 'invitation'", [])
}
