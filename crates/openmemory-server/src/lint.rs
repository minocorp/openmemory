mod queries;

#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap, HashSet};

use openmemory_ops::{Page, PagePath, PagePathError, link_targets};
use sqlx::PgPool;
use time::{Date, OffsetDateTime};

use crate::access::Actor;
use crate::pages::guard::START_PATH;
use crate::pages::ids::PageId;
use crate::pages::scope_filter::ScopeFilter;

const MAX_ITEMS_PER_KIND: usize = 50;

#[derive(Debug, thiserror::Error)]
pub(crate) enum LintError {
    #[error("invalid folder")]
    Folder(#[from] PagePathError),
    #[error("database")]
    Database(#[from] sqlx::Error),
}

#[derive(Debug, Default)]
pub(crate) struct LintQuery<'a> {
    pub(crate) since: Option<Date>,
    pub(crate) folder: Option<&'a PagePath>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LintReport {
    pub(crate) last_dream_at: Option<OffsetDateTime>,
    pub(crate) change_groups_since: u32,
    pub(crate) stale_bodies: Vec<StaleBody>,
    pub(crate) uncited_files: Vec<UncitedFile>,
    pub(crate) broken_links: Vec<BrokenLink>,
    pub(crate) orphan_pages: Vec<String>,
    pub(crate) unindexed_folders: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StaleBody {
    pub(crate) path: String,
    pub(crate) version: i32,
    pub(crate) appended_entries: u32,
    pub(crate) updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UncitedFile {
    pub(crate) path: String,
    pub(crate) mime: String,
    pub(crate) size: i64,
    pub(crate) created_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BrokenLink {
    pub(crate) from_path: String,
    pub(crate) target: String,
}

#[tracing::instrument(skip_all)]
pub(crate) async fn run(
    pool: &PgPool,
    actor: &Actor,
    query: &LintQuery<'_>,
) -> Result<LintReport, LintError> {
    let scope = ScopeFilter::of(&actor.scope);
    let mut conn = pool.acquire().await?;

    let last_dream_at = queries::last_dream_at(&mut conn, &scope).await?;
    let cutoff = query
        .since
        .map(|date| date.midnight().assume_utc())
        .or(last_dream_at);
    let change_groups_since =
        queries::count_change_groups_since(&mut conn, &scope, query.folder, cutoff).await?;

    let pages = queries::live_pages(&mut conn, &scope).await?;
    let files = queries::live_files(&mut conn, &scope).await?;

    let live_paths: HashSet<&str> = pages
        .iter()
        .map(|page| page.path.as_str())
        .chain(files.iter().map(|file| file.path.as_str()))
        .collect();

    let (broken_links, inbound_paths) = analyze_links(&pages, &live_paths, actor, query.folder);
    let orphan_pages = find_orphan_pages(&pages, &inbound_paths, query.folder);
    let uncited_files = find_uncited_files(&files, query.folder);
    let unindexed_folders = find_unindexed_folders(&pages, query.folder);
    let stale_bodies = find_stale_bodies(&mut conn, &pages, query.folder, cutoff).await?;

    Ok(LintReport {
        last_dream_at,
        change_groups_since,
        stale_bodies,
        uncited_files,
        broken_links,
        orphan_pages,
        unindexed_folders,
    })
}

fn in_folder(path: &str, folder: Option<&PagePath>) -> bool {
    let Some(folder) = folder else {
        return true;
    };
    let prefix = folder.as_str();
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn analyze_links(
    pages: &[queries::LivePage],
    live_paths: &HashSet<&str>,
    actor: &Actor,
    folder: Option<&PagePath>,
) -> (Vec<BrokenLink>, HashSet<String>) {
    let mut broken = Vec::new();
    let mut inbound = HashSet::new();
    for page in pages {
        let report_broken = in_folder(&page.path, folder);
        for target in link_targets(&page.content) {
            if !actor.scope.can_read(&target) {
                continue;
            }
            if live_paths.contains(target.as_str()) {
                if target.as_str() != page.path {
                    inbound.insert(target.to_string());
                }
            } else if report_broken && broken.len() < MAX_ITEMS_PER_KIND {
                broken.push(BrokenLink {
                    from_path: page.path.clone(),
                    target: target.to_string(),
                });
            }
        }
    }
    (broken, inbound)
}

fn find_orphan_pages(
    pages: &[queries::LivePage],
    inbound: &HashSet<String>,
    folder: Option<&PagePath>,
) -> Vec<String> {
    pages
        .iter()
        .filter(|page| {
            page.path != START_PATH
                && in_folder(&page.path, folder)
                && !inbound.contains(&page.path)
        })
        .take(MAX_ITEMS_PER_KIND)
        .map(|page| page.path.clone())
        .collect()
}

fn find_uncited_files(files: &[queries::LiveFile], folder: Option<&PagePath>) -> Vec<UncitedFile> {
    let mut uncited: Vec<UncitedFile> = files
        .iter()
        .filter(|file| !file.is_cited && in_folder(&file.path, folder))
        .map(|file| UncitedFile {
            path: file.path.clone(),
            mime: file.mime.clone(),
            size: file.size,
            created_at: file.created_at,
        })
        .collect();
    uncited.sort_by(|left, right| {
        right
            .created_at
            .cmp(&left.created_at)
            .then_with(|| left.path.cmp(&right.path))
    });
    uncited.truncate(MAX_ITEMS_PER_KIND);
    uncited
}

fn find_unindexed_folders(pages: &[queries::LivePage], folder: Option<&PagePath>) -> Vec<String> {
    if folder.is_some() {
        return Vec::new();
    }
    let Some(start) = pages.iter().find(|page| page.path == START_PATH) else {
        return Vec::new();
    };
    let top_folders: BTreeSet<&str> = pages
        .iter()
        .filter_map(|page| page.path.split_once('/').map(|(top, _)| top))
        .collect();
    top_folders
        .into_iter()
        .filter(|name| !start.content.contains(name))
        .take(MAX_ITEMS_PER_KIND)
        .map(str::to_owned)
        .collect()
}

async fn find_stale_bodies(
    conn: &mut sqlx::PgConnection,
    pages: &[queries::LivePage],
    folder: Option<&PagePath>,
    cutoff: Option<OffsetDateTime>,
) -> Result<Vec<StaleBody>, LintError> {
    let candidates: Vec<(&queries::LivePage, Page)> = pages
        .iter()
        .filter(|page| {
            page.current_version.0 > 1
                && in_folder(&page.path, folder)
                && cutoff.is_none_or(|since| page.updated_at > since)
        })
        .filter_map(|page| {
            let parsed = Page::parse(&page.content).ok()?;
            (!parsed.timeline().is_empty()).then_some((page, parsed))
        })
        .collect();
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<i64> = candidates.iter().map(|(page, _)| page.id.0).collect();
    let versions = queries::page_versions_desc(conn, &ids).await?;
    let mut by_page: HashMap<PageId, Vec<&queries::VersionContent>> = HashMap::new();
    for version in &versions {
        by_page.entry(version.page_id).or_default().push(version);
    }

    let mut stale = Vec::new();
    for (page, current) in candidates {
        let Some(history) = by_page.get(&page.id) else {
            continue;
        };
        let mut earliest_timeline_len = current.timeline().len();
        for version in history.iter().skip(1) {
            let Ok(previous) = Page::parse(&version.content) else {
                break;
            };
            if previous.body().trim_end() != current.body().trim_end()
                || previous.fields() != current.fields()
            {
                break;
            }
            earliest_timeline_len = previous.timeline().len();
        }
        let appended = current
            .timeline()
            .len()
            .saturating_sub(earliest_timeline_len);
        if let Ok(appended_entries) = u32::try_from(appended)
            && appended_entries > 0
        {
            stale.push(StaleBody {
                path: page.path.clone(),
                version: page.current_version.0,
                appended_entries,
                updated_at: page.updated_at,
            });
        }
    }
    stale.sort_by(|left, right| {
        right
            .appended_entries
            .cmp(&left.appended_entries)
            .then_with(|| left.path.cmp(&right.path))
    });
    stale.truncate(MAX_ITEMS_PER_KIND);
    Ok(stale)
}
