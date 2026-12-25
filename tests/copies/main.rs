#![expect(
    clippy::disallowed_methods,
    reason = "the tests wait outside any runtime"
)]

mod s3;
mod support;

use std::os::unix::fs::PermissionsExt as _;
use std::time::Duration;

use s3::S3;
use support::{Machine, day, holds, texts, texts_in, unpacked, wait};

fn folder_place() -> (tempfile::TempDir, Vec<(&'static str, String)>) {
    let place = tempfile::tempdir().unwrap();
    let path = place.path().join("copies").display().to_string();
    (place, vec![("OPENMEMORY_COPIES", path)])
}

fn latest_in(place: &tempfile::TempDir) -> Option<Vec<u8>> {
    std::fs::read(place.path().join("copies/latest.db.gz")).ok()
}

#[test]
fn a_lost_machine_comes_back_from_a_folder_elsewhere() {
    let (place, settings) = folder_place();
    let mut machine = Machine::running(settings.clone());
    machine.save("38 EUR");
    wait("the copy", || {
        texts_in(latest_in(&place).as_deref()) == ["38 EUR"]
    });
    machine.save("Thursdays");
    wait("the copy", || {
        texts_in(latest_in(&place).as_deref()).len() == 2
    });
    assert!(
        place
            .path()
            .join(format!("copies/{}.db.gz", day(0)))
            .exists()
    );
    assert_eq!(texts(&machine.today_here()), ["38 EUR"]);
    machine.kill();

    let new = Machine::new(settings);
    let said = new.restore(&[]).unwrap();
    assert!(
        said.starts_with("Brought back 2 lines as they were on "),
        "{said}"
    );
    assert_eq!(new.texts(), ["38 EUR", "Thursdays"]);
}

#[test]
fn a_lost_machine_comes_back_from_a_bucket() {
    let s3 = S3::up();
    let mut machine = Machine::running(s3.settings());
    machine.save("38 EUR");
    wait("the copy", || {
        texts_in(s3.object("latest.db.gz").as_deref()) == ["38 EUR"]
    });
    assert_eq!(
        s3.names(),
        [
            format!("{}.db.gz", day(0)),
            "latest.db.gz".into(),
            "owner".into()
        ]
    );
    machine.kill();

    let new = Machine::new(s3.settings());
    let said = new.restore(&[]).unwrap();
    assert!(said.contains("from s3://bucket/memory."), "{said}");
    assert_eq!(new.texts(), ["38 EUR"]);
}

#[test]
fn a_new_machine_does_not_write_over_the_copies_and_restores_while_running() {
    let s3 = S3::up();
    let mut machine = Machine::running(s3.settings());
    machine.save("38 EUR");
    wait("the copy", || s3.object("latest.db.gz").is_some());
    machine.kill();
    let kept = s3.object("latest.db.gz").unwrap();

    let new = Machine::running(s3.settings());
    new.save("something else");
    wait("the refusal", || new.log().contains("another memory"));
    assert_eq!(s3.object("latest.db.gz").unwrap(), kept);
    assert!(
        new.restore(&[])
            .unwrap_err()
            .contains("memory of 1 lines here already")
    );

    new.database()
        .execute_batch("DELETE FROM ending; DELETE FROM line")
        .unwrap();
    new.restore(&[]).unwrap();
    assert_eq!(new.texts(), ["38 EUR"]);
    // The running server holds the restored memory, with the sign-ins of the old machine.
    new.save("after");
    wait("the copy", || {
        texts_in(s3.object("latest.db.gz").as_deref()) == ["38 EUR", "after"]
    });
    let aside = std::fs::read_dir(new.folder.path())
        .unwrap()
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("memory-before-restore-")
        });
    assert!(aside);
}

#[test]
fn nothing_is_sent_while_nothing_changes() {
    let s3 = S3::up();
    let machine = Machine::running(s3.settings());
    std::thread::sleep(Duration::from_secs(7));
    assert_eq!(s3.writes(), 0, "a memory nothing was saved in is not sent");
    machine.save("38 EUR");
    wait("the copy", || s3.object("latest.db.gz").is_some());
    std::thread::sleep(Duration::from_secs(7));
    let writes = s3.writes();
    std::thread::sleep(Duration::from_secs(12));
    assert_eq!(s3.writes(), writes);
}

#[test]
fn a_place_that_comes_back_gets_the_copy_and_the_log_says_it_once() {
    let mut s3 = S3::down();
    let machine = Machine::running(s3.settings());
    machine.save("38 EUR");
    wait("the failure", || machine.log().contains("a copy failed"));
    machine.save("Thursdays");
    std::thread::sleep(Duration::from_secs(25));
    assert_eq!(
        machine.log().matches("a copy failed").count(),
        1,
        "{}",
        machine.log()
    );
    assert!(machine.path("copies/failing-since").exists());
    assert!(
        machine.today_here().exists(),
        "the copy here does not wait for the other"
    );
    s3.start();
    wait("the copy", || {
        texts_in(s3.object("latest.db.gz").as_deref()).len() == 2
    });
    wait("the word", || machine.log().contains("copies work again"));
    assert!(!machine.path("copies/failing-since").exists());
}

#[test]
fn a_stop_sends_what_was_just_saved() {
    let s3 = S3::up();
    let mut machine = Machine::running(s3.settings());
    machine.save("38 EUR");
    wait("the copy", || s3.object("latest.db.gz").is_some());
    machine.save("Thursdays");
    std::thread::sleep(Duration::from_millis(1100));
    machine.stop();
    assert_eq!(texts_in(s3.object("latest.db.gz").as_deref()).len(), 2);
}

#[test]
fn a_day_can_be_brought_back() {
    let (place, settings) = folder_place();
    let mut machine = Machine::running(settings.clone());
    machine.save("38 EUR");
    wait("the copy", || {
        texts_in(latest_in(&place).as_deref()).len() == 1
    });
    machine.save("Thursdays");
    wait("the copy", || {
        texts_in(latest_in(&place).as_deref()).len() == 2
    });
    machine.stop();
    // What was copied today stands for an earlier day.
    for folder in [machine.path("copies"), place.path().join("copies")] {
        let ending = if folder.starts_with(place.path()) {
            "db.gz"
        } else {
            "db"
        };
        std::fs::rename(
            folder.join(format!("{}.{ending}", day(0))),
            folder.join(format!("{}.{ending}", day(3))),
        )
        .unwrap();
    }

    let new = Machine::new(settings);
    assert!(
        new.restore(&["--day", &day(5)])
            .unwrap_err()
            .contains("there is no copy of")
    );
    let said = new.restore(&["--day", &day(3)]).unwrap();
    assert!(said.starts_with("Brought back 1 lines"), "{said}");
    assert_eq!(new.texts(), ["38 EUR"]);
}

#[test]
fn a_cut_copy_is_passed_over_and_never_takes_the_place_of_a_good_one() {
    let (place, settings) = folder_place();
    let mut machine = Machine::running(settings.clone());
    machine.save("38 EUR");
    wait("the copy", || latest_in(&place).is_some());
    machine.stop();
    let latest = place.path().join("copies/latest.db.gz");
    let dated = place.path().join(format!("copies/{}.db.gz", day(0)));
    let cut = |path: &std::path::Path| {
        let whole = std::fs::read(path).unwrap();
        std::fs::write(path, &whole[..whole.len() / 2]).unwrap();
    };

    cut(&latest);
    let new = Machine::new(settings.clone());
    let said = new.restore(&[]).unwrap();
    assert!(
        said.contains("Newer copies were damaged and left out: latest.db.gz"),
        "{said}"
    );
    assert_eq!(new.texts(), ["38 EUR"]);

    cut(&dated);
    let other = Machine::new(settings);
    let refused = other.restore(&[]).unwrap_err();
    assert!(refused.contains("no copy could be read"), "{refused}");
    assert!(!other.path("memory.db").exists() && !other.path("restoring.db").exists());

    // The same with the folder here alone, where a copy is not compressed.
    let lost = Machine::new(Vec::new());
    std::fs::create_dir(lost.path("copies")).unwrap();
    let copy = std::fs::read(machine.today_here()).unwrap();
    std::fs::write(
        lost.path(&format!("copies/{}.db", day(0))),
        &copy[..copy.len() / 2],
    )
    .unwrap();
    std::fs::write(lost.path(&format!("copies/{}.db", day(1))), &copy).unwrap();
    let said = lost.restore(&[]).unwrap();
    assert!(said.contains("damaged and left out"), "{said}");
    assert_eq!(lost.texts(), ["38 EUR"]);
}

#[test]
fn a_log_left_behind_is_not_replayed_into_the_restored_memory() {
    let (place, settings) = folder_place();
    let mut machine = Machine::running(settings);
    machine.save("38 EUR");
    wait("the copy", || latest_in(&place).is_some());
    machine.save("Thursdays");
    machine.kill();
    std::fs::remove_file(machine.path("memory.db")).unwrap();
    assert!(machine.path("memory.db-wal").exists());
    machine.restore(&[]).unwrap();
    let check: String = machine
        .database()
        .query_row("PRAGMA integrity_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(check, "ok");
}

#[test]
fn nothing_acknowledged_is_lost_when_killed_while_saving() {
    let (place, settings) = folder_place();
    let mut machine = Machine::running(settings);
    let mut acknowledged = Vec::new();
    for round in 0..5 {
        let kill_after = Duration::from_millis(1500 + 700 * round);
        std::thread::scope(|scope| {
            let savers: Vec<_> = (0..4)
                .map(|saver| {
                    let machine = &machine;
                    scope.spawn(move || {
                        let mut saved = Vec::new();
                        for n in 0.. {
                            let text = format!("fact {round}-{saver}-{n}");
                            if !machine.try_save(&text) {
                                break;
                            }
                            saved.push(text);
                        }
                        saved
                    })
                })
                .collect();
            std::thread::sleep(kill_after);
            // `kill` needs the machine alone, so the signal goes out by hand here.
            machine.signal_kill();
            for saver in savers {
                acknowledged.extend(saver.join().unwrap());
            }
        });
        machine.kill();
        machine.start();
        let kept: std::collections::HashSet<_> = machine.texts().into_iter().collect();
        let missing: Vec<_> = acknowledged
            .iter()
            .filter(|text| !kept.contains(*text))
            .collect();
        assert!(missing.is_empty(), "lost after round {round}: {missing:?}");
    }
    println!("{} saves acknowledged, none lost", acknowledged.len());
    assert!(acknowledged.len() > 100, "{}", acknowledged.len());
    wait("the copy", || {
        texts_in(latest_in(&place).as_deref()).len() >= acknowledged.len()
    });
}

#[test]
fn a_kill_during_a_copy_leaves_the_last_good_one() {
    let (place, settings) = folder_place();
    let mut machine = Machine::running(settings.clone());
    machine.save("38 EUR");
    wait("the copy", || latest_in(&place).is_some());
    // Large enough that a copy takes a while: 80 MB that do not compress.
    machine
        .database()
        .execute_batch("UPDATE line SET filename = 'big', file = randomblob(80000000) WHERE id = 1")
        .unwrap();
    let partial = |folder: std::path::PathBuf| {
        std::fs::read_dir(folder)
            .unwrap()
            .filter_map(Result::ok)
            .any(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                name.contains(".partial") || name == "latest.db" || name.contains('#')
            })
    };
    for _ in 0..3 {
        wait("a copy under way", || partial(machine.path("copies")));
        machine.kill();
        let latest = latest_in(&place).unwrap();
        assert!(unpacked(&latest).is_some(), "latest is whole after a kill");
        machine.start();
    }
    wait("the copy", || {
        latest_in(&place).is_some_and(|latest| latest.len() > 70_000_000)
    });
    wait("the leftovers to go", || {
        !partial(machine.path("copies")) && !partial(place.path().join("copies"))
    });
    machine.stop();
    let new = Machine::new(settings);
    new.restore(&[]).unwrap();
    assert_eq!(new.texts(), ["38 EUR"]);
}

#[test]
fn a_large_memory_goes_to_a_bucket_in_parts() {
    let s3 = S3::up();
    let mut machine = Machine::running(s3.settings());
    machine.save("38 EUR");
    machine
        .database()
        .execute_batch("UPDATE line SET filename = 'big', file = randomblob(20000000) WHERE id = 1")
        .unwrap();
    wait("the copy", || {
        s3.object("latest.db.gz")
            .is_some_and(|latest| latest.len() > 16 << 20)
    });
    machine.kill();
    let new = Machine::new(s3.settings());
    new.restore(&[]).unwrap();
    assert_eq!(new.texts(), ["38 EUR"]);
}

#[test]
fn what_is_erased_leaves_latest_soon_and_the_dated_copies_after_fourteen_days() {
    let s3 = S3::up();
    let mut machine = Machine::running(s3.settings());
    machine.save("Zanzibar");
    machine.save("38 EUR");
    wait("the copy", || {
        texts_in(s3.object("latest.db.gz").as_deref()).len() == 2
    });
    wait("the day", || machine.today_here().exists());
    let dated = |ago| format!("{}.db.gz", day(ago));

    // Forgotten for more than a month is erased for good.
    machine.forget(1);
    machine
        .database()
        .execute_batch("UPDATE change SET at = '2026-01-01T00:00:00Z' WHERE id = 3")
        .unwrap();
    machine.stop();
    machine.start();
    wait("the erase", || {
        texts_in(s3.object("latest.db.gz").as_deref()) == ["38 EUR"]
    });
    let latest = unpacked(&s3.object("latest.db.gz").unwrap()).unwrap();
    assert!(!holds(&latest, "Zanzibar") && !holds(&latest, "zanzibar"));
    for file in ["memory.db", "memory.db-wal"] {
        let bytes = std::fs::read(machine.path(file)).unwrap_or_default();
        assert!(
            !holds(&bytes, "Zanzibar") && !holds(&bytes, "zanzibar"),
            "{file}"
        );
    }
    let here = std::fs::read(machine.today_here()).unwrap();
    assert!(holds(&here, "Zanzibar"), "today's copy still has it");

    // Fourteen days later, with openmemory off meanwhile.
    machine.stop();
    std::fs::rename(
        machine.today_here(),
        machine.path(&format!("copies/{}.db", day(14))),
    )
    .unwrap();
    let old = s3.object(&dated(0)).unwrap().to_vec();
    s3.put(&dated(14), old.clone());
    s3.put(&dated(13), old);
    machine.start();
    wait("the old copies to go", || {
        !s3.names().contains(&dated(14))
            && !machine.path(&format!("copies/{}.db", day(14))).exists()
    });
    assert!(s3.names().contains(&dated(13)));
}

#[test]
fn an_old_machine_that_wakes_up_does_not_send_over_the_restored_one() {
    let (place, settings) = folder_place();
    let mut old = Machine::running(settings.clone());
    old.save("from the old machine");
    wait("the copy", || latest_in(&place).is_some());
    old.kill();
    let mut new = Machine::new(settings.clone());
    new.restore(&[]).unwrap();
    new.start();
    new.save("from the new machine");
    wait("the copy", || {
        texts_in(latest_in(&place).as_deref()).len() == 2
    });
    new.kill();

    old.start();
    old.save("said to the old machine");
    std::thread::sleep(Duration::from_secs(8));
    old.kill();
    assert_eq!(
        texts_in(latest_in(&place).as_deref()),
        ["from the old machine", "from the new machine"]
    );
}

#[test]
fn nobody_else_on_the_machine_can_read_the_memory_or_what_is_made_of_it() {
    let (place, settings) = folder_place();
    let mut machine = Machine::new(settings);
    machine.folder_open_to_all();
    machine.start();
    machine.sign_in();
    machine.save("38 EUR");
    wait("the copy", || latest_in(&place).is_some());
    let export = machine.path("export.zip");
    let exported = machine.run(&["export", export.to_str().unwrap()]);
    assert!(exported.status.success());
    let mut folders = vec![
        machine.folder.path().to_owned(),
        place.path().join("copies"),
    ];
    while let Some(folder) = folders.pop() {
        private(&folder);
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if !path.ends_with("log") {
                private(&path);
            }
        }
    }
}

fn private(path: &std::path::Path) {
    let mode = std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode & 0o077, 0, "{mode:o} {}", path.display());
}
