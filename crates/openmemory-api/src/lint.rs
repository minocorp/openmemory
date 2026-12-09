use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct LintReport {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "time::serde::rfc3339::option"
    )]
    pub last_dream_at: Option<OffsetDateTime>,
    pub change_groups_since: u32,
    pub stale_bodies: Vec<StaleBodyView>,
    pub uncited_files: Vec<UncitedFileView>,
    pub broken_links: Vec<BrokenLinkView>,
    pub orphan_pages: Vec<String>,
    pub unindexed_folders: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct StaleBodyView {
    pub path: String,
    pub version: i32,
    pub appended_entries: u32,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct UncitedFileView {
    pub path: String,
    pub mime: String,
    pub size: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct BrokenLinkView {
    pub from_path: String,
    pub target: String,
}
