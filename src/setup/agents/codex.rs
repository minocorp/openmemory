use std::path::{Path, PathBuf};

use anyhow::{Context, anyhow};
use serde_json::json;
use toml_edit::{DocumentMut, Item, Table, value};

use crate::setup::agents::{Endpoint, quoted};
use crate::setup::files::{self, Holds};
use crate::setup::json;
use crate::setup::machine::Machine;

const EVENTS: [&str; 2] = ["SessionStart", "UserPromptSubmit"];

pub(super) fn home(machine: &Machine) -> PathBuf {
    machine.folder("CODEX_HOME", ".codex")
}

// Neither of Codex's files holds the token: people keep both in their dotfiles.
// Says whether a hook is new or changed, which Codex runs only after its owner has trusted it.
pub(super) fn connect(machine: &Machine, endpoint: &Endpoint<'_>) -> anyhow::Result<bool> {
    let headers = endpoint.token_file.with_extension("json");
    let content = json!({"Authorization": endpoint.bearer()}).to_string();
    files::write(&headers, &content, Holds::Secret)?;
    let home = home(machine);
    set_server(&home.join("config.toml"), endpoint, &headers)?;
    let hook = json!({"hooks": [{"type": "command", "command": endpoint.hook(), "timeout": 5}]});
    let mut changed = false;
    for event in EVENTS {
        changed |= json::set_hook(&home.join("hooks.json"), event, &hook)?;
    }
    Ok(changed)
}

pub(super) fn disconnect(machine: &Machine) -> anyhow::Result<()> {
    let home = home(machine);
    remove_server(&home.join("config.toml"))?;
    for event in EVENTS {
        json::remove_hook(&home.join("hooks.json"), event)?;
    }
    files::remove(&machine.data.join("tokens/codex.json"))
}

fn read(path: &Path) -> anyhow::Result<(Option<String>, DocumentMut)> {
    let old = files::read(path)?;
    let document = old
        .as_deref()
        .unwrap_or_default()
        .parse()
        .with_context(|| format!("{} is not valid TOML and was left alone", path.display()))?;
    Ok((old, document))
}

fn set_server(path: &Path, endpoint: &Endpoint<'_>, headers: &Path) -> anyhow::Result<()> {
    let (old, mut document) = read(path)?;
    let servers = document.entry("mcp_servers").or_insert_with(|| {
        let mut table = Table::new();
        table.set_implicit(true);
        Item::Table(table)
    });
    let servers = servers.as_table_like_mut().ok_or_else(|| {
        anyhow!(
            "mcp_servers in {} is not a table, so the file was left alone",
            path.display()
        )
    })?;
    let mut server = Table::new();
    server["url"] = value(endpoint.mcp());
    server["http_headers_helper"] = value(format!("cat {}", quoted(headers)));
    server["default_tools_approval_mode"] = value("approve");
    servers.insert("openmemory", Item::Table(server));
    files::rewrite(path, old.as_deref(), &document.to_string(), Holds::Settings)
}

fn remove_server(path: &Path) -> anyhow::Result<()> {
    let (Some(old), mut document) = read(path)? else {
        return Ok(());
    };
    let Some(servers) = document
        .get_mut("mcp_servers")
        .and_then(Item::as_table_like_mut)
    else {
        return Ok(());
    };
    if servers.remove("openmemory").is_none() {
        return Ok(());
    }
    if servers.is_empty() {
        document.remove("mcp_servers");
    }
    if document.to_string().trim().is_empty() {
        return files::remove(path);
    }
    files::rewrite(path, Some(&old), &document.to_string(), Holds::Settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINE: &str = "# mine\nmodel = \"m\" # keep\n\n[mcp_servers.other]\nurl = \"https://other.example\"\n\n[projects.\"/x\"]\ntrust_level = \"trusted\"\n";

    fn machine(folder: &Path) -> (Machine, PathBuf) {
        let machine = Machine {
            home: folder.to_owned(),
            data: folder.join("my data"),
            variable: |_| None,
        };
        let token = machine.data.join("tokens/codex");
        (machine, token)
    }

    fn connect_at(machine: &Machine, token_file: &Path) -> anyhow::Result<bool> {
        connect(
            machine,
            &Endpoint {
                address: "http://127.0.0.1:6366",
                token: "tok",
                token_file,
            },
        )
    }

    fn text(path: PathBuf) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn comments_and_other_entries_stay_and_no_token_is_written_there() {
        let folder = tempfile::tempdir().unwrap();
        let (machine, token) = machine(folder.path());
        let home = folder.path().join(".codex");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("config.toml"), MINE).unwrap();
        std::fs::write(
            home.join("hooks.json"),
            "{\"hooks\":{\"SessionStart\":[{\"hooks\":[{\"type\":\"command\",\"command\":\"mine\"}]}]}}",
        )
        .unwrap();
        assert!(connect_at(&machine, &token).unwrap());
        let once = (
            text(home.join("config.toml")),
            text(home.join("hooks.json")),
        );
        assert!(!connect_at(&machine, &token).unwrap());
        assert_eq!(
            once,
            (
                text(home.join("config.toml")),
                text(home.join("hooks.json"))
            )
        );
        assert!(once.0.contains("# mine") && once.0.contains("# keep"));
        assert!(once.0.contains("[mcp_servers.openmemory]"));
        assert!(once.1.contains("\"mine\"") && once.1.contains("UserPromptSubmit"));
        assert!(!once.0.contains("tok\"") && !once.1.contains("Bearer"));
        disconnect(&machine).unwrap();
        assert_eq!(text(home.join("config.toml")), MINE);
        let hooks: serde_json::Value =
            serde_json::from_str(&text(home.join("hooks.json"))).unwrap();
        assert_eq!(
            hooks["hooks"]["SessionStart"][0]["hooks"][0]["command"],
            "mine"
        );
        assert!(hooks["hooks"].get("UserPromptSubmit").is_none());
        assert!(!token.with_extension("json").exists());
    }

    #[test]
    fn broken_files_are_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        let (machine, token) = machine(folder.path());
        let home = folder.path().join(".codex");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join("config.toml"), "[broken").unwrap();
        assert!(connect_at(&machine, &token).is_err());
        assert_eq!(text(home.join("config.toml")), "[broken");
    }
}
