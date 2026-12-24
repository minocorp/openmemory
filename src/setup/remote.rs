use std::collections::HashMap;
use std::io::Write as _;
use std::process::{Command, Stdio};

use anyhow::{Context, bail};
use serde::Deserialize;
use serde_json::json;

use crate::access::secret::Secret;
use crate::config::{Config, PublicUrl};
use crate::setup::agents::{self, Agent};
use crate::setup::machine::{self, Machine};

const SCRIPT: &str = include_str!("connect.sh");

#[derive(Deserialize)]
struct Tokens {
    tokens: HashMap<String, String>,
}

/// The script behind the one command that a second machine pastes.
pub fn connect_script(origin: &str, code: &str) -> String {
    let code: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    SCRIPT
        .replace("@VERSION@", env!("CARGO_PKG_VERSION"))
        .replace("@ADDRESS@", origin)
        .replace("@CODE@", &code)
}

pub fn connect(config: Config, address: &str, code: &str) -> anyhow::Result<()> {
    let machine = Machine::here(config.data)?;
    let Some(address) = PublicUrl::parse(address) else {
        bail!("the address must start with https://");
    };
    let found = Agent::found(&machine);
    if found.is_empty() {
        bail!("no agent found on this machine, so the code was not used");
    }
    let names: Vec<&str> = found.iter().map(|agent| agent.name()).collect();
    let tokens = ask(&address, code, &machine::name(), &names)?;
    let outcome = agents::connect(&machine, &found, address.origin(), |agent| {
        let token = tokens
            .get(agent.name())
            .with_context(|| format!("the server gave no token for {}", agent.name()))?;
        Ok(Secret::given(token))
    });
    outcome.report();
    println!(
        "The agents here now use the memory at {}.",
        address.origin()
    );
    Ok(())
}

// curl does the asking: the hooks need it anyway, and it knows this machine's certificates.
fn ask(
    address: &PublicUrl,
    code: &str,
    place: &str,
    agents: &[&str],
) -> anyhow::Result<HashMap<String, String>> {
    let body = json!({"place": place, "agents": agents}).to_string();
    let mut curl = Command::new("curl")
        .args(["-sSf", "--max-time", "30", "--data-binary", "@-"])
        .args(["-H", "Content-Type: application/json", "-H"])
        .arg(format!("Origin: {}", address.origin()))
        .arg(address.join(&format!("/connect/{code}")))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("run curl")?;
    if let Some(mut input) = curl.stdin.take() {
        input.write_all(body.as_bytes()).context("talk to curl")?;
    }
    let done = curl.wait_with_output().context("run curl")?;
    if !done.status.success() {
        bail!(
            "{} did not accept the code: {}. A code works once, for 15 minutes; make a new one on the page.",
            address.origin(),
            String::from_utf8_lossy(&done.stderr).trim()
        );
    }
    let answer: Tokens =
        serde_json::from_slice(&done.stdout).context("read the server's answer")?;
    Ok(answer.tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_carries_the_address_and_only_a_harmless_code() {
        let script = connect_script("https://memory.example.com", "ab-1_'; rm -rf /");
        assert!(script.contains("connect 'https://memory.example.com' 'ab-1_rm-rf'"));
        assert!(!script.contains('@'));
    }
}
