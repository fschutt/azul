use super::*;
use crate::testing::{release, Disk, Mood};

fn entry() -> EntryHash {
    EntryHash::of(b"entry 50")
}

const FIFTY: LogIndex = LogIndex::new(50);
const BEFORE: LogIndex = LogIndex::new(49);

fn stuck() -> Start {
    Start::Stuck(Stuck {
        index: FIFTY,
        entry: entry(),
    })
}

/// The program begins entry 50 and dies.
fn dies_at_fifty(disk: &mut Disk, name: &str) {
    before_apply(disk, FIFTY, entry(), &release(name)).expect("a note");
}

#[test]
fn the_marker_protocol() {
    let mut disk = Disk::new();
    let r1 = release("1.0");
    assert_eq!(on_start(&mut disk, BEFORE, &r1), Ok(Start::Clean));
    for stops in 1..STOPS_BEFORE_GIVING_UP {
        dies_at_fifty(&mut disk, "1.0");
        assert_eq!(
            on_start(&mut disk, BEFORE, &r1),
            Ok(Start::Again {
                index: FIFTY,
                stops
            })
        );
    }
    dies_at_fifty(&mut disk, "1.0");
    for _ in 0..3 {
        // it stays that way over more restarts
        assert_eq!(on_start(&mut disk, BEFORE, &r1), Ok(stuck()));
    }
    // until somebody says "try again"
    forget(&mut disk).expect("crossed out");
    assert_eq!(on_start(&mut disk, BEFORE, &r1), Ok(Start::Clean));
}

/// The usual end of such a fault: an update brings a program that can apply the entry. The old stops must not hold it back.
#[test]
fn another_release_tries_again() {
    let mut disk = Disk::new();
    for _ in 0..3 {
        dies_at_fifty(&mut disk, "1.0");
        on_start(&mut disk, BEFORE, &release("1.0")).expect("a start");
    }
    assert_eq!(
        on_start(&mut disk, BEFORE, &release("1.1")),
        Ok(Start::Clean)
    );
    dies_at_fifty(&mut disk, "1.1");
    assert_eq!(
        on_start(&mut disk, BEFORE, &release("1.1")),
        Ok(Start::Again {
            index: FIFTY,
            stops: 1
        })
    );
}

#[test]
fn a_different_entry_resets_the_count() {
    let mut disk = Disk::new();
    let r1 = release("1.0");
    for _ in 0..2 {
        dies_at_fifty(&mut disk, "1.0");
        on_start(&mut disk, BEFORE, &r1).expect("a start");
    }
    before_apply(&mut disk, LogIndex::new(51), EntryHash::of(b"51"), &r1).expect("a note");
    assert_eq!(
        on_start(&mut disk, FIFTY, &r1),
        Ok(Start::Again {
            index: LogIndex::new(51),
            stops: 1
        })
    );
    // the same number with another entry, as after a restore
    before_apply(&mut disk, LogIndex::new(51), EntryHash::of(b"other"), &r1).expect("a note");
    assert_eq!(
        on_start(&mut disk, FIFTY, &r1),
        Ok(Start::Again {
            index: LogIndex::new(51),
            stops: 1
        })
    );
}

/// The entry was committed, and the power went off before the note was crossed out.
#[test]
fn a_stale_marker_is_not_a_crash() {
    let mut disk = Disk::new();
    dies_at_fifty(&mut disk, "1.0");
    assert_eq!(
        on_start(&mut disk, FIFTY, &release("1.0")),
        Ok(Start::Clean)
    );
    assert_eq!(disk.note(), LastApply::Finished);
}

#[test]
fn an_apply_that_comes_back_with_an_error_counts_without_a_restart() {
    let mut disk = Disk::new();
    let r1 = release("1.0");
    for stops in 1..STOPS_BEFORE_GIVING_UP {
        assert_eq!(
            count_stop(&mut disk, FIFTY, entry(), &r1),
            Ok(Start::Again {
                index: FIFTY,
                stops
            })
        );
    }
    assert_eq!(count_stop(&mut disk, FIFTY, entry(), &r1), Ok(stuck()));
    assert_eq!(
        on_start(&mut disk, BEFORE, &r1),
        Ok(stuck()),
        "after a restart too"
    );
}

#[test]
fn a_note_that_cannot_be_read_is_not_no_note() {
    let mut disk = Disk::new();
    disk.set(Mood::Unreadable);
    assert!(on_start(&mut disk, BEFORE, &release("1.0")).is_err());
    disk.set(Mood::Full);
    assert!(before_apply(&mut disk, FIFTY, entry(), &release("1.0")).is_err());
}

/// A disk that loses writes can only make the count begin again. It never names an entry that killed nobody.
#[test]
fn a_disk_that_lies_invents_no_stop() {
    let mut disk = Disk::new();
    disk.set(Mood::Lies);
    for _ in 0..5 {
        dies_at_fifty(&mut disk, "1.0");
        assert_eq!(
            on_start(&mut disk, BEFORE, &release("1.0")),
            Ok(Start::Clean)
        );
    }
}

#[test]
fn a_note_has_one_form() {
    let marker = Marker {
        index: FIFTY,
        entry: entry(),
        stops: 2,
        release: release("1.0"),
    };
    let bytes = marker.to_bytes();
    assert_eq!(Marker::from_bytes(&bytes), Ok(marker));
    let text = String::from_utf8(bytes.clone()).expect("a text");
    for (from, to) in [
        ("stops 2", "stops 02"),
        ("stops 2", "stops 4"),
        ("stops 2", "stops +2"),
        ("index 50", "index fifty"),
        ("azlin-apply-marker 1", "azlin-apply-marker 2"),
        ("release 1.0\n", "release 1.0"),
        ("release 1.0\n", "release 1.0\nmore\n"),
    ] {
        let other = text.replace(from, to);
        assert_ne!(other, text);
        assert_eq!(
            Marker::from_bytes(other.as_bytes()),
            Err(NotAMarker),
            "{to}"
        );
    }
    for cut in 0..bytes.len() {
        assert_eq!(Marker::from_bytes(&bytes[..cut]), Err(NotAMarker));
    }
}
