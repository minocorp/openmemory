use std::time::Duration;

use crate::support::{Machine, day, texts_in, unpacked, wait};
use crate::{folder_place, latest_in};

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
