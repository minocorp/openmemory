use axum::extract::{FromRequestParts, OptionalFromRequestParts, Request, State};
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use jiff::SignedDuration;
use rusqlite::{Connection, OptionalExtension, params};

use crate::access::secret::Secret;
use crate::app::App;
use crate::clock::Moment;
use crate::failure::Failure;
use crate::memory::{PersonId, Viewer};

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
    db.execute(
        "DELETE FROM browser WHERE used_at <= ?1",
        [Moment::days_ago(DAYS)],
    )?;
    Ok(())
}

pub(crate) fn sign_out(app: &App, db: &Connection, headers: &HeaderMap) -> rusqlite::Result<()> {
    if let Some(token) = presented(app, headers) {
        db.execute("DELETE FROM browser WHERE token_hash = ?1", [token.hash()])?;
    }
    Ok(())
}

// A lost device loses its passkey, and must not stay signed in either.
pub(crate) fn sign_out_elsewhere(
    app: &App,
    db: &Connection,
    headers: &HeaderMap,
    person: PersonId,
) -> rusqlite::Result<()> {
    let here = presented(app, headers).map(|token| token.hash());
    db.execute(
        "DELETE FROM browser WHERE person = ?1 AND token_hash IS NOT ?2",
        params![person, here],
    )?;
    Ok(())
}

pub(crate) fn cookie(app: &App, token: &Secret) -> String {
    set_cookie(app, token.expose(), DAYS * 24 * 3600)
}

pub(crate) fn no_cookie(app: &App) -> String {
    set_cookie(app, "", 0)
}

// A browser takes a __Host- cookie only from this very host, over https.
fn cookie_name(app: &App) -> &'static str {
    if app.config().public_url.is_https() {
        "__Host-session"
    } else {
        "openmemory"
    }
}

fn set_cookie(app: &App, value: &str, seconds: i64) -> String {
    let name = cookie_name(app);
    let secure = if app.config().public_url.is_https() {
        "; Secure"
    } else {
        ""
    };
    format!("{name}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={seconds}{secure}")
}

fn presented(app: &App, headers: &HeaderMap) -> Option<Secret> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == cookie_name(app))
        .map(|(_, token)| Secret::given(token))
}

// The 90 days count from the last visit, so the browser has to hear of each one.
pub(crate) async fn keep_signed_in(
    State(app): State<App>,
    request: Request,
    next: Next,
) -> Response {
    let token = (request.method() == Method::GET)
        .then(|| presented(&app, request.headers()))
        .flatten();
    let mut response = next.run(request).await;
    if let Some(token) = token
        && response.status() == StatusCode::OK
        && !response.headers().contains_key(SET_COOKIE)
        && let Ok(value) = HeaderValue::from_str(&cookie(&app, &token))
    {
        response.headers_mut().insert(SET_COOKIE, value);
    }
    response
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

async fn signed_in(parts: &Parts, app: &App) -> Result<Option<Visitor>, Failure> {
    let Some(token) = presented(app, &parts.headers) else {
        return Ok(None);
    };
    app.run(move |app| visitor(app, &token)).await
}

impl FromRequestParts<App> for Visitor {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self, Response> {
        signed_in(parts, app)
            .await
            .map_err(IntoResponse::into_response)?
            .ok_or_else(|| Redirect::to("/sign-in").into_response())
    }
}

impl OptionalFromRequestParts<App> for Visitor {
    type Rejection = Failure;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Option<Self>, Failure> {
        signed_in(parts, app).await
    }
}
