use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use rusqlite::{Connection, OptionalExtension, params};

use crate::access::secret::Secret;
use crate::agent::Caller;
use crate::app::App;
use crate::clock::Moment;
use crate::memory::{PersonId, Viewer};

pub(crate) struct NewConnection<'a> {
    pub(crate) person: PersonId,
    pub(crate) agent: &'a str,
    pub(crate) place: &'a str,
}

pub(crate) fn add(db: &Connection, new: &NewConnection<'_>) -> rusqlite::Result<Secret> {
    let token = Secret::new();
    db.prepare_cached(
        "INSERT INTO connection (person, agent, place, token_hash, made_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
    )?
    .execute(params![
        new.person,
        new.agent,
        new.place,
        token.hash(),
        Moment::now()
    ])?;
    Ok(token)
}

// Stub until the access builder's work is merged.
pub(crate) fn renew(db: &Connection, new: &NewConnection<'_>) -> rusqlite::Result<Secret> {
    db.execute(
        "DELETE FROM connection
         WHERE person = ?1 AND agent = ?2 AND place = ?3 AND token_hash IS NOT NULL",
        params![new.person, new.agent, new.place],
    )?;
    add(db, new)
}

pub(crate) fn caller(db: &Connection, token: &Secret) -> rusqlite::Result<Option<Caller>> {
    let found = db
        .prepare_cached(
            "SELECT connection.id, connection.person, connection.agent, connection.limited
             FROM connection
             JOIN person ON person.id = connection.person
             WHERE connection.token_hash = ?1 AND person.removed_at IS NULL",
        )?
        .query_row([token.hash()], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, PersonId>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, bool>(3)?,
            ))
        })
        .optional()?;
    let Some((id, person, agent, limited)) = found else {
        return Ok(None);
    };
    let limits = limited.then(|| subjects(db, id)).transpose()?;
    Ok(Some(Caller {
        viewer: Viewer { person, limits },
        agent,
    }))
}

fn subjects(db: &Connection, connection: i64) -> rusqlite::Result<Vec<String>> {
    db.prepare_cached("SELECT subject FROM connection_subject WHERE connection = ?1")?
        .query_map([connection], |row| row.get(0))?
        .collect()
}

impl FromRequestParts<App> for Caller {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Response> {
        let token = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split_once(' '))
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
            .map(|(_, token)| Secret::given(token.trim()));
        let Some(token) = token else {
            return Err(axum::http::StatusCode::UNAUTHORIZED.into_response());
        };
        app.run(move |app| caller(&app.db().read(), &token))
            .await
            .map_err(IntoResponse::into_response)?
            .ok_or_else(|| axum::http::StatusCode::UNAUTHORIZED.into_response())
    }
}
