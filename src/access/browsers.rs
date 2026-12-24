use axum::extract::FromRequestParts;
use axum::http::header::COOKIE;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Redirect, Response};
use jiff::SignedDuration;
use rusqlite::{Connection, OptionalExtension, params};

use crate::access::secret::Secret;
use crate::app::App;
use crate::clock::Moment;
use crate::memory::{PersonId, Viewer};

const COOKIE_NAME: &str = "openmemory";
const DAYS: i64 = 90;

#[derive(Debug, Clone)]
pub(crate) struct Visitor {
    pub(crate) viewer: Viewer,
    pub(crate) owner: bool,
}

pub(crate) fn sign_in(db: &Connection, person: PersonId) -> rusqlite::Result<Secret> {
    let token = Secret::new();
    db.prepare_cached(
        "INSERT INTO browser (token_hash, person, made_at, used_at) VALUES (?1, ?2, ?3, ?3)",
    )?
    .execute(params![token.hash(), person, Moment::now()])?;
    Ok(token)
}

pub(super) fn remove_expired(db: &Connection) -> rusqlite::Result<()> {
    db.prepare_cached("DELETE FROM browser WHERE used_at <= ?1")?
        .execute([Moment::days_ago(DAYS)])?;
    Ok(())
}

pub(crate) fn cookie(app: &App, token: &Secret) -> String {
    let secure = if app.config().public_url.is_local() {
        ""
    } else {
        "; Secure"
    };
    format!(
        "{COOKIE_NAME}={}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}{secure}",
        token.expose(),
        DAYS * 24 * 3600
    )
}

fn visitor(app: &App, token: &Secret) -> rusqlite::Result<Option<Visitor>> {
    let hash = token.hash();
    let found = app
        .db()
        .read()
        .prepare_cached(
            "SELECT person.id, person.owner, browser.used_at
             FROM browser
             JOIN person ON person.id = browser.person
             WHERE browser.token_hash = ?1 AND browser.used_at > ?2 AND person.removed_at IS NULL",
        )?
        .query_row(params![hash, Moment::days_ago(DAYS)], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get::<_, Moment>(2)?))
        })
        .optional()?;
    let Some((person, owner, used_at)) = found else {
        return Ok(None);
    };
    if Moment::now().since(used_at) > SignedDuration::from_hours(1) {
        app.db().write(|tx| {
            tx.prepare_cached("UPDATE browser SET used_at = ?1 WHERE token_hash = ?2")?
                .execute(params![Moment::now(), hash])
        })?;
    }
    Ok(Some(Visitor {
        viewer: Viewer {
            person,
            limits: None,
        },
        owner,
    }))
}

impl FromRequestParts<App> for Visitor {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Response> {
        let token = parts
            .headers
            .get_all(COOKIE)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .find(|(name, _)| *name == COOKIE_NAME)
            .map(|(_, token)| Secret::given(token));
        let Some(token) = token else {
            return Err(Redirect::to("/sign-in").into_response());
        };
        app.run(move |app| visitor(app, &token))
            .await
            .map_err(IntoResponse::into_response)?
            .ok_or_else(|| Redirect::to("/sign-in").into_response())
    }
}
