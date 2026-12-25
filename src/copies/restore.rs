use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use jiff::civil::Date;
use rusqlite::Connection;
use rusqlite::backup::Backup;

use crate::clock::Moment;
use crate::config::Config;
use crate::copies::place::{Kept, LATEST, PACKED, Place};
use crate::copies::{day_of, days_here, files, in_short};
use crate::{db, disk};

#[derive(Debug)]
struct Candidate<'a> {
    source: Source<'a>,
    as_of: String,
}

#[derive(Debug)]
enum Source<'a> {
    Place(&'a Place, String),
    Folder(PathBuf),
}

// Says in one sentence what came back.
pub async fn restore(config: &Config, day: Option<Date>) -> anyhow::Result<String> {
    let database = config.database();
    refuse_over_lines(&database)?;
    std::fs::create_dir_all(&config.data)
        .with_context(|| format!("create {}", config.data.display()))?;
    let place = Place::configured(config)?;
    let kept = match &place {
        Some(place) => place.list().await.map_err(|error| {
            anyhow!(
                "cannot read the copies in {}: {}",
                place.name,
                error.root_cause()
            )
        })?,
        None => Vec::new(),
    };
    let fetched = config.data.join("restoring.db");
    let mut damaged = Vec::new();
    for candidate in candidates(&config.data, place.as_ref(), kept, day) {
        let origin = match &candidate.source {
            Source::Place(place, _) => place.name.clone(),
            Source::Folder(path) => path.display().to_string(),
        };
        match retrieve(&candidate.source, &fetched).await {
            Ok(lines) => {
                let identity = make_ours(&fetched, &database)?;
                if let Some(place) = &place {
                    place.take_over(&identity).await?;
                }
                install(&config.data, &database, &fetched)?;
                let skipped = if damaged.is_empty() {
                    String::new()
                } else {
                    format!(
                        " Newer copies were damaged and left out: {}.",
                        damaged.join(", ")
                    )
                };
                return Ok(format!(
                    "Brought back {lines} lines as they were {} from {origin}.{skipped}",
                    candidate.as_of
                ));
            }
            Err(error) => {
                disk::remove(&fetched)?;
                damaged.push(match candidate.source {
                    Source::Place(_, name) => format!("{name} in {origin} ({})", in_short(&error)),
                    Source::Folder(_) => format!("{origin} ({})", in_short(&error)),
                });
            }
        }
    }
    if !damaged.is_empty() {
        bail!("no copy could be read: {}", damaged.join(", "));
    }
    match day {
        Some(day) => bail!("there is no copy of {day}"),
        None => bail!("there is no copy to bring back"),
    }
}

fn refuse_over_lines(database: &Path) -> anyhow::Result<()> {
    if !database.exists() {
        return Ok(());
    }
    let lines: i64 = db::connect(database)
        .and_then(|db| db.query_row("SELECT count(*) FROM line", [], |row| row.get(0)))
        .with_context(|| {
            format!(
                "{} cannot be read: stop openmemory and move it elsewhere, with the files beside \
                 it whose names begin the same",
                database.display()
            )
        })?;
    if lines > 0 {
        bail!(
            "there is a memory of {lines} lines here already: stop openmemory and move {} \
             elsewhere, with the files beside it whose names begin the same",
            database.display()
        );
    }
    Ok(())
}

// The second place before the folder, and in each the newest first.
fn candidates<'a>(
    data: &Path,
    place: Option<&'a Place>,
    mut kept: Vec<Kept>,
    day: Option<Date>,
) -> Vec<Candidate<'a>> {
    kept.sort_by(|a, b| (b.name == LATEST, &b.name).cmp(&(a.name == LATEST, &a.name)));
    let dated = |of: Date| format!("on {},", of.strftime("%-d %B %Y"));
    let there = kept.into_iter().filter_map(|kept| {
        let place = place?;
        let of = day_of(&kept.name, PACKED);
        let as_of = match (of, day) {
            (None, None) if kept.name == LATEST => {
                format!("on {},", Moment::from_seconds(kept.seconds).date_and_time())
            }
            (Some(of), day) if day.is_none_or(|day| day == of) => dated(of),
            _ => return None,
        };
        Some(Candidate {
            source: Source::Place(place, kept.name),
            as_of,
        })
    });
    let here = days_here(data)
        .into_iter()
        .filter(|(of, _)| day.is_none_or(|day| day == *of))
        .map(|(of, path)| Candidate {
            source: Source::Folder(path),
            as_of: dated(of),
        });
    there.chain(here).collect()
}

async fn retrieve(source: &Source<'_>, to: &Path) -> anyhow::Result<i64> {
    match source {
        Source::Place(place, name) => {
            let packed = to.with_extension("gz");
            let unpacked = match place.fetch(name, &packed).await {
                Ok(()) => files::unpack(&packed, to),
                Err(error) => Err(error),
            };
            disk::remove(&packed)?;
            unpacked?;
        }
        Source::Folder(path) => {
            std::fs::copy(path, to)?;
        }
    }
    files::checked_line_count(to)
}

// The memory gets a new identity, and what this machine signs in with goes on working in it.
fn make_ours(restored: &Path, here: &Path) -> anyhow::Result<String> {
    let db = Connection::open(restored)?;
    if here.exists() {
        db.execute("ATTACH ?1 AS here", [here.display().to_string()])?;
        db.execute_batch(
            "PRAGMA foreign_keys = ON;
             BEGIN;
             DELETE FROM connection
             WHERE token_hash IS NOT NULL
               AND (agent, place) IN (SELECT agent, place FROM here.connection);
             INSERT OR IGNORE INTO connection
               (person, agent, place, token_hash, made_at, used_at, removed_at)
             SELECT owner.id, ours.agent, ours.place, ours.token_hash, ours.made_at, ours.used_at,
               ours.removed_at
             FROM here.connection AS ours
             JOIN here.person AS us ON us.id = ours.person AND us.owner
             JOIN person AS owner ON owner.owner
             WHERE ours.token_hash IS NOT NULL AND NOT ours.limited;
             INSERT OR IGNORE INTO browser (token_hash, person, made_at, used_at)
             SELECT ours.token_hash, owner.id, ours.made_at, ours.used_at
             FROM here.browser AS ours
             JOIN here.person AS us ON us.id = ours.person AND us.owner
             JOIN person AS owner ON owner.owner;
             COMMIT;
             DETACH here;",
        )?;
    }
    Ok(db.query_row(
        "UPDATE identity SET id = lower(hex(randomblob(16))) RETURNING id",
        [],
        |row| row.get(0),
    )?)
}

fn install(data: &Path, database: &Path, restored: &Path) -> anyhow::Result<()> {
    let stamp = Moment::now().stamp();
    if database.exists() {
        // Written into the file in place, so that a running openmemory sees it at once.
        files::vacuum_into(
            database,
            &data.join(format!("memory-before-restore-{stamp}.db")),
        )?;
        let from = Connection::open(restored)?;
        let mut into = db::connect(database)?;
        Backup::new(&from, &mut into)?.run_to_completion(1024, Duration::from_millis(10), None)?;
        drop(from);
        return disk::remove(restored);
    }
    // SQLite would replay a log that was left behind into the file that takes the name.
    for ending in ["-wal", "-shm"] {
        let left = data.join(format!("memory.db{ending}"));
        if left.exists() {
            std::fs::rename(
                &left,
                data.join(format!("memory-before-restore-{stamp}.db{ending}")),
            )?;
        }
    }
    files::settle(restored, database)
}
