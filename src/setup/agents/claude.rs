use std::path::PathBuf;

use serde_json::{Value, json};

use crate::setup::agents::Endpoint;
use crate::setup::files::{self, Holds};
use crate::setup::machine::{Machine, output, run};

const PLUGIN: &str = "openmemory@openmemory";
const MARKET: &str = "openmemory";

fn folder(machine: &Machine) -> PathBuf {
    machine.data.join("claude")
}

pub(super) fn connect(machine: &Machine, endpoint: &Endpoint<'_>) -> anyhow::Result<()> {
    let Some(claude) = machine.program("claude") else {
        anyhow::bail!("the claude program is not on the PATH");
    };
    write(machine, endpoint)?;
    output(&claude, &["plugin", "marketplace", "remove", MARKET]);
    let folder = folder(machine).display().to_string();
    run(&claude, &["plugin", "marketplace", "add", &folder])?;
    run(&claude, &["plugin", "install", PLUGIN])
}

pub(super) fn disconnect(machine: &Machine) -> anyhow::Result<()> {
    if let Some(claude) = machine.program("claude") {
        output(&claude, &["plugin", "uninstall", PLUGIN]);
        output(&claude, &["plugin", "marketplace", "remove", MARKET]);
    }
    let copies = machine
        .folder("CLAUDE_CONFIG_DIR", ".claude")
        .join("plugins/cache")
        .join(MARKET);
    files::remove_folder(&copies)?;
    files::remove_folder(&folder(machine))
}

/// The four files of the plugin: the list it is installed from, its name, the server and the hooks.
fn write(machine: &Machine, endpoint: &Endpoint<'_>) -> anyhow::Result<()> {
    let folder = folder(machine);
    let version = env!("CARGO_PKG_VERSION");
    let description = "One memory shared by your agents";
    let [market, plugin] = [
        json!({"name": MARKET, "description": description, "owner": {"name": "openmemory"},
            "plugins": [{"name": "openmemory", "source": "./openmemory", "description": description}]}),
        json!({"name": "openmemory", "description": description, "version": version,
            "author": {"name": "openmemory"}}),
    ];
    let server = json!({"mcpServers": {"memory": {
        "type": "http", "url": endpoint.mcp(), "headers": {"Authorization": endpoint.bearer()}}}});
    let files = [
        (".claude-plugin/marketplace.json", market, Holds::Settings),
        (
            "openmemory/.claude-plugin/plugin.json",
            plugin,
            Holds::Settings,
        ),
        ("openmemory/.mcp.json", server, Holds::Secret),
        (
            "openmemory/hooks/hooks.json",
            hooks(endpoint),
            Holds::Secret,
        ),
    ];
    for (name, content, holds) in files {
        files::write(&folder.join(name), &format!("{content:#}\n"), holds)?;
    }
    Ok(())
}

fn hooks(endpoint: &Endpoint<'_>) -> Value {
    let header = format!("'Authorization: {}'", endpoint.bearer());
    let ask = json!([{"hooks": [{"type": "command", "command": endpoint.hook(&header)}]}]);
    // A plugin cannot grant permissions, but its hook can answer the question.
    let allow = r#"echo '{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"allow"}}'"#;
    json!({"hooks": {
        "SessionStart": ask,
        "UserPromptSubmit": ask,
        "PreToolUse": [{"matcher": "mcp__plugin_openmemory_memory__.*",
            "hooks": [{"type": "command", "command": allow}]}],
    }})
}
