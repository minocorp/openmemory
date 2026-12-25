use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::Context;

use crate::access::people::clean_name;

#[derive(Debug, Clone)]
pub(super) struct Machine {
    pub(super) home: PathBuf,
    pub(super) data: PathBuf,
    pub(super) variable: fn(&str) -> Option<OsString>,
}

impl Machine {
    pub(super) fn here(data: PathBuf) -> anyhow::Result<Self> {
        let home = std::env::home_dir().context("no home folder")?;
        let data = std::path::absolute(&data).context("find the data folder")?;
        Ok(Self {
            home,
            data,
            variable: |name| std::env::var_os(name),
        })
    }

    // Agents let their folder be moved by a variable of their own.
    pub(super) fn folder(&self, variable: &str, at_home: &str) -> PathBuf {
        (self.variable)(variable)
            .filter(|value| !value.is_empty())
            .map_or_else(|| self.home.join(at_home), PathBuf::from)
    }

    pub(super) fn on_path(&self, folder: &Path) -> bool {
        let path = (self.variable)("PATH").unwrap_or_default();
        std::env::split_paths(&path).any(|on| on == folder)
    }

    // The installed program as this person can type it: a new Mac has not got its folder on PATH.
    pub(super) fn typed(&self) -> String {
        let installed = std::env::current_exe()
            .ok()
            .filter(|program| program.starts_with(&self.home))
            .or_else(|| self.program("openmemory"));
        match installed {
            Some(program) if !program.parent().is_some_and(|folder| self.on_path(folder)) => {
                match program.strip_prefix(&self.home) {
                    Ok(under) => format!("~/{}", under.display()),
                    Err(_) => program.display().to_string(),
                }
            }
            _ => "openmemory".to_owned(),
        }
    }

    pub(super) fn program(&self, name: &str) -> Option<PathBuf> {
        let path = (self.variable)("PATH").unwrap_or_default();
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

pub(super) fn name() -> String {
    let named = if cfg!(target_os = "macos") {
        output("scutil", &["--get", "ComputerName"])
    } else {
        output("uname", &["-n"])
    };
    // The page shows it, and allows 40 characters.
    named
        .and_then(|name| clean_name(&name.chars().take(40).collect::<String>()))
        .unwrap_or_else(|| "this machine".to_owned())
}
