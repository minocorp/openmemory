use std::path::Path;

use anyhow::bail;

use crate::setup::files::{self, Holds};

const OPEN: &str = "<!-- openmemory -->";
const CLOSE: &str = "<!-- /openmemory -->";

// Said by hooks where there are hooks, and by these two lines where there are none.
pub(super) const AWAY: &str = "Memory cannot be reached: nothing can be read or saved now. If there is something to remember, tell the user that it was NOT saved.";

fn block() -> String {
    format!("{OPEN}\nIf the openmemory tools are missing or fail: {AWAY}\n{CLOSE}\n")
}

pub(super) fn add(path: &Path) -> anyhow::Result<()> {
    let old = files::read(path)?;
    let text = old.as_deref().unwrap_or_default();
    let new = match cut(text)? {
        Some((before, after)) => format!("{before}{}{after}", block()),
        None if text.is_empty() => block(),
        None => format!("{}\n\n{}", text.trim_end(), block()),
    };
    files::rewrite(path, old.as_deref(), &new, Holds::Settings)
}

pub(super) fn remove(path: &Path) -> anyhow::Result<()> {
    let Some(old) = files::read(path)? else {
        return Ok(());
    };
    let Some((before, after)) = cut(&old)? else {
        return Ok(());
    };
    let mut new = format!("{}\n{after}", before.trim_end());
    if new.trim().is_empty() {
        return files::remove(path);
    }
    new.truncate(new.trim_end().len());
    new.push('\n');
    files::rewrite(path, Some(&old), &new, Holds::Settings)
}

fn cut(text: &str) -> anyhow::Result<Option<(&str, &str)>> {
    let Some((before, rest)) = text.split_once(OPEN) else {
        return Ok(None);
    };
    let Some((_, after)) = rest.split_once(CLOSE) else {
        bail!("{OPEN} has no {CLOSE}");
    };
    Ok(Some((before, after.strip_prefix('\n').unwrap_or(after))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn the_marked_lines_come_once_and_leave_the_rest_as_it_was() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("AGENTS.md");
        std::fs::write(&path, "# Mine\n\nUse tabs.\n").unwrap();
        add(&path).unwrap();
        add(&path).unwrap();
        assert_eq!(text(&path).matches(OPEN).count(), 1);
        assert!(text(&path).starts_with("# Mine\n\nUse tabs.\n\n<!-- openmemory -->\n"));
        remove(&path).unwrap();
        assert_eq!(text(&path), "# Mine\n\nUse tabs.\n");
    }

    #[test]
    fn a_file_of_our_own_is_removed_and_a_broken_one_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("AGENTS.md");
        add(&path).unwrap();
        remove(&path).unwrap();
        assert!(!path.exists());
        std::fs::write(&path, "<!-- openmemory -->\nhalf").unwrap();
        assert!(add(&path).is_err());
        assert!(remove(&path).is_err());
        assert_eq!(text(&path), "<!-- openmemory -->\nhalf");
    }
}
