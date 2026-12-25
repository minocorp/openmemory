use std::collections::HashMap;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use anyhow::{Context, bail};
use serde::Deserialize;
use serde_json::json;

use crate::access::secret::Secret;
use crate::config::{Config, PublicUrl};
use crate::db;
use crate::setup::agents::{self, Agent};
use crate::setup::files::{self, Holds};
use crate::setup::machine::{self, Machine};
use crate::setup::service::Keeper;

const SCRIPT: &str = include_str!("connect.sh");

#[derive(Deserialize)]
struct Tokens {
    tokens: HashMap<String, String>,
}

pub(crate) fn connect_script(origin: &str, code: &str) -> String {
    let code: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .collect();
    SCRIPT
        .replace("@VERSION@", env!("CARGO_PKG_VERSION"))
        .replace("@ADDRESS@", origin)
        .replace("@CODE@", &code)
}

pub fn connect(config: Config, address: &str) -> anyhow::Result<()> {
    // Others on the machine can read a command line, so the code comes on standard input.
    let code = std::io::read_to_string(std::io::stdin()).context("read the code")?;
    let code = code.trim();
    if code.is_empty() {
        bail!("give the code on standard input, as the script from the page does");
    }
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
        Ok(Some(Secret::given(token)))
    });
    outcome.report_connected();
    if outcome.any() {
        let note = elsewhere_file(&machine);
        files::write(&note, address.origin(), Holds::Secret).context("note the address")?;
    }
    println!(
        "The agents here now use the memory at {}.",
        address.origin()
    );
    if outcome.any() {
        for sentence in leave_own_memory(&machine, Keeper::here(), &address)? {
            println!("{sentence}");
        }
    }
    Ok(())
}

// Nothing here uses a memory of this machine's own any more, and it must not seem to.
fn leave_own_memory(
    machine: &Machine,
    keeper: Keeper,
    address: &PublicUrl,
) -> anyhow::Result<Vec<String>> {
    let mut said = Vec::new();
    if keeper.installed(machine) {
        keeper.remove(machine)?;
        said.push("The memory service of this machine is stopped and removed.".to_owned());
    }
    let memory = machine.data.join("memory.db");
    if !memory.exists() {
        return Ok(said);
    }
    let lines: i64 = db::connect(&memory)
        .and_then(|db| {
            let now = "SELECT count(*) FROM line WHERE forgotten_by IS NULL";
            db.query_row(now, [], |row| row.get(0))
        })
        .with_context(|| format!("read {}", memory.display()))?;
    if lines > 0 {
        let noun = if lines == 1 { "line" } else { "lines" };
        said.push(format!(
            "This machine's own memory holds {lines} {noun}, in {}.",
            memory.display()
        ));
        said.push(format!(
            "To bring them along, run `{} export memory.zip` and give that file to {}; lines on \"me\" stay behind.",
            machine.typed(),
            address.join("/import")
        ));
    }
    Ok(said)
}

// Written beside the tokens of a memory on another machine, and gone with them.
fn elsewhere_file(machine: &Machine) -> PathBuf {
    machine.data.join("tokens/elsewhere")
}

pub(super) fn elsewhere(machine: &Machine) -> anyhow::Result<Option<String>> {
    files::read(&elsewhere_file(machine))
}

// curl does the asking: the hooks need it anyway, and it knows this machine's certificates.
fn ask(
    address: &PublicUrl,
    code: &str,
    place: &str,
    agents: &[&str],
) -> anyhow::Result<HashMap<String, String>> {
    let body = json!({"code": code, "place": place, "agents": agents}).to_string();
    let mut curl = Command::new("curl")
        .args(["-sSf", "--max-time", "30", "--data-binary", "@-"])
        .args(["-H", "Content-Type: application/json", "-H"])
        .arg(format!("Origin: {}", address.origin()))
        .arg(address.join("/connect"))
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
    use crate::app::App;

    #[test]
    fn the_script_carries_the_address_and_only_a_harmless_code() {
        let script = connect_script("https://memory.example.com", "ab-1_'; rm -rf /");
        assert!(script.contains(
            "printf '%s' 'ab-1_rm-rf' | \"$tmp/openmemory\" connect 'https://memory.example.com'"
        ));
        assert!(!script.contains('@'));
    }

    #[test]
    fn a_memory_of_this_machines_own_is_pointed_out() {
        let folder = tempfile::tempdir().unwrap();
        let machine = Machine {
            home: folder.path().to_owned(),
            data: folder.path().join(".openmemory"),
            variable: |_| None,
        };
        let address = PublicUrl::parse("https://memory.example.com").unwrap();
        let said = |machine| leave_own_memory(machine, Keeper::Nobody, &address).unwrap();
        assert_eq!(said(&machine), Vec::<String>::new());
        let app = App::open(Config::in_folder(&machine.data).unwrap()).unwrap();
        assert_eq!(said(&machine), Vec::<String>::new());
        app.db()
            .write(|tx| {
                tx.execute_batch(
                    "INSERT INTO person (name, handle, owner) VALUES ('Kim', 'kim', 1);
                     INSERT INTO change (person, agent, at) VALUES (1, 'x', '2026-12-01T00:00:00Z');
                     INSERT INTO line (subject, label, text, person, agent, at, change)
                     VALUES ('Acme', 'fee', '1', 1, 'x', '2026-12-01T00:00:00Z', 1);",
                )
            })
            .unwrap();
        let said = said(&machine).join("\n");
        assert!(said.contains("holds 1 line,"), "{said}");
        assert!(
            said.contains("memory.db") && said.contains("export memory.zip"),
            "{said}"
        );
        assert!(said.contains("https://memory.example.com/import"), "{said}");
    }
}
