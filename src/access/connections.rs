use axum::extract::FromRequestParts;
use axum::http::header::{AUTHORIZATION, WWW_AUTHENTICATE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use jiff::SignedDuration;
use rusqlite::{Connection, OptionalExtension, params};

use crate::access::secret::Secret;
use crate::agent::Caller;
use crate::app::App;
use crate::clock::Moment;
use crate::memory::{IMPORT, PersonId, Viewer, WEB};

pub(crate) struct NewConnection<'a> {
    pub(crate) person: PersonId,
    pub(crate) agent: &'a str,
    pub(crate) place: &'a str,
}

#[derive(Debug)]
pub(crate) struct Listed {
    pub(crate) id: i64,
    pub(crate) agent: String,
    pub(crate) place: String,
    pub(crate) chat_app: bool,
    pub(crate) limits: Option<Vec<String>>,
    pub(crate) used_at: Option<Moment>,
}

// Two names say where a line came from when no agent saved it, and no agent may take them.
fn free_name(agent: &str) -> String {
    if [IMPORT, WEB]
        .iter()
        .any(|taken| agent.eq_ignore_ascii_case(taken))
    {
        format!("{agent} app")
    } else {
        agent.to_owned()
    }
}

// One agent on one machine has one fixed token, so connecting again does not pile up.
pub(crate) fn issue_fixed_token(
    db: &Connection,
    new: &NewConnection<'_>,
) -> rusqlite::Result<Secret> {
    let old: Vec<i64> = db
        .prepare_cached(
            "SELECT id FROM connection
             WHERE person = ?1 AND agent = ?2 AND place = ?3 AND token_hash IS NOT NULL",
        )?
        .query_map(params![new.person, new.agent, new.place], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut limits = None;
    for id in old {
        limits = limits.or(limits_of(db, id)?);
        db.execute("DELETE FROM connection WHERE id = ?1", [id])?;
    }
    let token = Secret::new();
    insert(db, new, Some(&token.hash()), None)?;
    limit(db, new.person, db.last_insert_rowid(), limits.as_deref())?;
    Ok(token)
}

pub(crate) fn authorize(
    db: &Connection,
    new: &NewConnection<'_>,
    client: &str,
) -> rusqlite::Result<i64> {
    insert(db, new, None, Some(client))?;
    Ok(db.last_insert_rowid())
}

// An approval that never led to a sign-in, or one nobody renewed, leaves nothing behind.
pub(crate) fn forget_unfinished(db: &Connection) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM connection
         WHERE client IS NOT NULL
           AND id NOT IN (SELECT connection FROM refresh_token WHERE expires_at > ?1)
           AND id NOT IN (SELECT connection FROM code WHERE expires_at > ?1 AND used_at IS NULL)",
        [Moment::now()],
    )?;
    Ok(())
}

fn insert(
    db: &Connection,
    new: &NewConnection<'_>,
    token_hash: Option<&str>,
    client: Option<&str>,
) -> rusqlite::Result<()> {
    db.prepare_cached(
        "INSERT INTO connection (person, agent, place, token_hash, client, made_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?
    .execute(params![
        new.person,
        free_name(new.agent),
        new.place,
        token_hash,
        client,
        Moment::now()
    ])?;
    Ok(())
}

pub(crate) struct Found {
    id: i64,
    stale: bool,
    caller: Caller,
}

pub(crate) fn caller(db: &Connection, token: &Secret) -> rusqlite::Result<Option<Found>> {
    let found = db
        .prepare_cached(
            "SELECT connection.id, connection.person, connection.agent, connection.used_at
             FROM connection
             JOIN person ON person.id = connection.person
             WHERE (connection.token_hash = ?1 OR connection.id =
                      (SELECT connection FROM access_token WHERE hash = ?1 AND expires_at > ?2))
               AND connection.removed_at IS NULL AND person.removed_at IS NULL",
        )?
        .query_row(params![token.hash(), Moment::now()], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, PersonId>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<Moment>>(3)?,
            ))
        })
        .optional()?;
    let Some((id, person, agent, used_at)) = found else {
        return Ok(None);
    };
    Ok(Some(Found {
        id,
        stale: used_at.is_none_or(|used| Moment::now().since(used) >= SignedDuration::from_mins(1)),
        caller: Caller {
            viewer: Viewer {
                person,
                limits: limits_of(db, id)?,
            },
            agent,
        },
    }))
}

// The names of the agents a person has connected, the first one first.
pub(crate) fn agents_of(db: &Connection, person: PersonId) -> rusqlite::Result<Vec<String>> {
    db.prepare_cached(
        "SELECT agent FROM connection WHERE person = ?1 AND removed_at IS NULL
         GROUP BY agent ORDER BY min(id)",
    )?
    .query_map([person], |row| row.get(0))?
    .collect()
}

fn limits_of(db: &Connection, id: i64) -> rusqlite::Result<Option<Vec<String>>> {
    let limited: bool = db
        .prepare_cached("SELECT limited FROM connection WHERE id = ?1")?
        .query_row([id], |row| row.get(0))?;
    limited
        .then(|| {
            db.prepare_cached(
                "SELECT subject FROM connection_subject WHERE connection = ?1 ORDER BY subject",
            )?
            .query_map([id], |row| row.get(0))?
            .collect()
        })
        .transpose()
}

pub(crate) fn list(db: &Connection, person: PersonId) -> rusqlite::Result<Vec<Listed>> {
    let mut listed: Vec<Listed> = db
        .prepare_cached(
            "SELECT id, agent, place, client IS NOT NULL, used_at
             FROM connection
             WHERE person = ?1 AND removed_at IS NULL
             ORDER BY agent, place, id",
        )?
        .query_map([person], |row| {
            Ok(Listed {
                id: row.get(0)?,
                agent: row.get(1)?,
                place: row.get(2)?,
                chat_app: row.get(3)?,
                used_at: row.get(4)?,
                limits: None,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    for connection in &mut listed {
        connection.limits = limits_of(db, connection.id)?;
    }
    Ok(listed)
}

// The person is part of every change, so nobody touches a connection of somebody else.
pub(crate) fn rename(
    db: &Connection,
    person: PersonId,
    id: i64,
    agent: &str,
) -> rusqlite::Result<bool> {
    let changed = db.execute(
        "UPDATE connection SET agent = ?1 WHERE id = ?2 AND person = ?3 AND removed_at IS NULL",
        params![free_name(agent), id, person],
    )?;
    Ok(changed > 0)
}

pub(crate) fn limit(
    db: &Connection,
    person: PersonId,
    id: i64,
    subjects: Option<&[String]>,
) -> rusqlite::Result<bool> {
    let changed = db.execute(
        "UPDATE connection SET limited = ?1 WHERE id = ?2 AND person = ?3 AND removed_at IS NULL",
        params![subjects.is_some(), id, person],
    )?;
    if changed == 0 {
        return Ok(false);
    }
    db.execute("DELETE FROM connection_subject WHERE connection = ?1", [id])?;
    for subject in subjects.unwrap_or_default() {
        db.execute(
            "INSERT OR IGNORE INTO connection_subject (connection, subject) VALUES (?1, ?2)",
            params![id, subject],
        )?;
    }
    Ok(true)
}

// A chat app is gone with all it signs in with. A fixed token is remembered, and refused.
pub(crate) fn disconnect(db: &Connection, person: PersonId, id: i64) -> rusqlite::Result<bool> {
    let app = db.execute(
        "DELETE FROM connection WHERE id = ?1 AND person = ?2 AND client IS NOT NULL",
        params![id, person],
    )?;
    let machine = db.execute(
        "UPDATE connection SET removed_at = ?3
         WHERE id = ?1 AND person = ?2 AND removed_at IS NULL",
        params![id, person, Moment::now()],
    )?;
    Ok(app + machine > 0)
}

// The machine that holds a fixed token takes its own connection away.
pub(crate) fn disconnect_holder(db: &Connection, token: &Secret) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE connection SET removed_at = ?2 WHERE token_hash = ?1 AND removed_at IS NULL",
        params![token.hash(), Moment::now()],
    )?;
    Ok(())
}

pub(crate) fn disconnected(db: &Connection, token: &Secret) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS (SELECT 1 FROM connection
                        WHERE token_hash = ?1 AND removed_at IS NOT NULL)",
        [token.hash()],
        |row| row.get(0),
    )
}

fn use_token(app: &App, token: &Secret) -> rusqlite::Result<Option<Caller>> {
    let found = caller(&app.db().read(), token)?;
    let Some(found) = found else {
        return Ok(None);
    };
    if found.stale {
        app.db().write(|tx| {
            tx.prepare_cached("UPDATE connection SET used_at = ?1 WHERE id = ?2")?
                .execute(params![Moment::now(), found.id])
        })?;
    }
    Ok(Some(found.caller))
}

// RFC 9728: the client learns from this header where to start signing in.
fn challenge(app: &App, error: &str) -> Response {
    let metadata = app
        .config()
        .public_url
        .join("/.well-known/oauth-protected-resource/mcp");
    let value = format!(r#"Bearer {error}resource_metadata="{metadata}""#);
    let value =
        HeaderValue::from_str(&value).unwrap_or_else(|_| HeaderValue::from_static("Bearer"));
    (StatusCode::UNAUTHORIZED, [(WWW_AUTHENTICATE, value)]).into_response()
}

pub(crate) fn bearer(headers: &HeaderMap) -> Option<Secret> {
    headers
        .get(AUTHORIZATION)?
        .to_str()
        .ok()
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| Secret::given(token.trim()))
}

impl FromRequestParts<App> for Caller {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Response> {
        if !parts.headers.contains_key(AUTHORIZATION) {
            return Err(challenge(app, ""));
        }
        let Some(token) = bearer(&parts.headers) else {
            return Err(challenge(app, r#"error="invalid_token", "#));
        };
        app.run(move |app| use_token(app, &token))
            .await
            .map_err(IntoResponse::into_response)?
            .ok_or_else(|| challenge(app, r#"error="invalid_token", "#))
    }
}
