use openmemory_ops::{
    BrokenLink, LintInput, LintOutput, PagePath, StaleBody, UncitedFile, parse_iso_date,
};

use crate::access::Actor;
use crate::lint::{self, LintQuery};
use crate::mcp::error::ToolError;
use crate::pages::read::format_time;
use crate::state::AppState;

pub(in crate::mcp) async fn lint(
    state: &AppState,
    actor: &Actor,
    input: LintInput,
) -> Result<LintOutput, ToolError> {
    let since = input
        .since
        .as_deref()
        .map(|text| {
            parse_iso_date(text).ok_or_else(|| {
                ToolError::rejected("Invalid `since`: use an ISO date such as `2026-12-01`.")
            })
        })
        .transpose()?;
    let folder = input.folder.as_deref().map(PagePath::parse).transpose()?;
    let query = LintQuery {
        since,
        folder: folder.as_ref(),
    };
    let report = lint::run(state.pool(), actor, &query).await?;
    Ok(LintOutput {
        last_dream_at: report.last_dream_at.map(format_time),
        change_groups_since: report.change_groups_since,
        stale_bodies: report
            .stale_bodies
            .into_iter()
            .map(|item| StaleBody {
                path: item.path,
                version: item.version,
                appended_entries: item.appended_entries,
                updated_at: format_time(item.updated_at),
            })
            .collect(),
        uncited_files: report
            .uncited_files
            .into_iter()
            .map(|item| UncitedFile {
                path: item.path,
                mime: item.mime,
                size: item.size,
                created_at: format_time(item.created_at),
            })
            .collect(),
        broken_links: report
            .broken_links
            .into_iter()
            .map(|item| BrokenLink {
                from_path: item.from_path,
                target: item.target,
            })
            .collect(),
        orphan_pages: report.orphan_pages,
        unindexed_folders: report.unindexed_folders,
    })
}
