use std::ffi::OsStr;
use std::path::PathBuf;
use std::process::Command;

use anyhow::Context;

/// Where this person's things are on this machine.
#[derive(Debug, Clone)]
pub(super) struct Machine {
    pub(super) home: PathBuf,
    pub(super) data: PathBuf,
}

impl Machine {
    pub(super) fn here(data: PathBuf) -> anyhow::Result<Self> {
        let home = std::env::home_dir().context("no home folder")?;
        let data = std::path::absolute(&data).context("find the data folder")?;
        Ok(Self { home, data })
    }

    // Agents let their folder be moved by a variable of their own.
    pub(super) fn folder(&self, variable: &str, at_home: &str) -> PathBuf {
        std::env::var_os(variable)
            .filter(|value| !value.is_empty())
            .map_or_else(|| self.home.join(at_home), PathBuf::from)
    }

    pub(super) fn program(&self, name: &str) -> Option<PathBuf> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&path)
            .chain([
                self.home.join(".local/bin"),
                self.home.join(".claude/local"),
            ])
            .map(|folder| folder.join(name))
            .find(|candidate| candidate.is_file())
    }
}

pub(super) fn output<S: AsRef<OsStr>>(
    program: impl AsRef<OsStr>,
    arguments: &[S],
) -> Option<String> {
    let done = Command::new(program).args(arguments).output().ok()?;
    done.status
        .success()
        .then(|| String::from_utf8_lossy(&done.stdout).trim().to_owned())
}

pub(super) fn run<S: AsRef<OsStr> + std::fmt::Debug>(
    program: impl AsRef<OsStr>,
    arguments: &[S],
) -> anyhow::Result<()> {
    let program = program.as_ref();
    let failed = || format!("run {} {arguments:?}", program.display());
    let done = Command::new(program)
        .args(arguments)
        .output()
        .with_context(failed)?;
    if done.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&done.stderr);
    anyhow::bail!("{}: {}", failed(), said.trim())
}

pub(super) fn user_id() -> anyhow::Result<String> {
    output("id", &["-u"]).context("ask for the user id")
}

pub(super) fn owner_name() -> String {
    let full = if cfg!(target_os = "macos") {
        output("id", &["-F"])
    } else {
        user_id()
            .ok()
            .and_then(|id| output("getent", &["passwd", &id]))
            .and_then(|entry| full_name(&entry))
    };
    full.filter(|name| !name.is_empty())
        .or_else(|| output("id", &["-un"]))
        .unwrap_or_else(|| "me".to_owned())
}

fn full_name(passwd: &str) -> Option<String> {
    let gecos = passwd.split(':').nth(4)?;
    Some(gecos.split(',').next()?.trim().to_owned())
}

pub(super) fn name() -> String {
    let named = if cfg!(target_os = "macos") {
        output("scutil", &["--get", "ComputerName"])
    } else {
        output("uname", &["-n"])
    };
    named
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "this machine".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_full_name_is_the_first_part_of_the_account() {
        let entry = "kim:x:501:20:Kim Minsu,,,:/home/kim:/bin/sh";
        assert_eq!(full_name(entry).as_deref(), Some("Kim Minsu"));
    }
}
