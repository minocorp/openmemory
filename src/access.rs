pub(crate) mod browsers;
pub(crate) mod connections;
pub(crate) mod headers;
pub(crate) mod limits;
pub(crate) mod links;
mod machine;
pub(crate) mod oauth;
mod pages;
mod passkeys;
pub(crate) mod people;
pub(crate) mod secret;

use std::io::Write;
use std::process::Command;

use anyhow::Context;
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
            limits: limits::Limits::new(config.trusted_proxies.clone()),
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

pub fn sign_in_link(app: &App) -> anyhow::Result<String> {
    let token = app
        .db()
        .write(|tx| {
            let purpose = people::owner(tx)?.map_or(links::Purpose::Owner, links::Purpose::SignIn);
            links::make(tx, purpose)
        })
        .context("make a link")?;
    Ok(links::url(app.config(), &token))
}

pub fn open_page(app: &App) -> anyhow::Result<()> {
    let link = sign_in_link(app)?;
    if !opens_in_a_browser(&link) {
        writeln!(std::io::stdout(), "Open this link in your browser:\n{link}")?;
    }
    Ok(())
}

fn opens_in_a_browser(link: &str) -> bool {
    let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    let mac = cfg!(target_os = "macos");
    // A browser started over SSH shows on a screen the person is not looking at.
    if set("SSH_CONNECTION") || !(mac || set("DISPLAY") || set("WAYLAND_DISPLAY")) {
        return false;
    }
    Command::new(if mac { "open" } else { "xdg-open" })
        .arg(link)
        .status()
        .is_ok_and(|status| status.success())
}
