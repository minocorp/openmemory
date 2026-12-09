use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[schemars(transform = crate::schema::omit_null)]
pub struct LintInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(
        description = "Only inspect changes from this ISO date on, for example `2026-12-01`. Defaults to the last `dream` change group, or all history if none exists."
    )]
    pub since: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(description = "Limit the check to this folder and below, for example `customers`.")]
    pub folder: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LintOutput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_dream_at: Option<String>,
    pub change_groups_since: u32,
    pub stale_bodies: Vec<StaleBody>,
    pub uncited_files: Vec<UncitedFile>,
    pub broken_links: Vec<BrokenLink>,
    pub orphan_pages: Vec<String>,
    pub unindexed_folders: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StaleBody {
    pub path: String,
    pub version: i32,
    pub appended_entries: u32,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UncitedFile {
    pub path: String,
    pub mime: String,
    pub size: i64,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrokenLink {
    pub from_path: String,
    pub target: String,
}
