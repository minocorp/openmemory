use axum::extract::State;
use axum::http::header::{AUTHORIZATION, PRAGMA};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Form, Json};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::SignedDuration;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::access::oauth::{Code, resource, stored};
use crate::access::secret::Secret;
use crate::app::App;
use crate::clock::Moment;

const CODE_LIFETIME: SignedDuration = SignedDuration::from_secs(60);
const ACCESS_SECONDS: i64 = 3600;
const REFRESH_LIFETIME: SignedDuration = SignedDuration::from_hours(30 * 24);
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

#[derive(Debug, Serialize)]
struct Issued {
    access_token: String,
    token_type: &'static str,
    expires_in: i64,
    refresh_token: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RevokeRequest {
    token: String,
    client_id: String,
}

pub(crate) fn issue_code(
    db: &Connection,
    connection: i64,
    redirect_uri: &str,
    challenge: &str,
) -> rusqlite::Result<Secret> {
    let code = Secret::new();
    db.execute(
        "DELETE FROM code WHERE expires_at < ?1",
        [Moment::days_ago(1)],
    )?;
    db.execute(
        "INSERT INTO code (hash, connection, redirect_uri, challenge, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            code.hash(),
            connection,
            redirect_uri,
            challenge,
            Moment::now().plus(CODE_LIFETIME)
        ],
    )?;
    Ok(code)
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
    stored(db, client)?.ok_or(Code::InvalidClient)?;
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
    let next = token.successor(&key(db, row.connection)?);
    Ok(issue(db, row.connection, &next)?)
}

fn key(db: &Connection, connection: i64) -> rusqlite::Result<String> {
    db.execute(
        "UPDATE connection SET refresh_key = ?1 WHERE id = ?2 AND refresh_key IS NULL",
        params![Secret::new().expose(), connection],
    )?;
    db.query_row(
        "SELECT refresh_key FROM connection WHERE id = ?1",
        [connection],
        |row| row.get(0),
    )
}

fn issue(db: &Connection, connection: i64, refresh: &Secret) -> rusqlite::Result<Issued> {
    let now = Moment::now();
    db.execute("DELETE FROM access_token WHERE expires_at <= ?1", [now])?;
    db.execute("DELETE FROM refresh_token WHERE expires_at <= ?1", [now])?;
    let access = Secret::new();
    db.execute(
        "INSERT INTO access_token (hash, connection, expires_at) VALUES (?1, ?2, ?3)",
        params![
            access.hash(),
            connection,
            now.plus(SignedDuration::from_secs(ACCESS_SECONDS))
        ],
    )?;
    db.execute(
        "INSERT OR IGNORE INTO refresh_token (hash, connection, expires_at) VALUES (?1, ?2, ?3)",
        params![refresh.hash(), connection, now.plus(REFRESH_LIFETIME)],
    )?;
    Ok(Issued {
        access_token: access.expose().to_owned(),
        token_type: "Bearer",
        expires_in: ACCESS_SECONDS,
        refresh_token: refresh.expose().to_owned(),
    })
}

fn verifies(challenge: &str, verifier: &str) -> bool {
    let unreserved = |c: char| c.is_ascii_alphanumeric() || "-._~".contains(c);
    (43..=128).contains(&verifier.len())
        && verifier.chars().all(unreserved)
        && URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) == challenge
}

pub(crate) async fn revoke(
    State(app): State<App>,
    Form(request): Form<RevokeRequest>,
) -> Result<StatusCode, Code> {
    let known = app
        .run(move |app| {
            app.db().write(|tx| {
                if stored(tx, &request.client_id)?.is_none() {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rfc_7636_vector_verifies_and_nothing_else_does() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert!(verifies(challenge, verifier));
        assert!(!verifies(challenge, &"a".repeat(43)));
        assert!(!verifies(challenge, challenge));
        assert!(!verifies(challenge, "short"));
    }
}
