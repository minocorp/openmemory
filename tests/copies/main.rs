#![expect(
    clippy::disallowed_methods,
    reason = "the tests wait outside any runtime"
)]

mod damage;
mod days;
mod s3;
mod support;

use std::os::unix::fs::PermissionsExt as _;
use std::time::Duration;

use s3::S3;
use support::{Machine, day, texts, texts_in, wait};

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
