use openmemory_ops::{PagePath, escape_like};
use sqlx::PgConnection;
use time::OffsetDateTime;

use crate::pages::guard::START_PATH;
use crate::pages::ids::{PageId, VersionNumber};
use crate::pages::scope_filter::ScopeFilter;

#[derive(Debug)]
pub(super) struct LivePage {
    pub(super) id: PageId,
    pub(super) path: String,
    pub(super) current_version: VersionNumber,
    pub(super) content: String,
    pub(super) updated_at: OffsetDateTime,
}

#[derive(Debug)]
pub(super) struct LiveFile {
    pub(super) path: String,
    pub(super) mime: String,
    pub(super) size: i64,
    pub(super) created_at: OffsetDateTime,
    pub(super) is_cited: bool,
}

#[derive(Debug)]
pub(super) struct VersionContent {
    pub(super) page_id: PageId,
    pub(super) content: String,
}

pub(super) async fn last_dream_at(
    conn: &mut PgConnection,
    scope: &ScopeFilter,
) -> Result<Option<OffsetDateTime>, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT MAX(g.last_at)
FROM change_groups AS g
WHERE lower(g.task) LIKE 'dream%'
  AND EXISTS (
    SELECT 1
    FROM page_versions AS v
    WHERE v.group_id = g.id
      AND ($1 OR v.path = $2 OR v.path = ANY($3) OR v.path LIKE ANY($4))
  )"#,
        scope.unrestricted,
        START_PATH,
        &scope.exact,
        &scope.patterns,
    )
    .fetch_one(conn)
    .await
}

pub(super) async fn count_change_groups_since(
    conn: &mut PgConnection,
    scope: &ScopeFilter,
    folder: Option<&PagePath>,
    cutoff: Option<OffsetDateTime>,
) -> Result<u32, sqlx::Error> {
    let folder_exact = folder.map(PagePath::as_str);
    let folder_pattern = folder.map(|path| format!("{}/%", escape_like(path.as_str())));
    let count = sqlx::query_scalar!(
        r#"SELECT COUNT(*) AS "count!"
FROM change_groups AS g
WHERE ($1::timestamptz IS NULL OR g.last_at > $1)
  AND EXISTS (
    SELECT 1
    FROM page_versions AS v
    WHERE v.group_id = g.id
      AND ($2 OR v.path = $3 OR v.path = ANY($4) OR v.path LIKE ANY($5))
      AND ($6::text IS NULL OR v.path = $6 OR v.path LIKE $7)
  )"#,
        cutoff,
        scope.unrestricted,
        START_PATH,
        &scope.exact,
        &scope.patterns,
        folder_exact,
        folder_pattern,
    )
    .fetch_one(conn)
    .await?;
    Ok(u32::try_from(count).unwrap_or(u32::MAX))
}

pub(super) async fn live_pages(
    conn: &mut PgConnection,
    scope: &ScopeFilter,
) -> Result<Vec<LivePage>, sqlx::Error> {
    sqlx::query_as!(
        LivePage,
        r#"SELECT
  p.id AS "id: PageId",
  p.path,
  p.current_version AS "current_version: VersionNumber",
  p.content,
  v.created_at AS updated_at
FROM pages AS p
JOIN page_versions AS v ON v.page_id = p.id AND v.n = p.current_version
WHERE p.deleted_at IS NULL
  AND ($1 OR p.path = $2 OR p.path = ANY($3) OR p.path LIKE ANY($4))
ORDER BY p.path"#,
        scope.unrestricted,
        START_PATH,
        &scope.exact,
        &scope.patterns,
    )
    .fetch_all(conn)
    .await
}

pub(super) async fn live_files(
    conn: &mut PgConnection,
    scope: &ScopeFilter,
) -> Result<Vec<LiveFile>, sqlx::Error> {
    sqlx::query_as!(
        LiveFile,
        r#"SELECT
  f.path,
  f.mime,
  f.size,
  f.created_at,
  EXISTS (
    SELECT 1
    FROM page_links AS l
    JOIN pages AS p ON p.id = l.from_page_id
    WHERE l.to_file_id = f.id
      AND p.deleted_at IS NULL
  ) AS "is_cited!"
FROM files AS f
WHERE f.deleted_at IS NULL
  AND ($1 OR f.path = ANY($2) OR f.path LIKE ANY($3))
ORDER BY f.path"#,
        scope.unrestricted,
        &scope.exact,
        &scope.patterns,
    )
    .fetch_all(conn)
    .await
}

pub(super) async fn page_versions_desc(
    conn: &mut PgConnection,
    page_ids: &[i64],
) -> Result<Vec<VersionContent>, sqlx::Error> {
    sqlx::query_as!(
        VersionContent,
        r#"SELECT
  page_id AS "page_id: PageId",
  content
FROM page_versions
WHERE page_id = ANY($1)
ORDER BY page_id, n DESC"#,
        page_ids,
    )
    .fetch_all(conn)
    .await
}
