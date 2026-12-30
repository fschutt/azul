//! What a device does with the signed head of a team log or of a space: the restore first, then the position, then the
//! hash.

mod common;

use std::num::NonZeroU64;

use azlin_chain::{
    compare_peer_space, compare_peer_team, reanchor, verify_after_space_head,
    verify_after_team_head, Alarm, ChainId, ChainRefusal, HeadPin, HeadRefusal, LastEntry, LogEnd,
    PeerVerdict, PinVerdict, RestoreNotice, RestoreRows, Restores, Signed, SpaceHead, SpaceLog,
    StrictTrust, TeamHead,
};
use azlin_regbase::Place;
use azlin_seams::{AccountId, SpaceId};

use common::*;

const ANNA: AccountId = AccountId::from_bytes([1; 16]);
const BEN: AccountId = AccountId::from_bytes([2; 16]);
const PLANS: SpaceId = SpaceId::from_bytes([3; 16]);

/// The head of Anna's team log: entry `n`, of which there can be several variants, after the restore `restores`.
fn team(n: u64, variant: u8, restores: u64) -> Signed<TeamHead> {
    let head = head_at(ChainId::team_log(ANNA), n, variant);
    group_signs(TeamHead {
        account: ANNA,
        place: Place {
            seq: head.seq,
            hash: head.hash,
            restores: epoch(restores),
        },
        state: hash_of_fill(7),
        signed: at(1_000 + n),
    })
}

/// The files end with entry `number`, of which there can be several variants, after the restore `restores`.
fn files(number: u64, variant: u8, restores: u64) -> SpaceLog {
    SpaceLog::At {
        entry: LastEntry {
            number: NonZeroU64::new(number).expect("not 0"),
            hash: hash_of_fill(100 + variant),
        },
        restores: epoch(restores),
    }
}

/// There is no file, and the first one gets the number `next`.
fn no_files(next: u64, restores: u64) -> SpaceLog {
    SpaceLog::Never {
        next: NonZeroU64::new(next).expect("not 0"),
        restores: epoch(restores),
    }
}

/// The head of the space PLANS, signed at `signed`: entry `n` of its member list, and its files.
fn plans(n: u64, log: SpaceLog, signed: u64) -> Signed<SpaceHead> {
    plans_after(0, n, log, signed)
}

/// As [`plans`], after the restore `restores` of the lists.
fn plans_after(restores: u64, n: u64, log: SpaceLog, signed: u64) -> Signed<SpaceHead> {
    let head = head_at(ChainId::space(PLANS), n, 0);
    group_signs(SpaceHead {
        account: ANNA,
        space: PLANS,
        place: Place {
            seq: head.seq,
            hash: head.hash,
            restores: epoch(restores),
        },
        log,
        signed: at(signed),
    })
}

/// The device has read no record of a restore.
fn offer(pin: &mut HeadPin, head: Signed<TeamHead>) -> PinVerdict {
    pin.offer_team(ANNA, head, &Restores::new(), documents())
}

fn offer_plans(pin: &mut HeadPin, head: Signed<SpaceHead>, known: &Restores) -> PinVerdict {
    pin.offer_space(ANNA, PLANS, head, known, documents())
}

fn not_seen(head: u64, known: u64) -> PinVerdict {
    PinVerdict::Refused(HeadRefusal::RestoreNotSeen {
        head: epoch(head),
        known: epoch(known),
    })
}

fn of_another(head: u64) -> PinVerdict {
    PinVerdict::Refused(HeadRefusal::RestoreOfAnotherList { head: epoch(head) })
}

/// The operator has set back the files of one space alone: its log ends with entry `end` now, 0 for none.
fn files_set_back(number: u64, space: SpaceId, end: u64) -> RestoreNotice {
    let end = match NonZeroU64::new(end) {
        Some(number) => LogEnd::Entry {
            number,
            hash: hash_of_fill(100),
        },
        None => LogEnd::Empty,
    };
    let rows = RestoreRows::of_space(space, end, epoch(0)).expect("one row");
    let mut record = rows.record(epoch(number), at(5_000)).expect("one row");
    sign_record(&mut record, false);
    RestoreNotice {
        record,
        rows: rows.show(|_| true).expect("the proof"),
    }
}

/// A device that has taken Anna's head `n`, from before every restore.
fn device_at(n: u64) -> HeadPin {
    let mut pin = HeadPin::new();
    assert_eq!(offer(&mut pin, team(n, 0, 0)), PinVerdict::Advanced);
    pin
}

/// The device reads the record of the restore `number`, after which Anna's log stands at entry `n`.
fn restored(pin: &mut HeadPin, number: u64, n: u64, variant: u8) {
    let survivor = head_at(ChainId::team_log(ANNA), n, variant);
    reanchor(
        pin,
        &map_signed(number, vec![survivor], false),
        &StrictTrust::new(&FakeRestoreVerifier),
    )
    .expect("a good record");
}

#[test]
fn a_head_moves_the_pin_forward_and_never_back() {
    let log = ChainId::team_log(ANNA);
    let mut pin = device_at(5);
    assert_eq!(offer(&mut pin, team(7, 0, 0)), PinVerdict::Advanced);
    assert_eq!(offer(&mut pin, team(7, 0, 0)), PinVerdict::Unchanged);
    assert_eq!(
        offer(&mut pin, team(6, 0, 0)),
        PinVerdict::RefusedOlder { newest: seq(7) }
    );
    assert_eq!(pin.place(&log), Some(team(7, 0, 0).told().place));
    assert_eq!(pin.team_head(ANNA), Some(&team(7, 0, 0)));
}

#[test]
fn two_heads_of_one_entry_with_two_hashes_are_two_histories() {
    let log = ChainId::team_log(ANNA);
    let mut pin = device_at(5);
    let verdict = offer(&mut pin, team(5, 1, 0));
    let alarm = Alarm::Fork {
        chain: log,
        seq: seq(5),
        have: head_at(log, 5, 0).hash,
        got: head_at(log, 5, 1).hash,
    };
    assert_eq!(verdict, PinVerdict::Fork(alarm));
    assert_eq!(pin.head(&log), Some(head_at(log, 5, 0)));
}

/// The storage was set back from entry 10 to entry 6, and four people have written since. Entry 10 has another hash
/// now, and nobody lied.
#[test]
fn a_restore_that_the_device_has_not_seen_is_no_fork() {
    let log = ChainId::team_log(ANNA);
    let mut pin = device_at(10);
    for (n, variant) in [(10, 1), (12, 1), (7, 1), (10, 0)] {
        let verdict = offer(&mut pin, team(n, variant, 100));
        assert_eq!(verdict, not_seen(100, 0));
        assert_eq!(verdict.alarm(&log), None);
        assert_eq!(pin.head(&log), Some(head_at(log, 10, 0)));
    }
    // The record comes, and the same head is taken.
    restored(&mut pin, 100, 6, 0);
    assert_eq!(offer(&mut pin, team(10, 1, 100)), PinVerdict::Advanced);
}

#[test]
fn a_position_that_a_restore_set_gets_its_signed_head() {
    let mut pin = device_at(10);
    restored(&mut pin, 100, 6, 0);
    assert_eq!(pin.team_head(ANNA), None);
    assert_eq!(offer(&mut pin, team(6, 0, 100)), PinVerdict::Unchanged);
    assert_eq!(pin.team_head(ANNA), Some(&team(6, 0, 100)));
}

#[test]
fn a_head_from_before_a_restore_is_refused_for_a_list_that_is_new_here_too() {
    let below = PinVerdict::Refused(HeadRefusal::BelowRestoreEpoch {
        head: epoch(0),
        floor: epoch(100),
    });
    let mut pin = device_at(10);
    restored(&mut pin, 100, 6, 0);
    let old = offer(&mut pin, team(11, 0, 0));
    assert_eq!(old, below);
    assert!(old.alarm(&ChainId::team_log(ANNA)).is_some());

    // The space is not pinned here yet.
    let first = offer_plans(&mut pin, plans(3, no_files(1, 0), 1_000), &Restores::new());
    assert_eq!(first, below);
    assert_eq!(pin.head(&ChainId::space(PLANS)), None);
}

/// The record of the restore `number`, which has a row for another list and none for Anna's.
fn somebody_elses(number: u64) -> RestoreNotice {
    let survivor = head_at(ChainId::team_log(BEN), 6, 0);
    map_signed(number, vec![survivor], false)
}

/// Somebody has the key of the metadata group and writes the highest number there is into a head. If a device
/// believed it, every honest head after it would come from an earlier restore, and be refused for good.
#[test]
fn a_number_of_a_restore_counts_only_with_its_record() {
    let log = ChainId::team_log(ANNA);
    let mut pin = HeadPin::new();
    let verdict = offer(&mut pin, team(4, 0, u64::MAX));
    assert_eq!(verdict, not_seen(u64::MAX, 0));
    assert_eq!(verdict.alarm(&log), None);
    assert!(pin.is_empty());
    assert_eq!(offer(&mut pin, team(4, 0, 0)), PinVerdict::Advanced);

    // The record of another restore is no record of this one.
    let known = read(&[&somebody_elses(100)]);
    let mut pin = HeadPin::new();
    let mut first = |restores| pin.offer_team(ANNA, team(4, 0, restores), &known, documents());
    assert_eq!(first(101), not_seen(101, 0));
    // This one was read. It has no row for a list that was begun after it, and needs none.
    assert_eq!(first(100), PinVerdict::Advanced);
}

/// The same for the files, which have numbers of their own.
#[test]
fn a_restore_of_the_files_counts_only_with_its_record() {
    let none = Restores::new();
    let mut pin = HeadPin::new();
    for log in [files(9, 0, u64::MAX), no_files(9, u64::MAX)] {
        let verdict = offer_plans(&mut pin, plans(3, log, 1_000), &none);
        assert_eq!(verdict, not_seen(u64::MAX, 0));
        assert!(pin.is_empty());
    }
    let honest = plans(3, files(9, 0, 0), 1_000);
    assert_eq!(offer_plans(&mut pin, honest, &none), PinVerdict::Advanced);

    let known = read(&[&files_set_back(100, PLANS, 4)]);
    let mut pin = HeadPin::new();
    let after = plans(3, files(5, 1, 100), 1_000);
    assert_eq!(offer_plans(&mut pin, after, &known), PinVerdict::Advanced);
}

/// A new device hears of the list for the first time after a restore, and is then shown a head from before it.
#[test]
fn a_head_from_an_earlier_restore_than_the_remembered_one_is_refused() {
    let mut pin = HeadPin::new();
    let known = read(&[&somebody_elses(100)]);
    assert_eq!(
        pin.offer_team(ANNA, team(4, 0, 100), &known, documents()),
        PinVerdict::Advanced
    );
    assert_eq!(
        offer(&mut pin, team(9, 0, 0)),
        PinVerdict::Refused(HeadRefusal::BelowRestoreEpoch {
            head: epoch(0),
            floor: epoch(100),
        })
    );
}

#[test]
fn a_head_of_somebody_else_or_with_a_bad_signature_changes_nothing() {
    let none = Restores::new();
    let mut pin = HeadPin::new();
    let anna = team(5, 0, 0);
    assert_eq!(
        pin.offer_team(BEN, anna.clone(), &none, documents()),
        PinVerdict::OtherList
    );
    let space = plans(5, no_files(1, 0), 1_000);
    assert_eq!(
        pin.offer_space(BEN, PLANS, space.clone(), &none, documents()),
        PinVerdict::OtherList
    );
    let mut later = *anna.told();
    later.place.seq = seq(6);
    assert_eq!(
        offer(&mut pin, forged(&anna, later)),
        PinVerdict::BadSignature
    );
    let other_files = SpaceHead {
        log: files(900, 0, 0),
        ..*space.told()
    };
    assert_eq!(
        offer_plans(&mut pin, forged(&space, other_files), &none),
        PinVerdict::BadSignature
    );
    assert!(pin.is_empty());
}

/// Two servers sign the same state one after the other, and the answers come in another order.
#[test]
fn of_two_heads_that_say_the_same_the_later_one_stays() {
    let none = Restores::new();
    let mut pin = HeadPin::new();
    let mut take = |signed| offer_plans(&mut pin, plans(3, files(9, 0, 0), signed), &none);
    assert_eq!(take(1_000), PinVerdict::Advanced);
    assert_eq!(take(1_600), PinVerdict::Unchanged);
    assert_eq!(take(1_300), PinVerdict::Unchanged);
    assert_eq!(
        pin.space_head(PLANS),
        Some(&plans(3, files(9, 0, 0), 1_600))
    );
}

/// A device that has seen entry 900 of the files, with entry 3 of the member list.
fn device_with_files() -> HeadPin {
    let mut pin = HeadPin::new();
    let head = plans(3, files(900, 0, 0), 1_000);
    assert_eq!(
        offer_plans(&mut pin, head, &Restores::new()),
        PinVerdict::Advanced
    );
    pin
}

/// The metadata group signs the member list of today together with the files of last week.
#[test]
fn the_files_of_a_space_do_not_go_back_with_a_later_signature() {
    let none = Restores::new();
    let mut pin = device_with_files();
    // "The folder is empty" is an older state too.
    for log in [files(850, 0, 0), no_files(1, 0)] {
        for list in [3, 4] {
            let verdict = offer_plans(&mut pin, plans(list, log, 1_600), &none);
            assert_eq!(verdict, PinVerdict::OlderFiles { got: log });
            // A server that is a minute behind has such a head as well.
            assert_eq!(verdict.alarm(&ChainId::space(PLANS)), None);
        }
    }
    assert_eq!(
        pin.space_head(PLANS),
        Some(&plans(3, files(900, 0, 0), 1_000))
    );

    // The files go on while the member list stands still, and the other way round.
    let later = plans(3, files(901, 0, 0), 1_700);
    assert_eq!(
        offer_plans(&mut pin, later, &none),
        PinVerdict::FilesAdvanced
    );
    let list = plans(4, files(901, 0, 0), 1_800);
    assert_eq!(offer_plans(&mut pin, list, &none), PinVerdict::Advanced);
}

#[test]
fn the_first_file_of_an_empty_space_is_a_later_state() {
    let none = Restores::new();
    let mut pin = HeadPin::new();
    let empty = plans(3, no_files(1, 0), 1_000);
    assert_eq!(offer_plans(&mut pin, empty, &none), PinVerdict::Advanced);
    let first = plans(3, files(1, 0, 0), 1_100);
    assert_eq!(
        offer_plans(&mut pin, first, &none),
        PinVerdict::FilesAdvanced
    );
}

/// Anna's laptop has a head with entry 900. Now the group signs another entry 900.
#[test]
fn two_entries_of_the_files_with_one_number_are_two_histories() {
    let none = Restores::new();
    let mut pin = device_with_files();
    let alarm = |got| Alarm::FilesFork {
        space: PLANS,
        have: files(900, 0, 0),
        got,
    };
    // The next entry would get the number 901, so entry 900 cannot be there.
    for log in [files(900, 1, 0), no_files(901, 0)] {
        // Wherever the member list is: the two heads alone prove it.
        for list in [2, 3, 4] {
            let verdict = offer_plans(&mut pin, plans(list, log, 1_600), &none);
            assert_eq!(verdict, PinVerdict::FilesFork(alarm(log)));
            assert_eq!(verdict.alarm(&ChainId::space(PLANS)), Some(alarm(log)));
        }
    }
    assert_eq!(
        pin.space_head(PLANS),
        Some(&plans(3, files(900, 0, 0), 1_000))
    );

    // An empty space has one number for its first file.
    let mut pin = HeadPin::new();
    let empty = plans(3, no_files(1, 0), 1_000);
    assert_eq!(offer_plans(&mut pin, empty, &none), PinVerdict::Advanced);
    let other = offer_plans(&mut pin, plans(3, no_files(7, 0), 1_100), &none);
    assert!(matches!(other, PinVerdict::FilesFork(_)), "{other:?}");
}

/// The owner of the space brought back the state of Monday. The member list stays where it is.
#[test]
fn one_space_that_was_set_back_alone_goes_on_after_its_record() {
    let mut pin = device_with_files();
    let after = || plans(3, files(41, 1, 100), 2_000);
    let none = Restores::new();
    assert_eq!(offer_plans(&mut pin, after(), &none), not_seen(100, 0));
    // The record is there, and it is about another space.
    let other = read(&[&files_set_back(100, SpaceId::from_bytes([4; 16]), 40)]);
    assert_eq!(offer_plans(&mut pin, after(), &other), of_another(100));

    let known = read(&[&files_set_back(100, PLANS, 40)]);
    // From now on the entries that the restore took away are no later state any more.
    let gone = files(905, 0, 0);
    assert_eq!(
        offer_plans(&mut pin, plans(3, gone, 1_900), &known),
        PinVerdict::OlderFiles { got: gone }
    );
    // The signed record says which entry 40 is.
    let forked = offer_plans(&mut pin, plans(3, files(40, 1, 100), 2_000), &known);
    assert!(matches!(forked, PinVerdict::FilesFork(_)), "{forked:?}");
    assert_eq!(
        offer_plans(&mut pin, after(), &known),
        PinVerdict::FilesAdvanced
    );

    // Set back to before the first file: the numbers go on.
    let emptied = read(&[&files_set_back(100, PLANS, 0)]);
    let mut pin = device_with_files();
    let empty = plans(3, no_files(901, 100), 2_000);
    assert_eq!(
        offer_plans(&mut pin, empty, &emptied),
        PinVerdict::FilesAdvanced
    );
}

/// The files of a customer were set back, with the number 300, and the operator has signed that. Somebody with the key of
/// the metadata group writes 300 into the heads of Anna, and shows her the true record. If her laptop took the number, it
/// would refuse every honest head after it. If it asked for the record of 300, it would get the same one for ever.
#[test]
fn a_head_with_the_restore_of_another_space_is_an_alarm_and_no_question() {
    let known = read(&[&files_set_back(300, SpaceId::from_bytes([4; 16]), 40)]);
    let log = ChainId::team_log(ANNA);
    // For a list that the laptop follows, and for one that is new there.
    for mut pin in [device_at(5), HeadPin::new()] {
        let verdict = pin.offer_team(ANNA, team(6, 0, 300), &known, documents());
        assert_eq!(verdict, of_another(300));
        let alarm = Alarm::RestoreOfAnotherList {
            chain: log,
            restore: epoch(300),
        };
        assert_eq!(verdict.alarm(&log), Some(alarm));
        let honest = pin.offer_team(ANNA, team(6, 0, 0), &known, documents());
        assert_eq!(honest, PinVerdict::Advanced);
    }
    // The same number beside the files, and in the member list of the space. Whether the member list is older than the
    // pinned one makes no difference.
    let list = ChainId::space(PLANS);
    for mut pin in [device_with_files(), HeadPin::new()] {
        let heads = [
            plans(3, files(41, 1, 300), 2_000),
            plans(2, no_files(41, 300), 2_000),
            plans_after(300, 3, files(900, 0, 0), 2_000),
        ];
        for head in heads {
            let verdict = offer_plans(&mut pin, head, &known);
            assert_eq!(verdict, of_another(300));
            assert!(verdict.alarm(&list).is_some());
        }
    }
    // The files of this space went back, and its member list did not.
    let mut pin = HeadPin::new();
    let known = read(&[&files_set_back(300, PLANS, 40)]);
    let head = plans_after(300, 3, files(41, 1, 300), 2_000);
    assert_eq!(offer_plans(&mut pin, head, &known), of_another(300));
}

/// The lists were set back, and the files were not. What the device knew of the files still holds.
#[test]
fn a_restore_of_the_lists_does_not_bring_back_older_files() {
    let mut pin = device_with_files();
    let notice = map_signed(100, vec![head_at(ChainId::space(PLANS), 2, 0)], false);
    reanchor(&mut pin, &notice, &StrictTrust::new(&FakeRestoreVerifier)).expect("a good record");
    let known = read(&[&notice]);
    let old = files(850, 0, 0);
    assert_eq!(
        offer_plans(&mut pin, plans_after(100, 3, old, 2_000), &known),
        PinVerdict::OlderFiles { got: old }
    );
    let same = plans_after(100, 3, files(900, 0, 0), 2_000);
    assert_eq!(offer_plans(&mut pin, same, &known), PinVerdict::Advanced);
}

#[test]
fn a_late_record_does_not_take_a_new_head_back() {
    let log = ChainId::team_log(ANNA);
    // The first answer to the question for the record had the row of another list only.
    let mut pin = HeadPin::new();
    let known = read(&[&somebody_elses(100)]);
    assert_eq!(
        pin.offer_team(ANNA, team(9, 1, 100), &known, documents()),
        PinVerdict::Advanced
    );
    restored(&mut pin, 100, 6, 0);
    assert_eq!(pin.head(&log), Some(head_at(log, 9, 1)));
    // A later restore does.
    restored(&mut pin, 200, 7, 1);
    assert_eq!(pin.head(&log), Some(head_at(log, 7, 1)));
}

#[test]
fn two_devices_of_one_account_compare_what_they_were_shown() {
    let log = ChainId::team_log(ANNA);
    let ours = device_at(5);
    let meets = |peer: &Signed<TeamHead>| compare_peer_team(&ours, ANNA, peer, documents());
    assert_eq!(meets(&team(5, 0, 0)), PeerVerdict::Same);
    assert_eq!(meets(&team(4, 0, 0)), PeerVerdict::PeerBehind);
    assert_eq!(
        meets(&team(6, 0, 0)),
        PeerVerdict::PeerAhead(Alarm::Withheld {
            chain: log,
            ours: seq(5),
            peer: seq(6),
        })
    );
    assert!(matches!(meets(&team(5, 1, 0)), PeerVerdict::Fork(_)));
    let junk = forged(&team(5, 0, 0), *team(9, 0, 0).told());
    assert_eq!(meets(&junk), PeerVerdict::BadSignature);
    assert_eq!(
        compare_peer_team(&ours, BEN, &team(5, 0, 0), documents()),
        PeerVerdict::OtherList
    );
    let space = plans(1, no_files(1, 0), 1_000);
    assert_eq!(
        compare_peer_space(&ours, ANNA, &space, documents()),
        PeerVerdict::Unpinned
    );
}

/// Anna's telephone and her laptop ask two servers, and one of the two shows another entry 900 than the other.
#[test]
fn two_devices_see_that_the_files_have_two_histories() {
    let laptop = device_with_files();
    let meets = |list, log| {
        let telephone = plans(list, log, 1_600);
        compare_peer_space(&laptop, ANNA, &telephone, documents())
    };
    let ours = files(900, 0, 0);
    let other = files(900, 1, 0);
    for list in [2, 3, 4] {
        let verdict = meets(list, other);
        let alarm = Alarm::FilesFork {
            space: PLANS,
            have: ours,
            got: other,
        };
        assert_eq!(verdict, PeerVerdict::FilesFork(alarm));
        assert_eq!(verdict.alarm(), Some(&alarm));
    }
    assert_eq!(meets(3, ours), PeerVerdict::Same);
    assert_eq!(meets(3, files(899, 0, 0)), PeerVerdict::PeerBehind);
    // The telephone has heard of a file that came a minute ago.
    let peer = files(901, 0, 0);
    let ahead = meets(3, peer);
    assert_eq!(ahead, PeerVerdict::FilesAhead { ours, peer });
    assert_eq!(ahead.alarm(), None);
    let restored = meets(3, files(41, 0, 100));
    let (peer, known) = (epoch(100), epoch(0));
    assert_eq!(restored, PeerVerdict::RestoreNotSeen { peer, known });
}

/// In the night the storage was set back. In the morning the laptop meets the telephone, which has the record.
#[test]
fn a_peer_that_knows_a_later_restore_raises_no_alarm() {
    let laptop = device_at(10);
    let verdict = compare_peer_team(&laptop, ANNA, &team(10, 1, 100), documents());
    assert_eq!(
        verdict,
        PeerVerdict::RestoreNotSeen {
            peer: epoch(100),
            known: epoch(0),
        }
    );
    assert_eq!(verdict.alarm(), None);

    let mut telephone = device_at(10);
    restored(&mut telephone, 100, 6, 0);
    assert_eq!(
        compare_peer_team(&telephone, ANNA, &team(10, 0, 0), documents()),
        PeerVerdict::PeerBehind
    );
}

#[test]
fn a_new_device_reads_on_from_a_signed_head() {
    let log = ChainId::team_log(ANNA);
    let entries = plain_chain(log, 12);
    let start = &entries[4];
    let head = group_signs(TeamHead {
        account: ANNA,
        place: Place {
            seq: start.seq,
            hash: start.hash,
            restores: epoch(0),
        },
        state: hash_of_fill(7),
        signed: at(5_000),
    });
    let read = |of, head: &Signed<TeamHead>, rest: &[TestEntry]| {
        verify_after_team_head(head, of, start.at, documents(), rest)
    };
    assert_eq!(read(ANNA, &head, &entries[5..]), Ok(entries[11].head()));
    assert_eq!(read(ANNA, &head, &[]), Ok(start.head()));
    assert_eq!(read(BEN, &head, &[]), Err(ChainRefusal::WrongChain));
    assert!(matches!(
        read(ANNA, &head, &entries[6..]),
        Err(ChainRefusal::Gap { .. })
    ));
    let other_state = TeamHead {
        state: hash_of_fill(8),
        ..*head.told()
    };
    let changed = forged(&head, other_state);
    assert_eq!(read(ANNA, &changed, &[]), Err(ChainRefusal::Corrupt));

    // The entries of the time before a restore do not follow a head from after it.
    let after = group_signs(TeamHead {
        place: Place {
            restores: epoch(100),
            ..head.told().place
        },
        ..*head.told()
    });
    assert!(matches!(
        read(ANNA, &after, &entries[5..]),
        Err(ChainRefusal::BelowRestoreEpoch { .. })
    ));

    let members = plain_chain(ChainId::space(PLANS), 3);
    let mut space = *plans(0, no_files(1, 0), 1_000).told();
    space.place.hash = members[0].hash;
    let space = group_signs(space);
    let rest = &members[1..];
    let by = documents();
    assert_eq!(
        verify_after_space_head(&space, ANNA, PLANS, members[0].at, by, rest),
        Ok(members[2].head())
    );
    assert_eq!(
        verify_after_space_head(&space, BEN, PLANS, members[0].at, by, rest),
        Err(ChainRefusal::WrongChain)
    );
}
