mod access;
mod agent;
mod app;
mod clock;
mod config;
mod db;
mod failure;
mod memory;
mod server;
mod setup;
mod web;

pub use app::App;
pub use config::Config;
pub use server::{router, serve};
pub use setup::{connect, connect_script, remove, setup};

pub fn open_page(app: &App) -> anyhow::Result<()> {
    println!("{}/", app.config().public_url.origin());
    Ok(())
}
