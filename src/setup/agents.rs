mod claude;
mod codex;
mod listed;

use std::path::{Path, PathBuf};

use anyhow::Context;

use crate::access::secret::Secret;
use crate::setup::files::{self, Holds};
use crate::setup::machine::{self, Machine};
use crate::setup::rules::AWAY;
use listed::{LISTED, Listed};

#[derive(Debug, Clone, Copy)]
pub(super) enum Agent {
    ClaudeCode,
    Codex,
    Listed(&'static Listed),
}

impl Agent {
    fn all() -> impl Iterator<Item = Self> {
        [Self::ClaudeCode, Self::Codex]
            .into_iter()
            .chain(LISTED.iter().map(Self::Listed))
    }

    pub(super) fn found(machine: &Machine) -> Vec<Self> {
        Self::all()
            .filter(|agent| match agent {
                Self::ClaudeCode => machine.program("claude").is_some(),
                Self::Codex => machine.program("codex").is_some() || codex::home(machine).is_dir(),
                Self::Listed(listed) => listed.found(machine),
            })
            .collect()
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Claude Code",
            Self::Codex => "Codex",
            Self::Listed(listed) => listed.name,
        }
    }

    fn token_file(self, machine: &Machine) -> PathBuf {
        let name = self.name().to_lowercase().replace(' ', "-");
        machine.data.join("tokens").join(name)
    }

    // Says whether the person now has to trust hooks in the agent.
    fn connect(self, machine: &Machine, endpoint: &Endpoint<'_>) -> anyhow::Result<bool> {
        match self {
            Self::ClaudeCode => claude::connect(machine, endpoint).map(|()| false),
            Self::Codex => codex::connect(machine, endpoint),
            Self::Listed(listed) => listed.connect(machine, endpoint).map(|()| false),
        }
    }

    fn disconnect(self, machine: &Machine) -> anyhow::Result<bool> {
        let connected = self.token_file(machine).exists();
        match self {
            Self::ClaudeCode => claude::disconnect(machine),
            Self::Codex => codex::disconnect(machine),
            Self::Listed(listed) => listed.disconnect(machine),
        }?;
        Ok(connected)
    }
}

pub(super) struct Endpoint<'a> {
    pub(super) address: &'a str,
    pub(super) token: &'a str,
    // Holds the header that signs in, for the files and commands that only point at it.
    pub(super) token_file: &'a Path,
}

impl Endpoint<'_> {
    fn mcp(&self) -> String {
        format!("{}/mcp", self.address)
    }

    fn bearer(&self) -> String {
        format!("Bearer {}", self.token)
    }

    // One line of curl: it gives up after a second, and then says that nothing can be saved.
    // Others on the machine can read a command line, so curl reads the token from its file.
    fn hook(&self) -> String {
        format!(
            "curl -sfm3 --connect-timeout 1 -H @{} -H 'Content-Type: application/json' --data-binary @- {}/hook || echo '{AWAY}'",
            quoted(self.token_file),
            self.address
        )
    }
}

fn quoted(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
}

pub(super) fn held_token(machine: &Machine, agent: Agent) -> anyhow::Result<Option<Secret>> {
    let header = files::read(&agent.token_file(machine))?;
    Ok(header
        .as_deref()
        .and_then(|header| header.trim().strip_prefix("Authorization: Bearer "))
        .map(Secret::given))
}

#[derive(Debug, Default)]
pub(super) struct Outcome {
    done: Vec<&'static str>,
    // Disconnected on the page.
    left: Vec<&'static str>,
    untrusted: bool,
    failed: Vec<String>,
}

impl Outcome {
    pub(super) fn any(&self) -> bool {
        !self.done.is_empty()
    }

    pub(super) fn report_connected(&self) {
        let Self {
            done,
            left,
            untrusted,
            failed,
        } = self;
        if done.is_empty() && left.is_empty() && failed.is_empty() {
            println!(
                "No agent found on this machine. Install one, then run `openmemory setup` again."
            );
        } else if !done.is_empty() {
            println!("Connected: {}.", done.join(", "));
        }
        for failure in failed {
            println!("Not connected: {failure}");
        }
        if *untrusted {
            println!("Left to do: in Codex, run /hooks and trust the two openmemory hooks.");
        }
    }
    pub(super) fn left(&self) -> &[&'static str] {
        &self.left
    }

    pub(super) fn report_removed(&self) {
        let Self { done, failed, .. } = self;
        if !done.is_empty() {
            println!("Removed from {}.", done.join(", "));
        }
        for failure in failed {
            println!("Left as it was: {failure}");
        }
    }
}

pub(super) fn connect(
    machine: &Machine,
    agents: &[Agent],
    address: &str,
    // Nothing means that the agent is to be left as it is.
    mut token: impl FnMut(Agent) -> anyhow::Result<Option<Secret>>,
) -> Outcome {
    let mut outcome = Outcome::default();
    for &agent in agents {
        let mut connect = || {
            let Some(token) = token(agent)? else {
                return Ok(None);
            };
            let token_file = agent.token_file(machine);
            let header = format!("Authorization: Bearer {}\n", token.expose());
            files::write(&token_file, &header, Holds::Secret).context("keep the token")?;
            let endpoint = Endpoint {
                address,
                token: token.expose(),
                token_file: &token_file,
            };
            agent.connect(machine, &endpoint).map(Some)
        };
        match connect() {
            Ok(Some(untrusted)) => {
                outcome.done.push(agent.name());
                outcome.untrusted |= untrusted;
            }
            Ok(None) => outcome.left.push(agent.name()),
            Err(error) => outcome.failed.push(format!("{}: {error:#}", agent.name())),
        }
    }
    outcome
}

// Has the server forget each agent here, and names those it could not be told about.
pub(super) fn disconnect_from(machine: &Machine, address: &str) -> Vec<&'static str> {
    let url = format!("{address}/connect");
    Agent::all()
        .filter(|agent| {
            let file = agent.token_file(machine);
            let header = format!("@{}", file.display());
            let arguments = ["-sf", "-m10", "-X", "DELETE", "-H", &header, &url];
            file.exists() && machine::output("curl", &arguments).is_none()
        })
        .map(Agent::name)
        .collect()
}

pub(super) fn disconnect(machine: &Machine) -> Outcome {
    let mut outcome = Outcome::default();
    for agent in Agent::all() {
        match agent.disconnect(machine) {
            Ok(true) => outcome.done.push(agent.name()),
            Ok(false) => {}
            Err(error) => outcome.failed.push(format!("{}: {error:#}", agent.name())),
        }
    }
    if outcome.failed.is_empty()
        && let Err(error) = files::remove_folder(&machine.data.join("tokens"))
    {
        outcome.failed.push(format!("{error:#}"));
    }
    outcome
}

#[cfg(test)]
mod tests;
