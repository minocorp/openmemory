use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use url::Url;

use crate::access::oauth::fetch::FetchError;
use crate::access::oauth::{Code, redirect};
use crate::access::people;
use crate::access::secret::Secret;
use crate::app::App;
use crate::clock::Moment;

const DYNAMIC: &str = "dcr-";
const DEFAULT_NAME: &str = "unnamed app";
const LONGEST_URL: usize = 2048;
const LONGEST_NAME: usize = 128;
const MOST_REDIRECTS: usize = 10;
const UNUSED_DAYS: i64 = 30;
const MOST_UNUSED: i64 = 1000;
const GRANT_TYPES: [&str; 3] = [
    "authorization_code",
    "refresh_token",
    "urn:ietf:params:oauth:grant-type:device_code",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Client {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) redirect_uris: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Registration {
    #[serde(default)]
    redirect_uris: Vec<String>,
    client_name: Option<String>,
    token_endpoint_auth_method: Option<String>,
    grant_types: Option<Vec<String>>,
    response_types: Option<Vec<String>>,
}

pub(crate) fn registered(db: &Connection, id: &str) -> rusqlite::Result<Option<Client>> {
    db.query_row(
        "SELECT name, redirect_uris FROM client WHERE id = ?1",
        [id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
    )
    .optional()
    .map(|found| {
        found.map(|(name, redirects)| Client {
            id: id.to_owned(),
            name,
            redirect_uris: serde_json::from_str(&redirects).unwrap_or_default(),
        })
    })
}

// Strangers may register, so only so many that nobody approved wait at one time.
fn store(db: &Connection, client: &Client) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO client (id, name, redirect_uris, made_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (id) DO UPDATE SET name = excluded.name, redirect_uris = excluded.redirect_uris",
        params![
            client.id,
            client.name,
            json!(client.redirect_uris).to_string(),
            Moment::now()
        ],
    )?;
    db.execute(
        "DELETE FROM client
         WHERE id NOT IN (SELECT client FROM connection WHERE client IS NOT NULL)
           AND id NOT IN (SELECT id FROM client ORDER BY id = ?2 DESC, made_at DESC LIMIT ?1)",
        params![MOST_UNUSED, client.id],
    )?;
    Ok(())
}

// A client id that is an address names a document which describes the client.
pub(crate) async fn resolve(app: &App, id: &str) -> Result<Client, Code> {
    let Some(url) = document_url(id, app.config().public_url.origin()) else {
        let id = id.to_owned();
        return app
            .run(move |app| registered(&app.db().read(), &id))
            .await?
            .ok_or(Code::InvalidClient);
    };
    let bytes = app
        .access()
        .fetcher
        .fetch_json(&url)
        .await
        .map_err(|error| match error {
            FetchError::Busy => Code::TemporarilyUnavailable,
            _ => Code::InvalidClient,
        })?;
    let client = document(id, &bytes).ok_or(Code::InvalidClient)?;
    let kept = client.clone();
    app.run(move |app| app.db().write(|tx| store(tx, &kept)))
        .await?;
    Ok(client)
}

pub(crate) async fn register(
    State(app): State<App>,
    Json(request): Json<Registration>,
) -> Result<Response, Code> {
    validate(&request)?;
    let client = Client {
        id: format!("{DYNAMIC}{}", Secret::new().expose()),
        name: request
            .client_name
            .as_deref()
            .map(shown_name)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| DEFAULT_NAME.to_owned()),
        redirect_uris: request.redirect_uris,
    };
    let kept = client.clone();
    app.run(move |app| app.db().write(|tx| store(tx, &kept)))
        .await?;
    let body = json!({
        "client_id": client.id,
        "client_name": client.name,
        "redirect_uris": client.redirect_uris,
        "token_endpoint_auth_method": "none",
        "grant_types": request.grant_types.unwrap_or_else(|| vec!["authorization_code".to_owned()]),
        "response_types": ["code"],
    });
    Ok((StatusCode::CREATED, Json(body)).into_response())
}

// Anybody may register, so what nobody ever approved does not stay.
pub(super) fn remove_unused(db: &Connection) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM client WHERE made_at < ?1
         AND id NOT IN (SELECT client FROM connection WHERE client IS NOT NULL)",
        [Moment::days_ago(UNUSED_DAYS)],
    )?;
    Ok(())
}

fn validate(request: &Registration) -> Result<(), Code> {
    if !acceptable_redirects(&request.redirect_uris) {
        return Err(Code::InvalidRedirectUri);
    }
    let name = request.client_name.as_deref().is_none_or(fits_as_name);
    let method = request
        .token_endpoint_auth_method
        .as_deref()
        .is_none_or(|method| method == "none");
    let grants = request.grant_types.as_ref().is_none_or(|grants| {
        !grants.is_empty() && grants.iter().all(|g| GRANT_TYPES.contains(&g.as_str()))
    });
    let responses = request
        .response_types
        .as_ref()
        .is_none_or(|types| types.iter().all(|t| t == "code"));
    if name && method && grants && responses {
        Ok(())
    } else {
        Err(Code::InvalidClientMetadata)
    }
}

// What a client is called, both where the name is shown and where it is checked.
fn shown_name(name: &str) -> String {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let short: String = name.chars().take(people::LONGEST_NAME).collect();
    short.trim_end().to_owned()
}

fn fits_as_name(name: &str) -> bool {
    name.chars().count() <= LONGEST_NAME && !name.chars().any(char::is_control)
}

fn acceptable_redirects(uris: &[String]) -> bool {
    !uris.is_empty()
        && uris.len() <= MOST_REDIRECTS
        && uris
            .iter()
            .all(|uri| redirect::parse_registered(uri).is_some())
}

fn document_url(id: &str, own_origin: &str) -> Option<Url> {
    if id.len() > LONGEST_URL {
        return None;
    }
    let url = Url::parse(id).ok()?;
    let plain = url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.path() != "/"
        && url.as_str() == id
        && !url
            .path_segments()
            .is_some_and(|mut segments| segments.any(|s| s == "." || s == ".."));
    let own = Url::parse(own_origin).is_ok_and(|own| own.origin() == url.origin());
    (plain && !own).then_some(url)
}

fn document(id: &str, bytes: &[u8]) -> Option<Client> {
    let document: Value = serde_json::from_slice(bytes).ok()?;
    let object = document.as_object()?;
    let ours = object.get("client_id").and_then(Value::as_str) == Some(id)
        && !wants_a_shared_secret(object)
        && overlaps(object.get("grant_types"), &GRANT_TYPES)
        && overlaps(object.get("response_types"), &["code"]);
    let name = shown_name(object.get("client_name")?.as_str()?);
    let redirect_uris: Vec<String> = object
        .get("redirect_uris")?
        .as_array()?
        .iter()
        .map(|uri| uri.as_str().map(str::to_owned))
        .collect::<Option<_>>()?;
    (ours && !name.is_empty() && fits_as_name(&name) && acceptable_redirects(&redirect_uris)).then(
        || Client {
            id: id.to_owned(),
            name,
            redirect_uris,
        },
    )
}

fn wants_a_shared_secret(object: &Map<String, Value>) -> bool {
    let secret = ["client_secret", "client_secret_expires_at"]
        .iter()
        .any(|key| object.contains_key(*key));
    let method = object
        .get("token_endpoint_auth_method")
        .is_some_and(|method| method.as_str() != Some("none"));
    let methods = object
        .get("token_endpoint_auth_methods_supported")
        .is_some_and(|methods| {
            !methods
                .as_array()
                .is_some_and(|list| list.iter().any(|m| m.as_str() == Some("none")))
        });
    secret || method || methods
}

fn overlaps(declared: Option<&Value>, supported: &[&str]) -> bool {
    declared.is_none_or(|declared| {
        declared.as_array().is_some_and(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .any(|value| supported.contains(&value))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "https://app.example/oauth/client.json";
    const OWN: &str = "https://openmemory.example";

    fn parsed(extra: &str) -> Option<Client> {
        let text = format!(
            r#"{{"client_id":"{ID}","client_name":"Example","redirect_uris":["http://127.0.0.1:3000/cb"]{extra}}}"#
        );
        document(ID, text.as_bytes())
    }

    #[test]
    fn only_a_plain_https_address_elsewhere_names_a_document() {
        assert!(document_url(ID, OWN).is_some());
        for wrong in [
            "http://app.example/c.json",
            "https://app.example/",
            "https://app.example",
            "https://u:p@app.example/c.json",
            "https://app.example/c.json#x",
            "https://app.example/a/../c.json",
            "https://openmemory.example/client.json",
            "dcr-abc",
        ] {
            assert_eq!(document_url(wrong, OWN), None, "{wrong}");
        }
    }

    #[test]
    fn a_document_gives_name_and_redirects() {
        let client = parsed("").unwrap();
        assert_eq!(client.name, "Example");
        assert_eq!(client.redirect_uris, ["http://127.0.0.1:3000/cb"]);
        assert!(parsed(r#","token_endpoint_auth_method":"none""#).is_some());
    }

    #[test]
    fn a_document_that_does_not_fit_is_refused() {
        for extra in [
            r#","client_secret":"x""#,
            r#","token_endpoint_auth_method":"client_secret_basic""#,
            r#","token_endpoint_auth_methods_supported":["client_secret_post"]"#,
            r#","grant_types":["implicit"]"#,
            r#","response_types":["token"]"#,
        ] {
            assert_eq!(parsed(extra), None, "{extra}");
        }
        let elsewhere = format!(
            r#"{{"client_id":"{ID}","client_name":"x","redirect_uris":["http://evil.example/cb"]}}"#
        );
        assert_eq!(document(ID, elsewhere.as_bytes()), None);
        assert_eq!(document("https://other.example/c.json", b"{{}}"), None);
    }
}
