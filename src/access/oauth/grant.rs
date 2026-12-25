use axum::extract::State;
use axum::http::header::{AUTHORIZATION, PRAGMA};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Form, Json};
use jiff::SignedDuration;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;

use crate::access::oauth::issue::{Issued, issue, refresh_key, verifies};
use crate::access::oauth::{Code, registered, resource};
use crate::access::secret::Secret;
use crate::app::App;
use crate::clock::Moment;

// How long a refresh token may be shown again, for an answer that got lost.
const REPEAT: SignedDuration = SignedDuration::from_hours(24);

#[derive(Debug, Deserialize)]
pub(crate) struct TokenRequest {
    grant_type: Option<String>,
    client_id: Option<String>,
    code: Option<String>,
    redirect_uri: Option<String>,
    code_verifier: Option<String>,
    refresh_token: Option<String>,
    resource: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RevokeRequest {
    token: String,
    client_id: String,
}

pub(crate) async fn token(
    State(app): State<App>,
    headers: HeaderMap,
    Form(request): Form<TokenRequest>,
) -> Result<Response, Code> {
    if headers.contains_key(AUTHORIZATION) {
        return Err(Code::InvalidClient);
    }
    if request
        .resource
        .as_deref()
        .is_some_and(|asked| asked != resource(&app))
    {
        return Err(Code::InvalidTarget);
    }
    let issued = app
        .run(move |app| {
            // A refusal is an answer, not a failure: what was used up stays used up.
            app.db().write(|tx| match grant(tx, &request) {
                Ok(issued) => Ok(Ok(issued)),
                Err(Refusal::Refused(code)) => Ok(Err(code)),
                Err(Refusal::Database(error)) => Err(error),
            })
        })
        .await??;
    Ok(([(PRAGMA, "no-cache")], Json(issued)).into_response())
}

enum Refusal {
    Refused(Code),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for Refusal {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error)
    }
}

impl From<Code> for Refusal {
    fn from(code: Code) -> Self {
        Self::Refused(code)
    }
}

fn grant(db: &Connection, request: &TokenRequest) -> Result<Issued, Refusal> {
    let client = request.client_id.as_deref().ok_or(Code::InvalidRequest)?;
    registered(db, client)?.ok_or(Code::InvalidClient)?;
    match request.grant_type.as_deref() {
        Some("authorization_code") => exchange(db, client, request),
        Some("refresh_token") => refresh(db, client, request),
        _ => Err(Code::UnsupportedGrantType.into()),
    }
}

struct CodeRow {
    connection: i64,
    client: Option<String>,
    redirect_uri: String,
    challenge: String,
    expires_at: Moment,
    used: bool,
}

fn exchange(db: &Connection, client: &str, request: &TokenRequest) -> Result<Issued, Refusal> {
    let (Some(code), Some(redirect_uri), Some(verifier)) = (
        request.code.as_deref(),
        request.redirect_uri.as_deref(),
        request.code_verifier.as_deref(),
    ) else {
        return Err(Code::InvalidRequest.into());
    };
    let hash = Secret::given(code).hash();
    let row = db
        .query_row(
            "SELECT code.connection, connection.client, code.redirect_uri, code.challenge,
                    code.expires_at, code.used_at IS NOT NULL
             FROM code
             JOIN connection ON connection.id = code.connection
             JOIN person ON person.id = connection.person
             WHERE code.hash = ?1 AND person.removed_at IS NULL",
            [&hash],
            |row| {
                Ok(CodeRow {
                    connection: row.get(0)?,
                    client: row.get(1)?,
                    redirect_uri: row.get(2)?,
                    challenge: row.get(3)?,
                    expires_at: row.get(4)?,
                    used: row.get(5)?,
                })
            },
        )
        .optional()?
        .ok_or(Code::InvalidGrant)?;
    // A code shown twice has been seen by somebody else: what it gave is taken back.
    if row.used {
        db.execute("DELETE FROM connection WHERE id = ?1", [row.connection])?;
        return Err(Code::InvalidGrant.into());
    }
    db.execute(
        "UPDATE code SET used_at = ?1 WHERE hash = ?2",
        params![Moment::now(), hash],
    )?;
    if row.expires_at <= Moment::now()
        || row.client.as_deref() != Some(client)
        || row.redirect_uri != redirect_uri
        || !verifies(&row.challenge, verifier)
    {
        return Err(Code::InvalidGrant.into());
    }
    Ok(issue(db, row.connection, &Secret::new())?)
}

struct RefreshRow {
    connection: i64,
    client: Option<String>,
    expires_at: Moment,
    used_at: Option<Moment>,
}

fn refresh(db: &Connection, client: &str, request: &TokenRequest) -> Result<Issued, Refusal> {
    let token = request
        .refresh_token
        .as_deref()
        .map(Secret::given)
        .ok_or(Code::InvalidRequest)?;
    let row = db
        .query_row(
            "SELECT refresh_token.connection, connection.client, refresh_token.expires_at,
                    refresh_token.used_at
             FROM refresh_token
             JOIN connection ON connection.id = refresh_token.connection
             JOIN person ON person.id = connection.person
             WHERE refresh_token.hash = ?1 AND person.removed_at IS NULL",
            [token.hash()],
            |row| {
                Ok(RefreshRow {
                    connection: row.get(0)?,
                    client: row.get(1)?,
                    expires_at: row.get(2)?,
                    used_at: row.get(3)?,
                })
            },
        )
        .optional()?
        .ok_or(Code::InvalidGrant)?;
    let too_old = row
        .used_at
        .is_some_and(|used| Moment::now().since(used) > REPEAT);
    if row.client.as_deref() != Some(client) || row.expires_at <= Moment::now() || too_old {
        return Err(Code::InvalidGrant.into());
    }
    db.execute(
        "UPDATE refresh_token SET used_at = ?1 WHERE hash = ?2 AND used_at IS NULL",
        params![Moment::now(), token.hash()],
    )?;
    let next = token.successor(&refresh_key(db, row.connection)?);
    Ok(issue(db, row.connection, &next)?)
}

pub(crate) async fn revoke(
    State(app): State<App>,
    Form(request): Form<RevokeRequest>,
) -> Result<StatusCode, Code> {
    let known = app
        .run(move |app| {
            app.db().write(|tx| {
                if registered(tx, &request.client_id)?.is_none() {
                    return Ok::<_, rusqlite::Error>(false);
                }
                // RFC 7009 2.2: unknown tokens and tokens of others answer 200 as well.
                tx.execute(
                    "DELETE FROM connection WHERE client = ?1 AND id IN (
                       SELECT connection FROM access_token WHERE hash = ?2
                       UNION SELECT connection FROM refresh_token WHERE hash = ?2)",
                    params![request.client_id, Secret::given(&request.token).hash()],
                )?;
                Ok(true)
            })
        })
        .await?;
    if known {
        Ok(StatusCode::OK)
    } else {
        Err(Code::InvalidClient)
    }
}
