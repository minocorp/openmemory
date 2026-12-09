use std::sync::Arc;

use object_store::memory::InMemory;
use openmemory_ops::{Append, Replacement, WriteAction};
use sqlx::PgPool;

use super::{BrokenLink, LintQuery, run};
use crate::files::{FileContent, Files};
use crate::pages::write::write;
use crate::test_support::{age_groups, agent, create, path, scoped};
use crate::time_zone::TimeZone;

#[sqlx::test]
async fn stale_bodies_reports_pages_with_timeline_appends_without_body_edits(pool: PgPool) {
    let actor = agent(&pool, "mino", "claude").await;
    create(&pool, &actor, "clients/acme", "Current fee: 500k.\n").await;
    write(
        &pool,
        &TimeZone::utc(),
        &actor,
        &path("clients/acme"),
        WriteAction::Edit {
            replace: None,
            append: Some(Append {
                text: "Negotiated discount to 450k".to_owned(),
                source: Some("call".to_owned()),
                date: None,
            }),
        },
        None,
    )
    .await
    .unwrap();
    write(
        &pool,
        &TimeZone::utc(),
        &actor,
        &path("clients/acme"),
        WriteAction::Edit {
            replace: None,
            append: Some(Append {
                text: "Signed updated addendum".to_owned(),
                source: Some("email".to_owned()),
                date: None,
            }),
        },
        None,
    )
    .await
    .unwrap();

    create(&pool, &actor, "clients/beta", "Current fee: 300k.\n").await;
    write(
        &pool,
        &TimeZone::utc(),
        &actor,
        &path("clients/beta"),
        WriteAction::Edit {
            replace: Some(Replacement {
                old: "300k".to_owned(),
                new: "350k".to_owned(),
            }),
            append: Some(Append {
                text: "Fee raised to 350k".to_owned(),
                source: Some("call".to_owned()),
                date: None,
            }),
        },
        None,
    )
    .await
    .unwrap();

    let report = run(&pool, &actor, &LintQuery::default()).await.unwrap();
    assert_eq!(report.stale_bodies.len(), 1);
    assert_eq!(report.stale_bodies[0].path, "clients/acme");
    assert_eq!(report.stale_bodies[0].appended_entries, 2);
}

#[sqlx::test]
async fn broken_links_orphan_pages_and_unindexed_folders_are_detected(pool: PgPool) {
    let actor = agent(&pool, "mino", "claude").await;
    create(
        &pool,
        &actor,
        "start",
        "Folders: clients\nSee [[clients/acme]].\n",
    )
    .await;
    create(
        &pool,
        &actor,
        "clients/acme",
        "Linked to [[projects/missing]].\n",
    )
    .await;
    create(&pool, &actor, "projects/alpha", "Standalone note.\n").await;

    let report = run(&pool, &actor, &LintQuery::default()).await.unwrap();
    assert_eq!(
        report.broken_links,
        vec![BrokenLink {
            from_path: "clients/acme".to_owned(),
            target: "projects/missing".to_owned(),
        }]
    );
    assert_eq!(report.orphan_pages, vec!["projects/alpha"]);
    assert_eq!(report.unindexed_folders, vec!["projects"]);
}

#[sqlx::test]
async fn uncited_files_reports_files_without_page_links(pool: PgPool) {
    let actor = agent(&pool, "mino", "claude").await;
    let files = Files::new(pool.clone(), Arc::new(InMemory::new()), 1024 * 1024);
    files
        .upload(
            &actor,
            "contracts/cited.txt",
            FileContent::Text("Signed contract".to_owned()),
            "text/plain",
        )
        .await
        .unwrap();
    files
        .upload(
            &actor,
            "contracts/uncited.txt",
            FileContent::Text("Unprocessed transcript".to_owned()),
            "text/plain",
        )
        .await
        .unwrap();
    create(
        &pool,
        &actor,
        "clients/acme",
        "See [[contracts/cited.txt]].\n",
    )
    .await;

    let report = run(&pool, &actor, &LintQuery::default()).await.unwrap();
    assert_eq!(report.uncited_files.len(), 1);
    assert_eq!(report.uncited_files[0].path, "contracts/uncited.txt");
    assert_eq!(report.broken_links, Vec::<BrokenLink>::new());
}

#[sqlx::test]
async fn last_dream_task_advances_the_default_cutoff(pool: PgPool) {
    let actor = agent(&pool, "mino", "claude").await;
    create(&pool, &actor, "clients/acme", "Initial.\n").await;
    age_groups(&pool).await;
    write(
        &pool,
        &TimeZone::utc(),
        &actor,
        &path("clients/acme"),
        WriteAction::Edit {
            replace: Some(Replacement {
                old: "Initial.".to_owned(),
                new: "Consolidated.".to_owned(),
            }),
            append: None,
        },
        Some("dream 2026-12-09"),
    )
    .await
    .unwrap();

    let after_dream = run(&pool, &actor, &LintQuery::default()).await.unwrap();
    assert!(after_dream.last_dream_at.is_some());
    assert_eq!(after_dream.change_groups_since, 0);

    age_groups(&pool).await;
    create(&pool, &actor, "clients/beta", "New client.\n").await;
    let after_new = run(&pool, &actor, &LintQuery::default()).await.unwrap();
    assert_eq!(after_new.change_groups_since, 1);
}

#[sqlx::test]
async fn restricted_scope_only_sees_its_own_folders_and_does_not_leak_out_of_scope_links(
    pool: PgPool,
) {
    let admin = agent(&pool, "mino", "admin").await;
    create(
        &pool,
        &admin,
        "clients/acme",
        "Ref [[secret/hidden]] and [[clients/missing]].\n",
    )
    .await;
    create(&pool, &admin, "secret/other", "Private.\n").await;

    let limited = scoped(&admin, &["clients"], false);
    let report = run(&pool, &limited, &LintQuery::default()).await.unwrap();
    assert_eq!(
        report.broken_links,
        vec![BrokenLink {
            from_path: "clients/acme".to_owned(),
            target: "clients/missing".to_owned(),
        }]
    );
    assert_eq!(report.orphan_pages, vec!["clients/acme"]);
}
