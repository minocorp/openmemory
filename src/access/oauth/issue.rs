use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::SignedDuration;
use rusqlite::{Connection, params};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::access::secret::Secret;
use crate::clock::Moment;

const CODE_LIFETIME: SignedDuration = SignedDuration::from_secs(60);
const ACCESS_SECONDS: i64 = 3600;
const REFRESH_LIFETIME: SignedDuration = SignedDuration::from_hours(30 * 24);

#[derive(Debug, Serialize)]
pub(super) struct Issued {
    access_token: String,
    token_type: &'static str,
    expires_in: i64,
    refresh_token: String,
}

// A used code stays a day after it ran out, so that a second use of it is still seen.
pub(super) fn remove_expired(db: &Connection) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM code WHERE expires_at < ?1",
        [Moment::days_ago(1)],
    )?;
    let now = Moment::now();
    db.execute("DELETE FROM access_token WHERE expires_at <= ?1", [now])?;
    db.execute("DELETE FROM refresh_token WHERE expires_at <= ?1", [now])?;
    Ok(())
}

pub(crate) fn issue_code(
    db: &Connection,
    connection: i64,
    redirect_uri: &str,
    challenge: &str,
) -> rusqlite::Result<Secret> {
    let code = Secret::new();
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

pub(super) fn key(db: &Connection, connection: i64) -> rusqlite::Result<String> {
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

pub(super) fn issue(
    db: &Connection,
    connection: i64,
    refresh: &Secret,
) -> rusqlite::Result<Issued> {
    let now = Moment::now();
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

pub(super) fn verifies(challenge: &str, verifier: &str) -> bool {
    let unreserved = |c: char| c.is_ascii_alphanumeric() || "-._~".contains(c);
    (43..=128).contains(&verifier.len())
        && verifier.chars().all(unreserved)
        && URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) == challenge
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
