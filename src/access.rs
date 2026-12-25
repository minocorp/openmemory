pub(crate) mod browsers;
pub(crate) mod connections;
pub(crate) mod headers;
pub(crate) mod limits;
pub(crate) mod links;
mod machine;
pub(crate) mod oauth;
mod open;
mod pages;
mod passkeys;
pub(crate) mod people;
pub(crate) mod secret;

pub use open::{open_page, sign_in_link};

use axum::Router;
use rusqlite::Connection;

use crate::app::App;
use crate::config::Config;

#[derive(Debug)]
pub(crate) struct Access {
    passkeys: passkeys::Passkeys,
    fetcher: oauth::Fetcher,
    limits: limits::Limits,
}

impl Access {
    pub(crate) fn new(config: &Config) -> Self {
        Self {
            passkeys: passkeys::Passkeys::new(&config.public_url),
            fetcher: oauth::Fetcher::default(),
            limits: limits::Limits::new(config.public_url.is_https()),
        }
    }
}

// Everything here is behind the check of the Origin header.
pub(crate) fn pages() -> Router<App> {
    pages::router()
}

// Programs call these, not forms of a browser.
pub(crate) fn endpoints() -> Router<App> {
    oauth::router().merge(machine::router())
}

// Everything that reads these rows checks their date; this only clears them away.
pub(crate) fn remove_expired(db: &Connection) -> rusqlite::Result<()> {
    browsers::remove_expired(db)?;
    links::remove_expired(db)?;
    oauth::remove_expired(db)
}

pub(crate) fn first_link(config: &Config, db: &Connection) -> rusqlite::Result<Option<String>> {
    if people::any(db)? {
        return Ok(None);
    }
    let token = links::make(db, links::Purpose::Owner)?;
    Ok(Some(links::url(config, &token)))
}
