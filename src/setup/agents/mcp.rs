use std::path::PathBuf;

use serde_json::{Value, json};

use crate::setup::agents::Endpoint;
use crate::setup::files::{self, Holds};
use crate::setup::machine::Machine;
use crate::setup::{json, rules};

// No hooks here: one entry in its MCP file, two lines in its rules.
#[derive(Debug)]
pub(crate) struct McpAgent {
    pub(super) name: &'static str,
    programs: &'static [&'static str],
    // Its own folder, under the home folder or the configuration folder.
    folder: (Under, &'static str),
    moved_by: Option<&'static str>,
    file: &'static str,
    section: &'static str,
    entry: Entry,
    rules: Option<&'static str>,
}

#[derive(Debug, Clone, Copy)]
enum Under {
    Home,
    Config,
}

#[derive(Debug, Clone, Copy)]
enum Entry {
    Url,
    HttpUrl,
    ServerUrl,
    Typed(&'static str),
    Transport,
    Copilot,
    OpenCode,
}

pub(super) const MCP_AGENTS: &[McpAgent] = &[
    McpAgent {
        name: "Cursor",
        programs: &["cursor", "cursor-agent"],
        folder: (Under::Home, ".cursor"),
        moved_by: None,
        file: "mcp.json",
        section: "mcpServers",
        entry: Entry::Url,
        rules: None,
    },
    McpAgent {
        name: "Gemini CLI",
        programs: &["gemini"],
        folder: (Under::Home, ".gemini"),
        moved_by: None,
        file: "settings.json",
        section: "mcpServers",
        entry: Entry::HttpUrl,
        rules: Some("GEMINI.md"),
    },
    McpAgent {
        name: "Antigravity",
        programs: &["agy"],
        folder: (Under::Home, ".gemini"),
        moved_by: None,
        file: "config/mcp_config.json",
        section: "mcpServers",
        entry: Entry::ServerUrl,
        rules: Some("GEMINI.md"),
    },
    McpAgent {
        name: "OpenCode",
        programs: &["opencode"],
        folder: (Under::Config, "opencode"),
        moved_by: None,
        file: "opencode.json",
        section: "mcp",
        entry: Entry::OpenCode,
        rules: Some("AGENTS.md"),
    },
    McpAgent {
        name: "GitHub Copilot",
        programs: &["copilot"],
        folder: (Under::Home, ".copilot"),
        moved_by: Some("COPILOT_HOME"),
        file: "mcp-config.json",
        section: "mcpServers",
        entry: Entry::Copilot,
        rules: Some("copilot-instructions.md"),
    },
    McpAgent {
        name: "Devin",
        programs: &["devin", "devin-desktop"],
        folder: (Under::Config, "devin"),
        moved_by: None,
        file: "mcp_config.json",
        section: "mcpServers",
        entry: Entry::Transport,
        rules: Some("AGENTS.md"),
    },
    McpAgent {
        name: "Zed",
        programs: &["zed", "zeditor"],
        folder: (Under::Config, "zed"),
        moved_by: None,
        file: "settings.json",
        section: "context_servers",
        entry: Entry::Url,
        rules: Some("AGENTS.md"),
    },
    McpAgent {
        name: "Cline",
        programs: &["cline"],
        folder: (Under::Home, ".cline"),
        moved_by: Some("CLINE_DIR"),
        file: "data/settings/cline_mcp_settings.json",
        section: "mcpServers",
        entry: Entry::Typed("streamableHttp"),
        rules: None,
    },
];

impl McpAgent {
    fn folder(&self, machine: &Machine) -> PathBuf {
        let (under, name) = self.folder;
        let folder = match under {
            Under::Home => machine.home.join(name),
            Under::Config => machine.folder("XDG_CONFIG_HOME", ".config").join(name),
        };
        self.moved_by
            .and_then(machine.variable)
            .map_or(folder, PathBuf::from)
    }

    fn file(&self, machine: &Machine) -> PathBuf {
        let file = self.folder(machine).join(self.file);
        // OpenCode reads either name; the one that is there is the one in use.
        let commented = file.with_extension("jsonc");
        if matches!(self.entry, Entry::OpenCode) && commented.exists() {
            commented
        } else {
            file
        }
    }

    pub(super) fn installed(&self, machine: &Machine) -> bool {
        if self
            .programs
            .iter()
            .any(|name| machine.program(name).is_some())
        {
            return true;
        }
        match self.entry {
            // Gemini CLI and Antigravity share a folder, so it says nothing about which is here.
            Entry::HttpUrl => false,
            Entry::ServerUrl => self.folder(machine).join("config").is_dir(),
            _ => self.folder(machine).is_dir(),
        }
    }

    pub(super) fn connect(&self, machine: &Machine, endpoint: &Endpoint<'_>) -> anyhow::Result<()> {
        let entry = self.entry(endpoint)?;
        json::set(&self.file(machine), self.section, "openmemory", &entry)?;
        match self.rules_file(machine) {
            Some(path) => rules::add(&path),
            None => Ok(()),
        }
    }

    pub(super) fn disconnect(&self, machine: &Machine) -> anyhow::Result<()> {
        json::remove(&self.file(machine), self.section, "openmemory")?;
        match self.rules {
            Some(name) => rules::remove(&self.folder(machine).join(name)),
            None => Ok(()),
        }
    }

    fn rules_file(&self, machine: &Machine) -> Option<PathBuf> {
        let path = self.folder(machine).join(self.rules?);
        // Without a file of its own OpenCode reads Claude's, and a new one would hide that.
        let hides = matches!(self.entry, Entry::OpenCode)
            && !path.exists()
            && machine.home.join(".claude/CLAUDE.md").exists();
        (!hides).then_some(path)
    }

    fn entry(&self, endpoint: &Endpoint<'_>) -> anyhow::Result<Value> {
        let url = endpoint.mcp();
        let headers = json!({"Authorization": endpoint.bearer()});
        Ok(match self.entry {
            Entry::Url => json!({"url": url, "headers": headers}),
            Entry::HttpUrl => json!({"httpUrl": url, "headers": headers}),
            Entry::ServerUrl => json!({"serverUrl": url, "headers": headers}),
            Entry::Typed(kind) => json!({"type": kind, "url": url, "headers": headers}),
            Entry::Transport => json!({"url": url, "transport": "http", "headers": headers}),
            Entry::Copilot => {
                json!({"type": "http", "url": url, "headers": headers, "tools": ["*"]})
            }
            // OpenCode's file is often in dotfiles, and it can read the token from another.
            Entry::OpenCode => {
                let key = endpoint.token_file.with_extension("key");
                files::write(&key, endpoint.token, Holds::Secret)?;
                let header = format!("Bearer {{file:{}}}", key.display());
                json!({"type": "remote", "url": url, "oauth": false, "headers": {"Authorization": header}})
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn connect(agent: &McpAgent, machine: &Machine, token_file: &Path) {
        let endpoint = Endpoint {
            address: "http://127.0.0.1:6366",
            token: "tok",
            token_file,
        };
        agent.connect(machine, &endpoint).unwrap();
    }

    #[test]
    fn every_such_agent_gets_one_entry_and_loses_it_again() {
        for agent in MCP_AGENTS {
            let folder = tempfile::tempdir().unwrap();
            let machine = Machine {
                home: folder.path().to_owned(),
                data: folder.path().join(".openmemory"),
                variable: |_| None,
            };
            let token_file = machine.data.join("tokens/agent");
            connect(agent, &machine, &token_file);
            let path = agent.file(&machine);
            let once = std::fs::read_to_string(&path).unwrap();
            connect(agent, &machine, &token_file);
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                once,
                "{}",
                agent.name
            );
            let read: Value = serde_json::from_str(&once).unwrap();
            assert_eq!(read[agent.section].as_object().unwrap().len(), 1);
            agent.disconnect(&machine).unwrap();
            assert!(!path.exists(), "{}", agent.name);
        }
    }

    #[test]
    fn opencode_keeps_the_token_out_of_its_file_and_claudes_rules_in_sight() {
        let folder = tempfile::tempdir().unwrap();
        let machine = Machine {
            home: folder.path().to_owned(),
            data: folder.path().join(".openmemory"),
            variable: |_| None,
        };
        std::fs::create_dir_all(folder.path().join(".claude")).unwrap();
        std::fs::write(folder.path().join(".claude/CLAUDE.md"), "mine").unwrap();
        let opencode = MCP_AGENTS
            .iter()
            .find(|agent| agent.name == "OpenCode")
            .unwrap();
        connect(opencode, &machine, &machine.data.join("tokens/opencode"));
        let written = std::fs::read_to_string(opencode.file(&machine)).unwrap();
        assert!(written.contains("{file:") && !written.contains("Bearer tok"));
        assert!(!opencode.folder(&machine).join("AGENTS.md").exists());
    }
}
