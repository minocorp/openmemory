use std::path::{Path, PathBuf};

use super::{Holds, Machine, files, output, run, user_id};

const UNIT: &str = "openmemory.service";

pub(super) fn file(machine: &Machine) -> PathBuf {
    machine
        .folder("XDG_CONFIG_HOME", ".config")
        .join("systemd/user")
        .join(UNIT)
}

fn systemctl(arguments: &[&str]) -> std::process::Command {
    let mut command = std::process::Command::new("systemctl");
    command.arg("--user").args(arguments);
    // A shell that did not come from a login does not say where the user's manager listens.
    if std::env::var_os("XDG_RUNTIME_DIR").is_none()
        && let Ok(user) = user_id()
    {
        command.env("XDG_RUNTIME_DIR", format!("/run/user/{user}"));
    }
    command
}

fn call(arguments: &[&str]) -> anyhow::Result<()> {
    let done = systemctl(arguments).output()?;
    if done.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&done.stderr);
    anyhow::bail!("systemctl --user {}: {}", arguments.join(" "), said.trim())
}

pub(super) fn present() -> bool {
    call(&["show-environment"]).is_ok()
}

pub(super) fn stop() -> anyhow::Result<()> {
    call(&["stop", UNIT])
}

pub(super) fn start(machine: &Machine, program: &Path) -> anyhow::Result<()> {
    files::write(&file(machine), &unit(machine, program), Holds::Settings)?;
    call(&["daemon-reload"])?;
    call(&["enable", UNIT])?;
    call(&["restart", UNIT])
}

/// Whether the service stays when nobody is logged in, asking for it if not.
pub(super) fn lingers() -> bool {
    let Ok(user) = user_id() else {
        return false;
    };
    let asked = || output("loginctl", &["show-user", &user, "--property=Linger"]);
    if asked().as_deref() == Some("Linger=yes") {
        return true;
    }
    run("loginctl", &["enable-linger", "--no-ask-password"]).is_ok()
}

pub(super) fn remove(machine: &Machine) -> anyhow::Result<()> {
    let path = file(machine);
    if !path.exists() {
        return Ok(());
    }
    call(&["disable", UNIT])?;
    files::remove(&path)?;
    call(&["daemon-reload"])
}

fn unit(machine: &Machine, program: &Path) -> String {
    let data = quoted(&format!("OPENMEMORY_DATA={}", machine.data.display()));
    let program = quoted(&program.display().to_string());
    format!(
        "[Unit]\nDescription=openmemory\nStartLimitIntervalSec=0\n\n\
         [Service]\nExecStart={program} serve\nEnvironment={data}\nRestart=always\nRestartSec=1\n\n\
         [Install]\nWantedBy=default.target\n"
    )
}

fn quoted(text: &str) -> String {
    let text = text
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    format!("\"{text}\"")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unit_quotes_folders_with_spaces() {
        let machine = Machine {
            home: "/home/a".into(),
            data: "/home/a/my memory".into(),
        };
        let text = unit(&machine, Path::new("/home/a/.local/bin/openmemory"));
        assert!(text.contains("ExecStart=\"/home/a/.local/bin/openmemory\" serve\n"));
        assert!(text.contains("Environment=\"OPENMEMORY_DATA=/home/a/my memory\"\n"));
    }
}
