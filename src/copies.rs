mod files;
mod place;
mod restore;

use std::path::{Path, PathBuf};
use std::pin::pin;
use std::time::Duration;

use anyhow::Context;
use jiff::civil::Date;
use jiff::{SignedDuration, ToSpan};
use tokio::sync::oneshot::Receiver;
use tokio::time::{Instant, interval, sleep_until, timeout};

use crate::access;
use crate::app::App;
use crate::clock::{Moment, today};
use crate::config::Config;
use crate::db;

pub(crate) use files::remove as remove_file;
pub(crate) use place::Place;
pub use restore::restore;

// The erase page promises that a copy holding an erased line is gone after this long.
const KEPT_DAYS: i64 = 14;

const FOLDER: &str = "copies";
const FAILING: &str = "failing-since";
const LOOK: Duration = Duration::from_secs(1);
const SHORTEST_GAP: Duration = Duration::from_secs(5);
const LONGEST_GAP: Duration = Duration::from_secs(25);
// `latest` holds a change at most this long after it, as far as the line allows.
const WITHIN: Duration = Duration::from_secs(30);
const LAST_SEND: Duration = Duration::from_secs(8);

// The day by which every copy of what is erased now is gone.
pub(crate) fn last_one_gone() -> String {
    Moment::now()
        .plus(SignedDuration::from_hours(24 * KEPT_DAYS))
        .full_date()
}

pub(crate) fn warning(config: &Config) -> Option<String> {
    let since = std::fs::read_to_string(marker(&config.data)).ok()?;
    let since: Moment = since.trim().parse().ok()?;
    (Moment::now().since(since) > SignedDuration::from_hours(48)).then(|| {
        format!(
            "Copies of this memory have been failing since {}. The log of openmemory says why.",
            since.full_date()
        )
    })
}

pub(crate) async fn run(app: App, place: Option<Place>, mut stop: Receiver<()>) {
    let watch = match db::connect(&app.config().database()) {
        Ok(watch) => watch,
        Err(error) => {
            tracing::error!(%error, "no copies are made");
            return;
        }
    };
    let data = app.config().data.clone();
    let mut tick = interval(LOOK);
    let (mut seen, mut checked) = (None, None::<Moment>);
    let (mut changed, mut due, mut failures) = (false, false, 0);
    let mut wait = Instant::now();
    loop {
        tokio::select! {
            _ = &mut stop => break,
            _ = tick.tick() => {}
        }
        let version = watch.query_row("PRAGMA data_version", [], |row| row.get::<_, i64>(0));
        if let Ok(version) = version
            && seen != Some(version)
        {
            seen = Some(version);
            changed = true;
        }
        if checked.is_none_or(|at| {
            at.date() != today() || Moment::now().since(at) >= SignedDuration::from_hours(1)
        }) {
            checked = Some(Moment::now());
            due = true;
            if let Err(error) = app.run(tidy).await {
                tracing::warn!(%error, "could not clear out what has expired");
            }
        }
        if !(due || changed) || Instant::now() < wait {
            continue;
        }
        let started = Instant::now();
        let mut attempt = pin!(copy(&app, place.as_ref()));
        let outcome = tokio::select! {
            outcome = &mut attempt => outcome,
            // A second copy beside it would write the same files, so this one gets the time.
            _ = &mut stop => {
                let _ = timeout(LAST_SEND, attempt).await;
                return;
            }
        };
        match outcome {
            Ok(()) => {
                if failures > 0 {
                    tracing::info!("copies work again");
                }
                (changed, due, failures) = (false, false, 0);
                let _ = std::fs::remove_file(marker(&data));
                wait = Instant::now() + gap_after(started.elapsed());
            }
            Err(error) => {
                if failures == 0 {
                    tracing::warn!(
                        error = in_short(&error),
                        "a copy failed; it is tried again until it works"
                    );
                    remember_failure(&data);
                }
                failures += 1;
                wait = Instant::now() + (SHORTEST_GAP * failures).min(LONGEST_GAP);
            }
        }
    }
    // What was saved or erased just before a stop should not wait for the next start.
    if changed && failures == 0 {
        sleep_until(wait.min(Instant::now() + SHORTEST_GAP)).await;
        let _ = timeout(LAST_SEND, copy(&app, place.as_ref())).await;
    }
}

// A change just missed waits for the rest of one copy, the gap and another copy.
fn gap_after(copy: Duration) -> Duration {
    (copy * 4)
        .clamp(SHORTEST_GAP, LONGEST_GAP)
        .min(WITHIN.saturating_sub(copy * 2))
}

// The S3 client repeats every cause in the one above it, so the first and the last are enough.
fn in_short(error: &anyhow::Error) -> String {
    let (first, root) = (error.to_string(), error.root_cause().to_string());
    if first == root {
        first
    } else {
        format!("{first}: {root}")
    }
}

fn tidy(app: &App) -> rusqlite::Result<()> {
    app.memory().delete_long_forgotten()?;
    app.db().write(|tx| access::remove_expired(tx))
}

async fn copy(app: &App, place: Option<&Place>) -> anyhow::Result<()> {
    let data = app.config().data.clone();
    let database = app.config().database();
    let local = {
        let (data, database) = (data.clone(), database.clone());
        files::blocking(move || keep_here(&data, &database)).await
    };
    if let Some(place) = place {
        place
            .send(&data, &database)
            .await
            .with_context(|| format!("copy to {}", place.name))?;
    }
    local
}

fn keep_here(data: &Path, database: &Path) -> anyhow::Result<()> {
    let folder = data.join(FOLDER);
    std::fs::create_dir_all(&folder).with_context(|| format!("create {}", folder.display()))?;
    for entry in std::fs::read_dir(&folder)? {
        let path = entry?.path();
        let name = path.file_name().and_then(|name| name.to_str());
        // What a send or a kill left behind may hold what has been erased since.
        let unfinished =
            name.is_some_and(|name| name.ends_with(".partial") || name.starts_with("latest"));
        if unfinished
            || name
                .and_then(|name| day_of(name, ".db"))
                .is_some_and(expired)
        {
            std::fs::remove_file(&path).with_context(|| format!("remove {}", path.display()))?;
        }
    }
    let now = folder.join(format!("{}.db", today()));
    if !now.exists() && files::has_saved(database)? {
        files::vacuum_into(database, &now)?;
    }
    Ok(())
}

fn days_here(data: &Path) -> Vec<(Date, PathBuf)> {
    let mut days: Vec<_> = std::fs::read_dir(data.join(FOLDER))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let day = day_of(entry.file_name().to_str()?, ".db")?;
            Some((day, entry.path()))
        })
        .collect();
    days.sort_by(|a, b| b.cmp(a));
    days
}

fn day_of(name: &str, ending: &str) -> Option<Date> {
    let day = name.strip_suffix(ending)?;
    (day.len() == 10).then(|| day.parse().ok())?
}

fn expired(day: Date) -> bool {
    day <= today().saturating_sub(KEPT_DAYS.days())
}

fn marker(data: &Path) -> PathBuf {
    data.join(FOLDER).join(FAILING)
}

fn remember_failure(data: &Path) {
    let marker = marker(data);
    if marker.exists() {
        return;
    }
    if let Err(error) = std::fs::create_dir_all(data.join(FOLDER))
        .and_then(|()| std::fs::write(marker, Moment::now().to_string()))
    {
        tracing::warn!(%error, "could not note that copies fail");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_is_kept_for_fourteen_days() {
        let ago = |days: i64| today().saturating_sub(days.days());
        assert!(!expired(today()));
        assert!(!expired(ago(KEPT_DAYS - 1)));
        assert!(expired(ago(KEPT_DAYS)));
    }

    #[test]
    fn a_slow_copy_leaves_less_time_before_the_next() {
        assert_eq!(gap_after(Duration::from_millis(50)), SHORTEST_GAP);
        assert_eq!(gap_after(Duration::from_secs(5)), Duration::from_secs(20));
        assert_eq!(gap_after(Duration::from_secs(20)), Duration::ZERO);
    }

    #[test]
    fn only_dated_files_are_copies_of_a_day() {
        assert!(day_of("2026-12-20.db", ".db").is_some());
        assert!(day_of("2026-12-20.db.gz", ".db.gz").is_some());
        for other in [
            "latest.db.gz",
            "failing-since",
            "2026-12-20.partial",
            "20261220.db",
        ] {
            assert_eq!(day_of(other, ".db"), None, "{other}");
        }
    }

    #[test]
    fn the_owner_hears_of_copies_that_have_failed_for_two_days() {
        let folder = tempfile::tempdir().unwrap();
        let config = Config::in_folder(folder.path()).unwrap();
        assert_eq!(warning(&config), None);
        remember_failure(&config.data);
        assert_eq!(warning(&config), None);
        std::fs::write(marker(&config.data), Moment::days_ago(3).to_string()).unwrap();
        assert!(warning(&config).unwrap().contains("failing since"));
    }
}
