use std::fs::OpenOptions;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::Context;
use tokio::time::{Instant, sleep};

use crate::access::links::{self, Purpose};
use crate::access::people;
use crate::access::secret::Secret;
use crate::app::App;
use crate::copies::remove_file;

const PAGE: &str = "openmemory-sign-in.html";
const STEP: Duration = Duration::from_millis(200);

fn make_link(app: &App) -> anyhow::Result<Secret> {
    app.db()
        .write(|tx| {
            let purpose = people::owner(tx)?.map_or(Purpose::Owner, Purpose::SignIn);
            links::make(tx, purpose)
        })
        .context("make a link")
}

pub fn sign_in_link(app: &App) -> anyhow::Result<String> {
    Ok(links::url(app.config(), &make_link(app)?))
}

pub async fn open_page(app: &App) -> anyhow::Result<()> {
    let token = make_link(app)?;
    let link = links::url(app.config(), &token);
    if let Some(opener) = opener() {
        // Elsewhere than here, opening the link does not use it up, so there is nothing to wait for.
        let patience = if app.config().public_url.is_local() {
            Duration::from_secs(30)
        } else {
            Duration::from_secs(10)
        };
        let used = || links::find(&app.db().read(), &token).map(|found| found.is_none());
        let open = |page: &Path| {
            Command::new(opener)
                .arg(page)
                .status()
                .is_ok_and(|status| status.success())
        };
        if hand_over(&page_folder(app)?, &link, patience, open, used).await? {
            return Ok(());
        }
    }
    writeln!(io::stdout(), "Open this link in your browser:\n{link}")?;
    Ok(())
}

fn opener() -> Option<&'static str> {
    let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    let mac = cfg!(target_os = "macos");
    // A browser started over SSH shows on a screen the person is not looking at.
    if set("SSH_CONNECTION") || !(mac || set("DISPLAY") || set("WAYLAND_DISPLAY")) {
        return None;
    }
    Some(if mac { "open" } else { "xdg-open" })
}

// A browser packaged as a snap, as Ubuntu's Firefox is, cannot read hidden folders.
fn page_folder(app: &App) -> anyhow::Result<PathBuf> {
    if cfg!(target_os = "macos") {
        Ok(app.config().data.clone())
    } else {
        std::env::home_dir().context("no home folder")
    }
}

// Others on the machine can read a command line, and the link signs in: the browser gets a file
// that only its owner reads, and the file goes once the link has been used.
async fn hand_over(
    folder: &Path,
    link: &str,
    patience: Duration,
    open: impl FnOnce(&Path) -> bool,
    used: impl Fn() -> rusqlite::Result<bool>,
) -> anyhow::Result<bool> {
    let path = folder.join(PAGE);
    remove_file(&path)?;
    let page = format!(
        "<!doctype html><meta charset=\"utf-8\"><meta http-equiv=\"refresh\" content=\"0;url={link}\">\
         <a href=\"{link}\">Open openmemory</a>\n"
    );
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .and_then(|mut file| file.write_all(page.as_bytes()))
        .with_context(|| format!("write {}", path.display()))?;
    let mut taken = false;
    if open(&path) {
        let until = Instant::now() + patience;
        while !taken && Instant::now() < until {
            sleep(STEP).await;
            taken = used()?;
        }
    }
    remove_file(&path)?;
    Ok(taken)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    #[tokio::test]
    async fn the_browser_gets_a_private_file_that_goes_after_use() {
        let folder = tempfile::tempdir().unwrap();
        let link = "http://localhost:6366/link/secret";
        let seen = RefCell::new(None);
        let open = |page: &Path| {
            assert!(!page.display().to_string().contains("secret"));
            let mode = std::fs::metadata(page).unwrap().permissions().mode() & 0o777;
            *seen.borrow_mut() = Some((mode, std::fs::read_to_string(page).unwrap()));
            true
        };
        let patience = Duration::from_secs(5);
        let used = hand_over(folder.path(), link, patience, open, || Ok(true)).await;
        assert!(used.unwrap());
        let (mode, text) = seen.take().unwrap();
        assert_eq!(mode, 0o600);
        assert!(text.contains(&format!("url={link}")));
        assert!(!folder.path().join(PAGE).exists());
        let used = hand_over(folder.path(), link, Duration::ZERO, |_| true, || Ok(false)).await;
        assert!(!used.unwrap());
        assert!(!folder.path().join(PAGE).exists());
    }
}
