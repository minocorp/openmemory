use crate::s3::S3;
use crate::support::{Machine, day, holds, texts_in, unpacked, wait};
use crate::{folder_place, latest_in};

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
