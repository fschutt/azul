//! What is left of a device's own state after more than one restore.
//!
//! The numbers of the restores are times in seconds, so there are gaps between them.
//!
//! Implements planning/architecture.md section 2.17 ("What a restore re-anchors"), section 5.13 and section
//! 6.10 V3.

mod common;

use std::num::NonZeroU64;

use azlin_chain::{
    reanchor, verify_record, ChainId, Common, Head, HeadPin, HeadRefusal, LogEnd, PinVerdict,
    RefusalClass, Resend, ResendRange, RestoreNotice, RestoreOf, RestoreRecord, RestoreRefusal,
    RestoreRow, RestoreRows, Restores, RowName, RowsError, ShownRow, Signed, StrictTrust, TeamHead,
    VerifiedRestore,
};
use azlin_merkle::{LeafIndex, MemStore, Tree, TreeAlg};
use azlin_regbase::{EntryRead, Fits, Kept, Place, ReadList};
use azlin_seams::sim::Rng;
use azlin_seams::{hash48, AccountId, ChainSeq, RestoreEpoch, SpaceId};

use common::*;

const FIRST: u64 = 1_798_700_000;
const SECOND: u64 = 1_798_900_000;
const ANNA: AccountId = AccountId::from_bytes([1; 16]);
const PLANS: SpaceId = SpaceId::from_bytes([3; 16]);

fn log() -> ChainId {
    ChainId::team_log(ANNA)
}

fn verified(notice: &RestoreNotice) -> VerifiedRestore {
    verify_record(notice, &StrictTrust::new(&FakeRestoreVerifier)).expect("signed by the map key")
}

/// The restore `number`, from a copy that was made after the restore `before` and ends with entry `n`.
fn back_to(number: u64, before: u64, n: u64) -> RestoreNotice {
    map_signed_after(number, before, vec![head_at(log(), n, 0)])
}

/// The head of Anna's log, as the storage shows it after the restore `restores`.
fn shown(n: u64, variant: u8, restores: u64) -> Signed<TeamHead> {
    let head = head_at(log(), n, variant);
    group_signs(TeamHead {
        account: ANNA,
        place: Place {
            seq: head.seq,
            hash: head.hash,
            restores: epoch(restores),
        },
        state: hash_of_fill(7),
        times: hash_of_fill(6),
        signed: at(9_000 + n),
    })
}

/// A device that was let in after the restore `restores` and has taken Anna's entry `n`.
fn device_at(n: u64, restores: u64) -> HeadPin {
    let mut pin = HeadPin::starting_at(epoch(restores));
    assert_eq!(
        pin.offer_team(ANNA, shown(n, 0, restores), &Restores::new(), documents()),
        PinVerdict::Advanced
    );
    pin
}

fn follow(pin: &mut HeadPin, notice: &RestoreNotice) -> azlin_chain::Moved {
    let (_, done) =
        reanchor(pin, notice, &StrictTrust::new(&FakeRestoreVerifier)).expect("the newest restore");
    assert_eq!((done.moved.len(), done.kept.len()), (1, 0));
    done.moved[0]
}

fn again(from: u64, through: u64) -> ResendRange {
    ResendRange {
        chain: log(),
        from: seq(from),
        through: seq(through),
    }
}

/// A laptop was off. It stands at 97. The first restore went back to 90, others wrote on, and the second one
/// went back to 99. The numbers say that the storage is ahead, and the laptop's own 91 to 97 are gone.
#[test]
fn after_two_restores_the_range_begins_at_the_lowest_end() {
    let first = back_to(FIRST, 0, 90);
    let second = back_to(SECOND, FIRST, 99);
    let mut pin = device_at(97, 0);
    let moved = follow(&mut pin, &second);

    // Before the first record is there, the device knows which one it needs, and sends nothing wrong.
    let missing = epoch(FIRST);
    assert_eq!(
        moved.resend(&read(&[&second])),
        Resend::NotRead {
            missing,
            sure: None
        }
    );
    assert_eq!(
        moved.resend(&read(&[&first])),
        Resend::NotRead {
            missing: epoch(SECOND),
            sure: None
        }
    );
    assert_eq!(
        moved.resend(&read(&[&second, &first])),
        Resend::Range(again(91, 97))
    );
}

/// Nobody lied: the storage was set back twice while the device was off. Every step of it is told apart from
/// a storage that hides something.
#[test]
fn an_honest_storage_raises_no_alarm_after_two_restores() {
    let first = back_to(FIRST, 0, 90);
    let second = back_to(SECOND, FIRST, 99);
    let mut pin = device_at(97, 0);

    let now = shown(101, 1, SECOND);
    let verdict = pin.offer_team(ANNA, now.clone(), &Restores::new(), documents());
    let not_seen = HeadRefusal::RestoreNotSeen {
        head: epoch(SECOND),
        known: epoch(0),
    };
    assert_eq!(verdict, PinVerdict::Refused(not_seen));
    assert_eq!(verdict.alarm(&log()), None);

    let mut known = Restores::new();
    known.add(verified(&second)).expect("the first one here");
    let moved = follow(&mut pin, &second);
    assert_eq!(
        known.common_chain(&log(), epoch(SECOND), epoch(0)),
        Common::NotRead(epoch(FIRST))
    );
    // The older one is read and not followed. The pin does not move for it.
    known.add(verified(&first)).expect("the one that was named");
    assert_eq!(
        known.common_chain(&log(), epoch(SECOND), epoch(0)),
        Common::UpTo(head_at(log(), 90, 0))
    );
    assert_eq!(moved.resend(&known), Resend::Range(again(91, 97)));
    assert_eq!(pin.head(&log()), Some(head_at(log(), 99, 0)));
    assert_eq!(
        pin.offer_team(ANNA, now, &known, documents()),
        PinVerdict::Advanced
    );

    // A device that was there for both of them follows them one after the other, with the same result.
    let mut there = device_at(97, 0);
    let one = follow(&mut there, &first);
    let two = follow(&mut there, &second);
    assert_eq!(one.resend(&known), Resend::Range(again(91, 97)));
    assert_eq!(two.resend(&known), Resend::Nothing);
}

/// After the first restore somebody finds a better copy, which was made before it and ends with entry 95.
#[test]
fn a_better_copy_from_before_the_first_restore() {
    let first = back_to(FIRST, 0, 90);
    let second = back_to(SECOND, 0, 95);
    let known = read(&[&first, &second]);

    // This device never heard of the first restore. Only 96 and 97 are gone, and the first record is not needed.
    let moved = follow(&mut device_at(97, 0), &second);
    let range = Resend::Range(again(96, 97));
    assert_eq!(moved.resend(&read(&[&second])), range);
    assert_eq!(moved.resend(&known), range);

    // This one wrote up to 98 after the first restore. All of that is gone, though 95 is a higher number than 90.
    let moved = follow(&mut device_at(98, FIRST), &second);
    assert_eq!(moved.resend(&known), Resend::Range(again(91, 98)));
    assert_eq!(
        moved.resend(&read(&[&second])),
        Resend::NotRead {
            missing: epoch(FIRST),
            sure: Some(again(96, 98))
        }
    );
}

/// With such a row the way back from record to record would never end.
#[test]
fn a_row_names_only_an_earlier_restore() {
    let of_the_log = RowName::Chain(log());
    for before in [SECOND, SECOND + 1, u64::MAX] {
        let rows = chain_rows_after(before, vec![head_at(log(), 90, 0)]);
        assert_eq!(
            rows.record(epoch(SECOND), at(5_000)).err(),
            Some(RowsError::NotBefore(of_the_log))
        );
    }
    // Somebody signs one all the same.
    for number in [FIRST - 1, FIRST] {
        let mut notice = back_to(SECOND, FIRST, 90);
        notice.record.epoch = epoch(number);
        sign_record(&mut notice.record, false);
        let refusal = verify_record(&notice, &StrictTrust::new(&FakeRestoreVerifier)).err();
        assert_eq!(refusal, Some(RestoreRefusal::NotBefore(of_the_log)));
        assert_eq!(refusal.map(|why| why.class()), Some(RefusalClass::Refuse));
    }
}

/// The history after the first restore begins with entry 90. A copy that was made in it cannot end earlier.
#[test]
fn a_copy_does_not_end_before_the_history_that_it_was_made_in() {
    let first = back_to(FIRST, 0, 90);
    let other_90 = map_signed_after(SECOND, FIRST, vec![head_at(log(), 90, 1)]);
    for second in [back_to(SECOND, FIRST, 89), other_90] {
        for (one, two) in [(&first, &second), (&second, &first)] {
            let mut known = Restores::new();
            known.add(verified(one)).expect("the first one here");
            assert_eq!(
                known.add(verified(two)),
                Err(RestoreRefusal::EndsBelow {
                    list: RowName::Chain(log()),
                    later: epoch(SECOND),
                    earlier: epoch(FIRST),
                })
            );
            assert!(known.get(two.record.epoch).is_none(), "taken all the same");
        }
    }
    // Nobody wrote between the two, or the copy is older than the first restore.
    read(&[&first, &back_to(SECOND, FIRST, 90)]);
    read(&[&first, &back_to(SECOND, 0, 89)]);
}

fn log_row(number: u64, before: u64) -> RestoreRow {
    let end = match NonZeroU64::new(number) {
        Some(number) => LogEnd::Entry {
            number,
            hash: hash_of_fill(9),
        },
        None => LogEnd::Empty,
    };
    RestoreRow::Log {
        space: PLANS,
        end,
        before: epoch(before),
    }
}

/// The restore `number` with one row for Anna's team log and one for the files of a space. Each is shown by
/// itself.
fn two_lists(number: u64, before: u64, files: u64) -> [RestoreNotice; 2] {
    let rows = RestoreRows::new([
        RestoreRow::Chain {
            head: head_at(log(), 90, 0),
            before: epoch(before),
        },
        log_row(files, before),
    ])
    .expect("two different rows");
    let mut record = rows
        .record(epoch(number), at(5_000))
        .expect("an earlier one");
    sign_record(&mut record, false);
    [RowName::Chain(log()), RowName::Log(PLANS)].map(|list| RestoreNotice {
        record: record.clone(),
        rows: rows.show(|name| *name == list).expect("the proof"),
    })
}

#[test]
fn the_rows_of_one_record_can_come_one_after_the_other_and_two_records_never_have_one_number() {
    let [team, files] = two_lists(FIRST, 0, 40);
    let mut known = read(&[&team]);
    let files_of = |known: &Restores| known.common_log(&PLANS, epoch(FIRST), epoch(0));
    assert_eq!(files_of(&known), Common::NotShown(epoch(FIRST)));
    assert!(known.newest(&RowName::Log(PLANS)).is_none());

    known.add(verified(&files)).expect("the other row");
    let LogEnd::Entry { number, hash } = verified(&files).log(&PLANS).expect("its row") else {
        panic!("the row names entry 40");
    };
    assert_eq!(number.get(), 40);
    assert_eq!(
        files_of(&known),
        Common::UpTo(LogEnd::Entry { number, hash })
    );
    assert_eq!(
        known.common_chain(&log(), epoch(FIRST), epoch(0)),
        Common::UpTo(head_at(log(), 90, 0)),
        "the first row went away with the second"
    );

    let [_, another] = two_lists(FIRST, 0, 41);
    assert_eq!(
        known.add(verified(&another)),
        Err(RestoreRefusal::AnotherOne(epoch(FIRST)))
    );
}

/// Anna's log as a device has read it that has followed all restores: up to entry 101, and the entries 91 to 99 are other ones than those of
/// the time before the first restore.
struct AnnasLog<'a>(&'a Restores);

impl ReadList for AnnasLog<'_> {
    fn restores(&self) -> RestoreEpoch {
        epoch(SECOND)
    }

    fn entry(&self, seq: ChainSeq) -> EntryRead {
        match seq.get() {
            n @ 0..=90 => EntryRead::Hash(head_at(log(), n, 0).hash),
            n @ 91..=101 => EntryRead::Hash(head_at(log(), n, 1).hash),
            _ => EntryRead::NotReadYet,
        }
    }

    fn kept_since(&self, restores: RestoreEpoch) -> Kept {
        self.0.kept_since(&log(), restores, epoch(SECOND))
    }
}

/// Bob has signed a file on Monday and named the newest entry of the team log that he had read. Since then the log was set back twice. A place
/// that a restore has taken away is no fault of his, and an invented one is.
#[test]
fn a_place_from_before_two_restores_is_found_or_is_lost_and_nobody_is_blamed() {
    let named = |n: u64, variant: u8, restores: u64| Place {
        seq: seq(n),
        hash: head_at(log(), n, variant).hash,
        restores: epoch(restores),
    };
    let first = back_to(FIRST, 0, 90);
    let second = map_signed_after(SECOND, FIRST, vec![head_at(log(), 99, 1)]);
    let known = read(&[&first, &second]);
    let fits = |known: &Restores, place: Place| place.fits(&AnnasLog(known));
    for (place, expected) in [
        (named(88, 0, 0), Fits::Same),
        (named(90, 0, 0), Fits::Same),
        (named(91, 0, 0), Fits::LostWithRestore),
        (named(88, 5, 0), Fits::OtherHash),
        (named(99, 1, FIRST), Fits::Same),
        (named(100, 0, FIRST), Fits::LostWithRestore),
        (named(101, 1, SECOND), Fits::Same),
        (named(102, 1, SECOND), Fits::NotReadYet),
    ] {
        assert_eq!(fits(&known, place), expected, "{place:?}");
    }
    // Without the record of the first restore nobody can say what it took.
    assert_eq!(fits(&read(&[&second]), named(88, 0, 0)), Fits::NotKnown);
    let all = Kept::UpTo(ChainSeq::new(u64::MAX));
    assert_eq!(
        known.kept_since(&log(), epoch(FIRST), epoch(FIRST)),
        all,
        "no restore lies in between"
    );
}

/// The program of the operator made a tree in which one log stands twice. `RestoreRows` makes none, so this one is
/// put together by hand.
#[test]
fn a_record_with_two_rows_for_one_list_is_refused() {
    let rows = [log_row(40, 0), log_row(41, 0)];
    let mut tree = Tree::with_alg(TreeAlg::NEW_LOGS, MemStore::new()).expect("a tree in memory");
    for row in &rows {
        tree.append(&row.to_bytes()).expect("a tree in memory");
    }
    let mut record = RestoreRecord {
        epoch: epoch(FIRST),
        at: at(5_000),
        of: RestoreOf::Storage,
        rows: tree.size(),
        root: tree.root().expect("a tree in memory"),
        signatures: Vec::new(),
    };
    sign_record(&mut record, false);
    let notice = |place: usize| {
        let index = LeafIndex(place as u64);
        let proof = tree.inclusion_proof(index, tree.size());
        RestoreNotice {
            record: record.clone(),
            rows: vec![ShownRow {
                row: rows[place],
                index,
                path: proof.expect("a tree in memory").path,
            }],
        }
    };
    let mut known = read(&[&notice(0)]);
    known.add(verified(&notice(0))).expect("the same row again");
    let twice = RestoreRefusal::TwoRows(RowName::Log(PLANS));
    assert_eq!(known.add(verified(&notice(1))), Err(twice));
    assert_eq!(twice.class(), RefusalClass::Refuse);
    let kept = known
        .get(epoch(FIRST))
        .and_then(|restore| restore.log(&PLANS));
    assert_eq!(kept, verified(&notice(0)).log(&PLANS));
}

/// The files of one space were set back to the time before their first entry, and the team log was not.
#[test]
fn a_log_that_was_empty_has_nothing_in_common_and_the_other_lists_do_not_notice() {
    let rows = RestoreRows::new([log_row(0, FIRST)]).expect("one row");
    let mut record = rows
        .record(epoch(SECOND), at(5_000))
        .expect("an earlier one");
    sign_record(&mut record, false);
    let second = RestoreNotice {
        record,
        rows: rows.show(|_| true).expect("the proof"),
    };
    let [team, files] = two_lists(FIRST, 0, 0);
    let known = read(&[&team, &files, &second]);
    assert_eq!(
        known.common_log(&PLANS, epoch(SECOND), epoch(0)),
        Common::UpTo(LogEnd::Empty)
    );
    let newest = |list| known.newest(&list).map(VerifiedRestore::epoch);
    assert_eq!(newest(RowName::Log(PLANS)), Some(epoch(SECOND)));
    assert_eq!(newest(RowName::Chain(log())), Some(epoch(FIRST)));
}

/// The second restore brings a copy from before the first one, and the third one a copy from after the second.
#[test]
fn a_later_history_goes_on_from_some_of_the_earlier_ones() {
    const THIRD: u64 = SECOND + 100;
    let first = back_to(FIRST, 0, 90);
    let second = back_to(SECOND, 0, 95);
    let third = back_to(THIRD, SECOND, 97);
    let known = read(&[&first, &second, &third]);
    let list = RowName::Chain(log());
    let goes_on = |later, earlier| known.goes_on_from(&list, epoch(later), epoch(earlier));
    for restore in [0, FIRST, SECOND, THIRD] {
        assert_eq!(goes_on(restore, restore), Ok(true));
        assert_eq!(goes_on(restore, 0), Ok(true));
    }
    assert_eq!(goes_on(THIRD, SECOND), Ok(true));
    // What was written between the first restore and the second one is gone for good.
    assert_eq!(goes_on(SECOND, FIRST), Ok(false));
    assert_eq!(goes_on(THIRD, FIRST), Ok(false));
    // Nobody looks forward.
    assert_eq!(goes_on(FIRST, SECOND), Ok(false));

    // A record that was not read, and one that was shown without the row of this list.
    let two = read(&[&first, &third]);
    let asked = two.goes_on_from(&list, epoch(THIRD), epoch(0));
    assert_eq!(asked, Err(epoch(SECOND)));
    let other = RowName::Chain(ChainId::space(PLANS));
    let asked = known.goes_on_from(&other, epoch(SECOND), epoch(0));
    assert_eq!(asked, Err(epoch(SECOND)));
}

/// A state of a storage: the newest restore that it knows, and the numbers of its entries, each with a name
/// that no other entry ever gets.
#[derive(Clone)]
struct State {
    restores: u64,
    entries: Vec<(u64, u64)>,
}

impl State {
    fn end(&self) -> Head {
        let (number, name) = self.entries.last().expect("a list has a first entry");
        Head {
            chain: log(),
            seq: seq(*number),
            hash: hash48("azlin-chain-test-model", &[&name.to_be_bytes()]),
        }
    }
}

/// Storages are written to, copied and set back at random. Then each state that a device saw at any time is
/// compared with the storage, entry by entry, and the signed rows have to say the same.
#[test]
fn the_rows_say_the_same_as_a_comparison_of_all_entries() {
    for seed in 0..400u64 {
        let mut rng = Rng::new(0x5EE0_0000 + seed);
        let mut draw = |below: u64| rng.below(below).expect("not 0");
        let mut names = 0u64;
        let mut now = State {
            restores: 0,
            entries: vec![(1, 0)],
        };
        let mut newest = 0u64;
        let mut copies = vec![now.clone()];
        let mut seen = vec![now.clone()];
        let mut known = Restores::new();
        for _ in 0..60 {
            match draw(8) {
                0..=3 => {
                    names += 1;
                    let last = now.entries.last().expect("never empty").0;
                    now.entries.push((last + 1 + draw(3), names));
                }
                4 => copies.push(now.clone()),
                5 | 6 => seen.push(now.clone()),
                _ => {
                    let copy = copies[draw(copies.len() as u64) as usize].clone();
                    newest += 1 + draw(1_000);
                    let notice = map_signed_after(newest, copy.restores, vec![copy.end()]);
                    known.add(verified(&notice)).expect("an honest restore");
                    now = State {
                        restores: newest,
                        ..copy
                    };
                }
            }
        }
        for device in &seen {
            let same = device.entries.iter().zip(&now.entries);
            let shared = same.take_while(|(a, b)| a == b).last().map(|(a, _)| a.0);
            let mine = device.end().seq.get();
            let theirs = now.end().seq.get();
            let by_the_rows =
                match known.common_chain(&log(), epoch(now.restores), epoch(device.restores)) {
                    Common::Whole => mine.min(theirs),
                    Common::UpTo(end) => end.seq.get().min(mine),
                    Common::NotRead(number) | Common::NotShown(number) => {
                        panic!("seed {seed}: the record {number} is there")
                    }
                };
            assert_eq!(Some(by_the_rows), shared, "seed {seed}");
        }
    }
}
