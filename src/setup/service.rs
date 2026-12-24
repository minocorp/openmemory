use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::time::Duration;

use anyhow::bail;
use tokio::time::{Instant, sleep};

use crate::setup::files::{self, Holds};
use crate::setup::machine::{Machine, output, run, user_id};

mod launchd;
mod systemd;

const PATIENCE: Duration = Duration::from_secs(20);
const STEP: Duration = Duration::from_millis(100);
const MOST_PORTS: u16 = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Keeper {
    Launchd,
    Systemd,
    Nobody,
}

impl Keeper {
    pub(super) fn here() -> Self {
        if cfg!(target_os = "macos") {
            Self::Launchd
        } else if systemd::present() {
            Self::Systemd
        } else {
            Self::Nobody
        }
    }

    pub(super) fn installed(self, machine: &Machine) -> bool {
        match self {
            Self::Launchd => launchd::file(machine).exists(),
            Self::Systemd => systemd::file(machine).exists(),
            Self::Nobody => false,
        }
    }

    pub(super) fn log(self, machine: &Machine) -> String {
        match self {
            Self::Systemd => "`journalctl --user -u openmemory`".to_owned(),
            Self::Launchd | Self::Nobody => {
                machine.data.join("openmemory.log").display().to_string()
            }
        }
    }

    pub(super) fn stop(self, machine: &Machine) -> anyhow::Result<()> {
        match self {
            Self::Launchd if self.installed(machine) => launchd::stop(),
            Self::Systemd if self.installed(machine) => systemd::stop(),
            _ => Ok(()),
        }
    }

    pub(super) async fn start(self, machine: &Machine, program: &Path) -> anyhow::Result<()> {
        match self {
            Self::Launchd => launchd::start(machine, program).await,
            Self::Systemd => systemd::start(machine, program),
            Self::Nobody => Ok(()),
        }
    }

    pub(super) fn remove(self, machine: &Machine) -> anyhow::Result<()> {
        self.stop(machine)?;
        match self {
            Self::Launchd => files::remove(&launchd::file(machine)),
            Self::Systemd => systemd::remove(machine),
            Self::Nobody => Ok(()),
        }
    }
}

/// The wanted address if nobody else holds it, else the next one that is free.
pub(super) async fn free_address(wanted: SocketAddr) -> anyhow::Result<SocketAddr> {
    // A service that was just stopped may still be closing.
    let until = Instant::now() + Duration::from_secs(5);
    while taken(wanted) && Instant::now() < until {
        sleep(STEP).await;
    }
    let ports = wanted.port()..wanted.port().saturating_add(MOST_PORTS);
    let free = ports
        .map(|port| SocketAddr::new(wanted.ip(), port))
        .find(|address| !taken(*address));
    match free {
        Some(address) => Ok(address),
        None => bail!("no free port from {}", wanted.port()),
    }
}

// Binding alone misses a listener on every interface, and a browser may try ::1 first.
fn taken(address: SocketAddr) -> bool {
    let answers = [Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()]
        .into_iter()
        .any(|ip| TcpStream::connect_timeout(&SocketAddr::new(ip, address.port()), STEP).is_ok());
    answers || TcpListener::bind(address).is_err()
}

pub(super) fn lingers() -> bool {
    systemd::lingers()
}

pub(super) async fn answering(address: SocketAddr) -> bool {
    let until = Instant::now() + PATIENCE;
    while Instant::now() < until {
        if answering_now(address) {
            return true;
        }
        sleep(STEP).await;
    }
    false
}

pub(super) fn answering_now(address: SocketAddr) -> bool {
    let ask = || -> std::io::Result<String> {
        let mut stream = TcpStream::connect_timeout(&address, STEP)?;
        stream.set_read_timeout(Some(Duration::from_secs(1)))?;
        stream
            .write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
        let mut answer = String::new();
        stream.read_to_string(&mut answer)?;
        Ok(answer)
    };
    ask().is_ok_and(|answer| answer.starts_with("HTTP/1.1 200") && answer.ends_with("ok"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_taken_port_is_passed_over() {
        let held = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let wanted = held.local_addr().unwrap();
        let found = free_address(wanted).await.unwrap();
        assert!(found.port() > wanted.port());
    }
}
