use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use url::Url;
use webauthn_rs::prelude::{
    CredentialID, DiscoverableAuthentication, Passkey, PasskeyRegistration, PublicKeyCredential,
    RegisterPublicKeyCredential, Uuid,
};
use webauthn_rs::{Webauthn, WebauthnBuilder};

use crate::access::secret::Secret;
use crate::clock::Moment;
use crate::config::PublicUrl;
use crate::failure::Failure;
use crate::memory::PersonId;

const WAIT: Duration = Duration::from_mins(5);
const MOST_WAITING: usize = 1000;
const NO_PASSKEYS: Failure = Failure::Refused("passkeys need an address with a name, not a number");
const TOO_LATE: Failure = Failure::Refused("that took too long, try again");
const REJECTED: Failure = Failure::Refused("this passkey was not accepted");

#[derive(Debug)]
pub(crate) enum Registrant {
    Join {
        link: Secret,
        name: String,
        handle: String,
    },
    Recover {
        link: Secret,
        person: PersonId,
    },
    Add(PersonId),
}

#[derive(Debug)]
enum Waiting {
    Register(PasskeyRegistration, Registrant),
    SignIn(DiscoverableAuthentication),
}

#[derive(Debug)]
pub(crate) struct Passkeys {
    webauthn: Option<Webauthn>,
    waiting: Mutex<HashMap<String, (Instant, Waiting)>>,
}

impl Passkeys {
    pub(crate) fn new(public_url: &PublicUrl) -> Self {
        let webauthn = Url::parse(public_url.origin()).ok().and_then(|origin| {
            WebauthnBuilder::new(public_url.host(), &origin)
                .and_then(|builder| builder.rp_name("openmemory").build())
                .ok()
        });
        Self {
            webauthn,
            waiting: Mutex::default(),
        }
    }

    fn webauthn(&self) -> Result<&Webauthn, Failure> {
        self.webauthn.as_ref().ok_or(NO_PASSKEYS)
    }

    fn keep(&self, waiting: Waiting) -> String {
        let id = Secret::new().expose().to_owned();
        let mut held = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        held.retain(|_, (since, _)| since.elapsed() < WAIT);
        if held.len() >= MOST_WAITING
            && let Some(oldest) = held
                .iter()
                .min_by_key(|(_, (since, _))| *since)
                .map(|(id, _)| id.clone())
        {
            held.remove(&oldest);
        }
        held.insert(id.clone(), (Instant::now(), waiting));
        id
    }

    fn take(&self, id: &str) -> Result<Waiting, Failure> {
        self.waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id)
            .filter(|(since, _)| since.elapsed() < WAIT)
            .map(|(_, waiting)| waiting)
            .ok_or(TOO_LATE)
    }

    pub(crate) fn start_registration(
        &self,
        handle: &str,
        name: &str,
        existing: Vec<CredentialID>,
        registrant: Registrant,
    ) -> Result<Value, Failure> {
        let handle = Uuid::parse_str(handle).map_err(|_| REJECTED)?;
        let (options, state) = self
            .webauthn()?
            .start_passkey_registration(handle, name, name, Some(existing))
            .map_err(|_| REJECTED)?;
        let mut options = serde_json::to_value(options).map_err(|_| REJECTED)?;
        // Signing in with one button needs a passkey the device can find by itself.
        if let Some(selection) = options.pointer_mut("/publicKey/authenticatorSelection") {
            selection["residentKey"] = json!("required");
            selection["requireResidentKey"] = json!(true);
        }
        let ceremony = self.keep(Waiting::Register(state, registrant));
        Ok(json!({ "ceremony": ceremony, "options": options["publicKey"] }))
    }

    pub(crate) fn finish_registration(
        &self,
        ceremony: &str,
        credential: &RegisterPublicKeyCredential,
    ) -> Result<(Passkey, Registrant), Failure> {
        let Waiting::Register(state, registrant) = self.take(ceremony)? else {
            return Err(TOO_LATE);
        };
        let passkey = self
            .webauthn()?
            .finish_passkey_registration(credential, &state)
            .map_err(|_| REJECTED)?;
        Ok((passkey, registrant))
    }

    pub(crate) fn start_sign_in(&self) -> Result<Value, Failure> {
        let (options, state) = self
            .webauthn()?
            .start_discoverable_authentication()
            .map_err(|_| REJECTED)?;
        let options = serde_json::to_value(options).map_err(|_| REJECTED)?;
        let ceremony = self.keep(Waiting::SignIn(state));
        Ok(json!({ "ceremony": ceremony, "options": options["publicKey"] }))
    }

    pub(crate) fn finish_sign_in(
        &self,
        db: &Connection,
        ceremony: &str,
        credential: &PublicKeyCredential,
    ) -> Result<PersonId, Failure> {
        let Waiting::SignIn(state) = self.take(ceremony)? else {
            return Err(TOO_LATE);
        };
        let webauthn = self.webauthn()?;
        let (handle, id) = webauthn
            .identify_discoverable_authentication(credential)
            .map_err(|_| REJECTED)?;
        let id = URL_SAFE_NO_PAD.encode(id);
        let (person, stored): (PersonId, String) = db
            .query_row(
                "SELECT person.id, passkey.credential
                 FROM passkey
                 JOIN person ON person.id = passkey.person
                 WHERE passkey.id = ?1 AND person.handle = ?2 AND person.removed_at IS NULL",
                params![id, handle.simple().to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or(Failure::Refused("this passkey does not open this memory"))?;
        let mut passkey: Passkey = serde_json::from_str(&stored).map_err(|_| REJECTED)?;
        let result = webauthn
            .finish_discoverable_authentication_v2(credential, state, &passkey)
            .map_err(|_| REJECTED)?;
        passkey.update_credential(&result);
        let stored = serde_json::to_string(&passkey).map_err(|_| REJECTED)?;
        db.execute(
            "UPDATE passkey SET credential = ?1, used_at = ?2 WHERE id = ?3",
            params![stored, Moment::now(), id],
        )?;
        Ok(person)
    }
}

#[derive(Debug)]
pub(crate) struct Stored {
    pub(crate) id: String,
    pub(crate) made_at: Moment,
    pub(crate) used_at: Option<Moment>,
}

pub(crate) fn add(db: &Connection, person: PersonId, passkey: &Passkey) -> Result<(), Failure> {
    let stored = serde_json::to_string(passkey).map_err(|_| REJECTED)?;
    let added = db.execute(
        "INSERT OR IGNORE INTO passkey (id, person, credential, made_at) VALUES (?1, ?2, ?3, ?4)",
        params![
            URL_SAFE_NO_PAD.encode(passkey.cred_id()),
            person,
            stored,
            Moment::now()
        ],
    )?;
    if added == 0 {
        return Err(Failure::Refused("this passkey is already in use"));
    }
    Ok(())
}

pub(crate) fn list(db: &Connection, person: PersonId) -> rusqlite::Result<Vec<Stored>> {
    db.prepare_cached(
        "SELECT id, made_at, used_at FROM passkey WHERE person = ?1 ORDER BY made_at, id",
    )?
    .query_map([person], |row| {
        Ok(Stored {
            id: row.get(0)?,
            made_at: row.get(1)?,
            used_at: row.get(2)?,
        })
    })?
    .collect()
}

pub(crate) fn credential_ids(
    db: &Connection,
    person: PersonId,
) -> rusqlite::Result<Vec<CredentialID>> {
    Ok(list(db, person)?
        .into_iter()
        .filter_map(|passkey| URL_SAFE_NO_PAD.decode(passkey.id).ok())
        .collect())
}

pub(crate) fn remove(db: &Connection, person: PersonId, id: &str) -> rusqlite::Result<bool> {
    let gone = db.execute(
        "DELETE FROM passkey WHERE id = ?1 AND person = ?2",
        params![id, person],
    )?;
    Ok(gone > 0)
}
