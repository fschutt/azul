use super::*;
use crate::applyloop::{go_on, Applier, RunEnd};
use crate::crashloop::LastApply;
use crate::dryrun::ScratchFault;
use crate::skip::SkipFault;
use crate::testing::{
    log_of, place, record, release, signed, signed_by, start, trust, trust_in, Disk, Ledger, Mood,
    NOW,
};
use azlin_proto::placement::{fixture, sign::RestoreSigRefusal};

fn hash(n: u64) -> EntryHash {
    EntryHash::of(format!("entry {n}").as_bytes())
}

fn at(n: u64) -> LogIndex {
    LogIndex::new(n)
}

fn guard_at(disk: &Disk, applied: u64) -> Guard<Disk, Disk> {
    start(disk, at(applied), "1.0").expect("a start")
}

fn skip_of(n: u64) -> SignedSkip {
    signed(&record(n, format!("entry {n}").as_bytes()))
}

#[test]
fn the_decision_at_each_index() {
    let disk = Disk::new();
    let mut guard = guard_at(&disk, 49);
    let taken = guard.take_skip(skip_of(51), &trust(), NOW);
    assert_eq!(taken, Ok(Taken::Waits));

    assert_eq!(
        guard.before(at(50), hash(50)),
        Ok(Step::Apply),
        "it waits for 51"
    );
    guard.done().expect("done");
    // another entry stands at 51 than the one that was signed
    assert_eq!(guard.before(at(51), hash(99)), Ok(Step::Apply));
    // the one that was signed; this server was never stuck and skips it all the same
    assert_eq!(
        guard.before(at(51), hash(51)),
        Ok(Step::PassOver(PassOver {
            index: at(51),
            entry: hash(51)
        }))
    );
    guard.done().expect("done");
    assert_eq!(guard.applied(), at(51));
    assert!(
        disk.skips().is_empty(),
        "a used skip does not wait any longer"
    );
    assert_eq!(
        guard.take_skip(skip_of(51), &trust(), NOW),
        Ok(Taken::BehindUs { applied: at(51) })
    );
    assert_eq!(
        guard.before(at(53), hash(53)),
        Err(GuardError::NotTheNext {
            asked: at(53),
            applied: at(51)
        })
    );
}

/// Without the note nobody would count a death, so the entry is not applied.
#[test]
fn the_detector_fails_closed() {
    let disk = Disk::new();
    let mut guard = guard_at(&disk, 0);
    disk.set(Mood::Full);
    let mut state = Ledger::default();
    let end = go_on(&mut state, &mut guard, &log_of(3));
    assert!(
        matches!(end, RunEnd::Refused(GuardError::Note(_))),
        "{end:?}"
    );
    assert_eq!(state.applied(), LogIndex::ZERO);

    disk.set(Mood::Unreadable);
    assert!(matches!(
        start(&disk, LogIndex::ZERO, "1.0"),
        Err(GuardError::Skip(SkipError::Store(_)))
    ));
}

/// One write for each start, not one for each entry: a busy group has hundreds of entries in a second.
#[test]
fn only_the_first_entry_after_a_start_is_noted() {
    let disk = Disk::new();
    let mut guard = guard_at(&disk, 0);
    let mut state = Ledger::default();
    assert_eq!(
        go_on(&mut state, &mut guard, &log_of(200)),
        RunEnd::CaughtUp
    );
    assert_eq!(disk.writes(), 1);
    assert_eq!(disk.note(), LastApply::Finished);
}

#[test]
fn a_full_disk_is_not_the_fault_of_the_entry() {
    let disk = Disk::new();
    let mut guard = guard_at(&disk, 49);
    let full = ApplyFailure::Store(ScratchFault("the disk is full".into()));
    for _ in 0..10 {
        assert_eq!(guard.before(at(50), hash(50)), Ok(Step::Apply));
        assert_eq!(guard.failed(at(50), hash(50), &full), Ok(Start::Clean));
        drop(guard);
        guard = guard_at(&disk, 49); // and somebody restarts the server each time
    }
    let rule = ApplyFailure::Rule("no_such_row");
    for _ in 0..2 {
        assert_eq!(guard.before(at(50), hash(50)), Ok(Step::Apply));
        assert!(matches!(
            guard.failed(at(50), hash(50), &rule),
            Ok(Start::Again { .. })
        ));
    }
    let stuck = Stuck {
        index: at(50),
        entry: hash(50),
    };
    assert_eq!(
        guard.failed(at(50), hash(50), &rule),
        Ok(Start::Stuck(stuck))
    );
    let left = LeftAlone::Stops(stuck);
    assert_eq!(
        guard.before(at(50), hash(50)),
        Ok(Step::Stuck(left.clone()))
    );
    assert_eq!(guard.stuck(), Some(left));
}

/// The operator hears "it waits" only when it lies on the disk. A restart right after the answer still knows it.
#[test]
fn the_loop_skips_durably() {
    let disk = Disk::new();
    let mut guard = guard_at(&disk, 49);
    disk.set(Mood::Full);
    assert_eq!(
        guard.take_skip(skip_of(50), &trust(), NOW),
        Err(GuardError::Skip(SkipError::Store(SkipFault(
            "the disk is full".into()
        ))))
    );
    assert_eq!(
        guard.before(at(50), hash(50)).ok(),
        None,
        "and no note either"
    );
    disk.set(Mood::Works);
    assert_eq!(
        guard.before(at(50), hash(50)),
        Ok(Step::Apply),
        "it does not count"
    );

    assert_eq!(
        guard.take_skip(skip_of(50), &trust(), NOW),
        Ok(Taken::Waits)
    );
    assert_eq!(
        guard.take_skip(skip_of(50), &trust(), NOW),
        Ok(Taken::WaitedAlready)
    );
    drop(guard);
    let mut guard = guard_at(&disk, 49);
    assert!(matches!(
        guard.before(at(50), hash(50)),
        Ok(Step::PassOver(_))
    ));
}

/// A start after the map keys changed: only the key with this number counts.
fn start_with(disk: &Disk, applied: u64, key: u32) -> Guard<Disk, Disk> {
    let trust = trust_in(&[fixture::map_key(key)]);
    Guard::start(
        disk.clone(),
        disk.clone(),
        place(),
        &trust,
        at(applied),
        release("1.0"),
    )
    .expect("a start")
}

/// The power goes off between "passed over" in the state and the list on the disk. The next start finds a skip behind it and drops it, also
/// when the key that signed it was ended since then. RED when the signature is asked first: then the server does not start any more
/// because of a word that has done its work.
#[test]
fn a_skip_that_was_used_does_not_stop_the_next_start() {
    let disk = Disk::new();
    let mut guard = guard_at(&disk, 49);
    guard.take_skip(skip_of(50), &trust(), NOW).expect("taken");
    drop(guard);
    for key in [1, 2] {
        let mut guard = start_with(&disk, 50, key);
        assert_eq!(guard.waiting().count(), 0);
        assert_eq!(guard.stuck(), None);
        assert_eq!(guard.before(at(51), hash(51)), Ok(Step::Apply));
    }
}

/// The key was ended at once while its word waited. The server starts, goes on up to the entry and names it there. It does not try the
/// entry, because the others may have passed it over, and the next word of a key that counts leads on.
#[test]
fn a_skip_that_does_not_count_any_more_holds_the_server_at_its_entry() {
    let disk = Disk::new();
    let mut guard = guard_at(&disk, 48);
    guard.take_skip(skip_of(50), &trust(), NOW).expect("taken");
    drop(guard);
    let mut guard = start_with(&disk, 48, 2);
    assert_eq!(guard.before(at(49), hash(49)), Ok(Step::Apply));
    guard.done().expect("done");

    let fifty = Stuck {
        index: at(50),
        entry: hash(50),
    };
    let Ok(Step::Stuck(left)) = guard.before(at(50), hash(50)) else {
        panic!("it goes on behind entry 50");
    };
    assert!(
        matches!(
            &left,
            LeftAlone::SkipDoesNotHold {
                at,
                why: SkipError::Signature(RestoreSigRefusal::UnknownKey { .. })
            } if *at == fifty
        ),
        "{left:?}"
    );
    assert_eq!(guard.stuck(), Some(left));
    // AzCtl must not take it for done, and a new try is no way out
    assert_eq!(guard.waiting().count(), 0);
    assert_eq!(guard.retry(fifty), Ok(Retry::SkipWaits));

    let old = guard.take_skip(skip_of(50), &trust_in(&[fixture::map_key(2)]), NOW);
    assert!(matches!(
        old,
        Err(GuardError::Skip(SkipError::Signature(_)))
    ));
    let new = signed_by(&fixture::map_key(2), &record(50, b"entry 50"));
    let taken = guard.take_skip(new, &trust_in(&[fixture::map_key(2)]), NOW);
    assert_eq!(taken, Ok(Taken::Waits));
    assert_eq!(disk.skips().len(), 1, "the new word is in its place");
    assert!(matches!(
        guard.before(at(50), hash(50)),
        Ok(Step::PassOver(_))
    ));
    guard.done().expect("done");
    assert_eq!(guard.stuck(), None);
    assert_eq!(guard.before(at(51), hash(51)), Ok(Step::Apply));
}

/// The new word is not on the disk: the old one still holds the server at the entry.
#[test]
fn a_full_disk_does_not_lose_the_word_that_holds_the_server() {
    let disk = Disk::new();
    let mut guard = guard_at(&disk, 49);
    guard.take_skip(skip_of(50), &trust(), NOW).expect("taken");
    let mut guard = start_with(&disk, 49, 2);
    disk.set(Mood::Full);
    let new = signed_by(&fixture::map_key(2), &record(50, b"entry 50"));
    let taken = guard.take_skip(new, &trust_in(&[fixture::map_key(2)]), NOW);
    assert!(matches!(taken, Err(GuardError::Skip(SkipError::Store(_)))));
    disk.set(Mood::Works);
    assert!(matches!(
        guard.before(at(50), hash(50)),
        Ok(Step::Stuck(LeftAlone::SkipDoesNotHold { .. }))
    ));
}

/// Whoever can write on the disk of one server cannot make it pass over an entry.
#[test]
fn a_skip_on_the_disk_without_a_signature_passes_over_no_entry() {
    let disk = Disk::new();
    let mut forged = skip_of(50);
    forged.record = record(51, b"entry 51").to_bytes();
    disk.put_skips(vec![Waiting {
        signed: forged,
        taken: NOW,
    }]);
    let mut guard = guard_at(&disk, 50);
    assert_eq!(guard.waiting().count(), 0);
    assert!(matches!(
        guard.before(at(51), hash(51)),
        Ok(Step::Stuck(LeftAlone::SkipDoesNotHold {
            why: SkipError::Signature(RestoreSigRefusal::BadSignature { .. }),
            ..
        }))
    ));
}

/// What does not read names no entry. It is not known then which entry the others passed over.
#[test]
fn what_is_no_skip_stops_the_start() {
    let disk = Disk::new();
    let mut other = skip_of(50);
    other.record = b"azlin-meta-skip 1\nindex 50\n".to_vec();
    disk.put_skips(vec![Waiting {
        signed: other,
        taken: NOW,
    }]);
    assert!(matches!(
        start(&disk, at(49), "1.0"),
        Err(GuardError::Skip(SkipError::NotASkip(_)))
    ));
}

#[test]
fn two_skips_for_one_number_are_refused() {
    let disk = Disk::new();
    let mut guard = guard_at(&disk, 49);
    guard.take_skip(skip_of(50), &trust(), NOW).expect("taken");
    let other = signed(&record(50, b"another entry"));
    assert_eq!(
        guard.take_skip(other, &trust(), NOW),
        Err(GuardError::Skip(SkipError::AnotherForThisIndex(at(50))))
    );
}

#[test]
fn limits() {
    let disk = Disk::new();
    let mut guard = guard_at(&disk, 0);
    for n in 1..=MAX_SKIPS as u64 {
        assert_eq!(guard.take_skip(skip_of(n), &trust(), NOW), Ok(Taken::Waits));
    }
    assert_eq!(
        guard.take_skip(skip_of(99), &trust(), NOW),
        Err(GuardError::Skip(SkipError::TooMany))
    );
    assert_eq!(crate::crashloop::STOPS_BEFORE_GIVING_UP, 3);
    assert_eq!(MAX_SKIPS, 16);
}

/// The stuck server gets the state of another one, and goes on behind it.
#[test]
fn a_snapshot_past_the_entry_frees_a_stuck_server() {
    let disk = Disk::new();
    let mut guard = guard_at(&disk, 49);
    for _ in 0..3 {
        guard
            .failed(at(50), hash(50), &ApplyFailure::Rule("no_such_row"))
            .expect("counted");
    }
    assert!(guard.stuck().is_some());
    guard.snapshot(at(80)).expect("a snapshot");
    assert_eq!(guard.stuck(), None);
    assert_eq!(guard.before(at(81), hash(81)), Ok(Step::Apply));
}

/// Three losses of power in a row looked like a bad entry. The operator has it tried again.
#[test]
fn an_entry_can_be_tried_again() {
    let disk = Disk::new();
    let mut guard = guard_at(&disk, 49);
    for _ in 0..3 {
        assert_eq!(guard.before(at(50), hash(50)), Ok(Step::Apply));
        guard = guard_at(&disk, 49);
    }
    let fifty = Stuck {
        index: at(50),
        entry: hash(50),
    };
    assert_eq!(guard.stuck(), Some(LeftAlone::Stops(fifty)));
    let other = Stuck {
        entry: hash(99),
        ..fifty
    };
    let not_stuck = Ok(Retry::NotStuck { applied: at(49) });
    assert_eq!(guard.retry(other), not_stuck);

    disk.set(Mood::Full);
    assert!(guard.retry(fifty).is_err());
    assert_eq!(
        guard.stuck(),
        Some(LeftAlone::Stops(fifty)),
        "the note is still there"
    );
    disk.set(Mood::Works);
    assert_eq!(guard.retry(fifty), Ok(Retry::TriesAgain));
    assert_eq!(guard.stuck(), None);
    assert_eq!(disk.note(), LastApply::Finished);
    assert_eq!(guard.retry(fifty), not_stuck, "it tries already");
    // it has as many tries as the first time
    for _ in 0..3 {
        assert_eq!(guard.stuck(), None);
        assert_eq!(guard.before(at(50), hash(50)), Ok(Step::Apply));
        guard = guard_at(&disk, 49);
    }
    assert_eq!(guard.stuck(), Some(LeftAlone::Stops(fifty)));
}

#[test]
fn an_entry_with_a_skip_is_not_tried_again() {
    let disk = Disk::new();
    let mut guard = guard_at(&disk, 49);
    assert_eq!(guard.waiting().count(), 0);
    let taken = guard.take_skip(skip_of(50), &trust(), NOW);
    assert_eq!(taken, Ok(Taken::Waits));
    let fifty = Stuck {
        index: at(50),
        entry: hash(50),
    };
    assert_eq!(guard.waiting().collect::<Vec<_>>(), [fifty]);
    assert_eq!(guard.retry(fifty), Ok(Retry::SkipWaits));
}
