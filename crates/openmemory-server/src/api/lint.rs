use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use openmemory_api::{BrokenLinkView, LintReport, Problem, StaleBodyView, UncitedFileView};
use openmemory_ops::{PagePath, parse_iso_date};
use serde::Deserialize;
use utoipa::OpenApi;

use crate::api::error::ApiError;
use crate::auth::ApiSession;
use crate::lint::{self, LintQuery};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
struct LintParams {
    since: Option<String>,
    folder: Option<String>,
}

#[derive(OpenApi)]
#[openapi(
    paths(get_lint),
    components(schemas(LintReport, StaleBodyView, UncitedFileView, BrokenLinkView))
)]
pub(super) struct Doc;

pub(super) fn router() -> Router<AppState> {
    Router::new().route("/api/lint", get(get_lint))
}

fn lint_view(report: lint::LintReport) -> LintReport {
    LintReport {
        last_dream_at: report.last_dream_at,
        change_groups_since: report.change_groups_since,
        stale_bodies: report
            .stale_bodies
            .into_iter()
            .map(|item| StaleBodyView {
                path: item.path,
                version: item.version,
                appended_entries: item.appended_entries,
                updated_at: item.updated_at,
            })
            .collect(),
        uncited_files: report
            .uncited_files
            .into_iter()
            .map(|item| UncitedFileView {
                path: item.path,
                mime: item.mime,
                size: item.size,
                created_at: item.created_at,
            })
            .collect(),
        broken_links: report
            .broken_links
            .into_iter()
            .map(|item| BrokenLinkView {
                from_path: item.from_path,
                target: item.target,
            })
            .collect(),
        orphan_pages: report.orphan_pages,
        unindexed_folders: report.unindexed_folders,
    }
}

#[utoipa::path(
    get,
    path = "/api/lint",
    tag = "lint",
    security(("session" = []), ("bearer" = [])),
    params(
        ("since" = Option<String>, Query, description = "ISO date YYYY-MM-DD; defaults to the last dream change group"),
        ("folder" = Option<String>, Query, description = "Limit the check to this folder and below"),
    ),
    responses(
        (status = 200, body = LintReport),
        (status = 400, body = Problem, content_type = "application/problem+json"),
        (status = 401, body = Problem, content_type = "application/problem+json"),
    )
)]
async fn get_lint(
    State(state): State<AppState>,
    session: ApiSession,
    Query(params): Query<LintParams>,
) -> Result<Json<LintReport>, ApiError> {
    let since = params
        .since
        .as_deref()
        .map(|text| parse_iso_date(text).ok_or(ApiError::InvalidInput("since")))
        .transpose()?;
    let folder = params
        .folder
        .as_deref()
        .map(|text| PagePath::parse(text).map_err(|_| ApiError::InvalidInput("folder")))
        .transpose()?;
    let query = LintQuery {
        since,
        folder: folder.as_ref(),
    };
    let report = lint::run(state.pool(), &session.actor, &query).await?;
    Ok(Json(lint_view(report)))
}
