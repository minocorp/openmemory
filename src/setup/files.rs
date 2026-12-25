use std::fs;
use std::io::{ErrorKind, Write as _};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use anyhow::Context;

pub(super) use crate::disk::remove;

const BACKUP: &str = "before-openmemory";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Holds {
    Secret,
    Settings,
}

pub(super) fn read(path: &Path) -> anyhow::Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("read {}", path.display())),
    }
}

// The file as it was before openmemory first touched it stays beside it.
pub(super) fn rewrite(
    path: &Path,
    old: Option<&str>,
    new: &str,
    holds: Holds,
) -> anyhow::Result<()> {
    if old == Some(new) {
        return match holds {
            Holds::Secret => close(path),
            Holds::Settings => Ok(()),
        };
    }
    if old.is_some_and(|old| !ours(old)) {
        let backup = beside(path, BACKUP);
        fs::copy(path, &backup).with_context(|| format!("write {}", backup.display()))?;
    }
    write(path, new, holds)
}

// `left` is what stays when all of ours is taken out, or nothing. Unless somebody changed the file
// since, it becomes what it was, to the byte; one that was only there for us goes.
pub(super) fn take_out(path: &Path, left: Option<&str>) -> anyhow::Result<()> {
    let backup = beside(path, BACKUP);
    let Some(first) = read(&backup)? else {
        return match left {
            Some(left) => write(path, left, Holds::Settings),
            None => remove(&fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())),
        };
    };
    let bare = |text: &str| -> String { text.split_whitespace().collect() };
    let same = left.is_none_or(|left| bare(left) == bare(&first));
    write(
        path,
        if same { &first } else { left.unwrap_or(&first) },
        Holds::Settings,
    )?;
    let mode = fs::metadata(&backup).map(|found| found.permissions());
    mode.and_then(|mode| fs::set_permissions(path, mode))
        .with_context(|| format!("write {}", path.display()))?;
    remove(&backup)
}

fn ours(text: &str) -> bool {
    text.contains("openmemory") || text.contains("Memory cannot be reached")
}

pub(super) fn write(path: &Path, text: &str, holds: Holds) -> anyhow::Result<()> {
    // A linked file, as dotfile managers make them, is written where it lives.
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let failed = || format!("write {}", path.display());
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder).with_context(failed)?;
    }
    let mode = match holds {
        Holds::Secret => 0o600,
        Holds::Settings => fs::metadata(&path).map_or(0o600, |found| found.permissions().mode()),
    };
    let next = beside(&path, "openmemory-new");
    remove(&next)?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&next)
        .with_context(failed)?;
    file.write_all(text.as_bytes()).with_context(failed)?;
    file.set_permissions(fs::Permissions::from_mode(mode))
        .with_context(failed)?;
    file.sync_all().with_context(failed)?;
    fs::rename(&next, &path).with_context(failed)
}

pub(super) fn remove_folder(path: &Path) -> anyhow::Result<()> {
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => {
            Err(error).with_context(|| format!("remove {}", path.display()))
        }
        _ => Ok(()),
    }
}

fn close(path: &Path) -> anyhow::Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .with_context(|| format!("protect {}", path.display()))
}

fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".");
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_rewritten_file_keeps_its_first_self_beside_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.json");
        fs::write(&path, "mine").unwrap();
        rewrite(&path, Some("mine"), "mine and openmemory", Holds::Secret).unwrap();
        rewrite(
            &path,
            Some("mine and openmemory"),
            "openmemory again",
            Holds::Secret,
        )
        .unwrap();
        assert_eq!(
            read(&beside(&path, BACKUP)).unwrap().as_deref(),
            Some("mine")
        );
        assert_eq!(read(&path).unwrap().as_deref(), Some("openmemory again"));
        assert_eq!(mode(&path), 0o600);
    }

    #[test]
    fn what_was_there_before_comes_back_to_the_byte() {
        let folder = tempfile::tempdir().unwrap();
        let (real, link) = (folder.path().join("real"), folder.path().join("link"));
        fs::write(&real, "a\r\nb").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o644)).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        for left in [Some("a\nb\n"), None] {
            rewrite(&link, Some("a\r\nb"), "a\nb\nopenmemory", Holds::Secret).unwrap();
            take_out(&link, left).unwrap();
            assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
            assert_eq!(fs::read_to_string(&real).unwrap(), "a\r\nb");
            assert_eq!(mode(&real), 0o644);
            assert!(!beside(&link, BACKUP).exists());
        }
        rewrite(&link, Some("a\r\nb"), "a\nb\nopenmemory", Holds::Secret).unwrap();
        take_out(&link, Some("a\nb\nc")).unwrap();
        assert_eq!(fs::read_to_string(&real).unwrap(), "a\nb\nc");
    }

    #[test]
    fn a_linked_file_stays_a_link() {
        let folder = tempfile::tempdir().unwrap();
        let real = folder.path().join("real");
        let link = folder.path().join("link");
        fs::write(&real, "a").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write(&link, "b", Holds::Settings).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), "b");
    }
}
