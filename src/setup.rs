mod agents;
mod files;
mod json;
mod machine;
mod remote;
mod rules;
mod service;

use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::os::unix::fs::PermissionsExt as _;

use anyhow::{Context, bail};

use crate::access::connections::{self, NewConnection};
use crate::access::people;
use crate::access::secret::Secret;
use crate::app::App;
use crate::config::{self, Config};
use crate::memory::PersonId;
use crate::setup::agents::Agent;
use crate::setup::files::Holds;
use crate::setup::machine::Machine;
use crate::setup::service::Keeper;

pub use remote::{connect, connect_script};

const BY_HAND: &str = "There is no systemd here: run `openmemory serve` when this machine starts.";
const FIRST: &str =
    "Say to one agent:  Remember that I send invoices on the last Friday of the month.";
const THEN: &str = "Then ask another:  When do I send invoices?";

/// Makes this machine keep the memory, and every agent found on it use it.
pub async fn setup(config: Config) -> anyhow::Result<()> {
    let machine = Machine::here(config.data.clone())?;
    std::fs::create_dir_all(&machine.data)
        .and_then(|()| {
            let private = std::fs::Permissions::from_mode(0o700);
            std::fs::set_permissions(&machine.data, private)
        })
        .with_context(|| format!("create {}", machine.data.display()))?;

    let keeper = Keeper::here();
    keeper.stop(&machine)?;
    let kept_by_hand = keeper == Keeper::Nobody && service::answering_now(local(config.listen));
    let config = if kept_by_hand {
        config
    } else {
        settle(&machine, config).await?
    };
    let app = App::open(config)?;
    let owner = app
        .db()
        .write(|tx| people::first_owner(tx, &people::account_name()))?;

    let address = local(app.config().listen);
    if keeper != Keeper::Nobody {
        let program = std::env::current_exe().context("find this program")?;
        keeper.start(&machine, &program).await?;
        if !service::answering(address).await {
            bail!(
                "the service was started but does not answer at {address}; see {}",
                keeper.log(&machine)
            );
        }
    }

    let found = Agent::found(&machine);
    let outcome = agents::connect(&machine, &found, &format!("http://{address}"), |agent| {
        token(&app, &machine, owner, agent)
    });

    let url = app.config().public_url.origin().to_owned();
    match keeper {
        Keeper::Launchd => println!("openmemory runs at {url} and starts when you log in."),
        Keeper::Systemd if service::lingers() => {
            println!("openmemory runs at {url} and starts with this machine.");
        }
        Keeper::Systemd => println!(
            "openmemory runs at {url} while you are logged in; `sudo loginctl enable-linger $USER` keeps it running."
        ),
        Keeper::Nobody => println!("{BY_HAND}"),
    }
    outcome.report();
    println!("{FIRST}");
    println!("{THEN}");
    println!("Your memory is in {}.", machine.data.display());
    hint_path(&machine);
    if keeper != Keeper::Nobody || kept_by_hand {
        crate::open_page(&app)?;
    }
    Ok(())
}

/// Takes the service and every agent's entry away. The memory stays.
pub fn remove(config: Config) -> anyhow::Result<()> {
    let machine = Machine::here(config.data)?;
    let keeper = Keeper::here();
    let served = keeper.installed(&machine);
    keeper.remove(&machine)?;
    let outcome = agents::disconnect(&machine);
    if served {
        println!("The service is stopped and removed.");
    }
    outcome.report();
    let memory = machine.data.join("memory.db");
    if memory.exists() {
        println!("Your memory is still here, untouched: {}", memory.display());
    }
    if let Ok(program) = std::env::current_exe()
        && program.starts_with(&machine.home)
    {
        println!("To delete the program as well: rm {}", program.display());
    }
    Ok(())
}

// A connection that still works is kept, so that setting up again cuts nobody off.
fn token(app: &App, machine: &Machine, owner: PersonId, agent: Agent) -> anyhow::Result<Secret> {
    if let Some(token) = agents::held_token(machine, agent)? {
        // The page lets a connection be renamed, so only the token says whether it is alive.
        if connections::caller(&app.db().read(), &token)?.is_some() {
            return Ok(token);
        }
    }
    let new = NewConnection {
        person: owner,
        agent: agent.name(),
        place: &machine::name(),
    };
    Ok(app.db().write(|tx| connections::renew(tx, &new))?)
}

// Takes the port that is free and writes it down, so that the service finds the same one.
async fn settle(machine: &Machine, config: Config) -> anyhow::Result<Config> {
    let found = service::free_address(config.listen).await?;
    if found == config.listen && found.to_string() == config::LISTEN {
        return Ok(config);
    }
    let path = machine.data.join(config::FILE);
    let old = files::read(&path)?.unwrap_or_default();
    let mut text: String = old
        .lines()
        .filter(|line| !line.trim_start().starts_with("OPENMEMORY_LISTEN"))
        .flat_map(|line| [line, "\n"])
        .collect();
    let _ = writeln!(text, "OPENMEMORY_LISTEN={found}");
    files::write(&path, &text, Holds::Secret)?;
    let mut config = Config::in_folder(&machine.data)?;
    config.listen = found;
    Ok(config)
}

fn local(listen: SocketAddr) -> SocketAddr {
    let ip = if listen.ip().is_unspecified() {
        IpAddr::V4(Ipv4Addr::LOCALHOST)
    } else {
        listen.ip()
    };
    SocketAddr::new(ip, listen.port())
}

fn hint_path(machine: &Machine) {
    let program = std::env::current_exe().ok();
    let Some(folder) = program.as_deref().and_then(|program| program.parent()) else {
        return;
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    if folder.starts_with(&machine.home) && !std::env::split_paths(&path).any(|on| on == folder) {
        println!(
            "To type `openmemory` yourself, add {} to your PATH.",
            folder.display()
        );
    }
}
