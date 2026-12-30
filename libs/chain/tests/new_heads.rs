//! What a device does with the signed head of a team log or of a space: the restore first, then the position, then the
//! hash.

mod common;

use std::num::NonZeroU64;

use azlin_chain::{
    compare_peer_space, compare_peer_team, reanchor, verify_after_space_head,
    verify_after_team_head, Alarm, ChainId, ChainRefusal, HeadPin, HeadRefusal, PeerVerdict,
    PinVerdict, RefusalClass, Signed, SpaceHead, SpaceLog, StrictTrust, TeamHead,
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

/// The head of the space PLANS, signed at `signed`, whose files have never had an entry.
fn plans(n: u64, restores: u64, signed: u64, next: u64) -> Signed<SpaceHead> {
    let head = head_at(ChainId::space(PLANS), n, 0);
    group_signs(SpaceHead {
        account: ANNA,
        space: PLANS,
        place: Place {
            seq: head.seq,
            hash: head.hash,
            restores: epoch(restores),
        },
        log: SpaceLog::Never {
            next: NonZeroU64::new(next).expect("not 0"),
            restores: epoch(restores),
        },
        signed: at(signed),
    })
}

fn offer(pin: &mut HeadPin, head: Signed<TeamHead>) -> PinVerdict {
    pin.offer_team(ANNA, head, &FakeDocuments)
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
    assert_eq!(pin.place(&log), Some(team(7, 0, 0).says.place));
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
        let refusal = HeadRefusal::RestoreNotSeen {
            head: epoch(100),
            known: epoch(0),
        };
        assert_eq!(verdict, PinVerdict::Refused(refusal));
        assert_eq!(verdict.alarm(&log), None);
        assert_eq!(refusal.class(), RefusalClass::Refuse);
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
    let first = pin.offer_space(ANNA, PLANS, plans(3, 0, 1_000, 1), &FakeDocuments);
    assert_eq!(first, below);
    assert_eq!(pin.head(&ChainId::space(PLANS)), None);
}

/// A new device hears of the list for the first time after a restore, and is then shown a head from before it.
#[test]
fn a_head_from_an_earlier_restore_than_the_remembered_one_is_refused() {
    let mut pin = HeadPin::new();
    assert_eq!(offer(&mut pin, team(4, 0, 100)), PinVerdict::Advanced);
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
    let mut pin = HeadPin::new();
    let anna = team(5, 0, 0);
    assert_eq!(
        pin.offer_team(BEN, anna.clone(), &FakeDocuments),
        PinVerdict::OtherList
    );
    let space = plans(5, 0, 1_000, 1);
    assert_eq!(
        pin.offer_space(BEN, PLANS, space.clone(), &FakeDocuments),
        PinVerdict::OtherList
    );
    let mut later = anna;
    later.says.place.seq = seq(6);
    assert_eq!(offer(&mut pin, later), PinVerdict::BadSignature);
    let mut other_files = space;
    other_files.says.log = SpaceLog::Never {
        next: NonZeroU64::MIN,
        restores: epoch(9),
    };
    assert_eq!(
        pin.offer_space(ANNA, PLANS, other_files, &FakeDocuments),
        PinVerdict::BadSignature
    );
    assert!(pin.is_empty());
}

/// The head of a space also says how far the files are, and they go on while the member list stands still.
#[test]
fn of_two_heads_at_one_entry_the_later_one_stays() {
    let mut pin = HeadPin::new();
    let mut take = |head: Signed<SpaceHead>| pin.offer_space(ANNA, PLANS, head, &FakeDocuments);
    assert_eq!(take(plans(3, 0, 1_000, 4)), PinVerdict::Advanced);
    assert_eq!(take(plans(3, 0, 1_600, 9)), PinVerdict::Unchanged);
    assert_eq!(take(plans(3, 0, 1_300, 6)), PinVerdict::Unchanged);
    assert_eq!(pin.space_head(PLANS), Some(&plans(3, 0, 1_600, 9)));
}

#[test]
fn a_late_record_does_not_take_a_new_head_back() {
    let log = ChainId::team_log(ANNA);
    let mut pin = HeadPin::new();
    assert_eq!(offer(&mut pin, team(9, 1, 100)), PinVerdict::Advanced);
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
    let meets = |peer: &Signed<TeamHead>| compare_peer_team(&ours, peer, &FakeDocuments);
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
    let mut junk = team(9, 0, 0);
    junk.signatures.clear();
    assert_eq!(meets(&junk), PeerVerdict::BadSignature);
    let space = plans(1, 0, 1_000, 1);
    assert_eq!(
        compare_peer_space(&ours, &space, &FakeDocuments),
        PeerVerdict::Unpinned
    );
}

/// In the night the storage was set back. In the morning the laptop meets the telephone, which has the record.
#[test]
fn a_peer_that_knows_a_later_restore_raises_no_alarm() {
    let laptop = device_at(10);
    let verdict = compare_peer_team(&laptop, &team(10, 1, 100), &FakeDocuments);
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
        compare_peer_team(&telephone, &team(10, 0, 0), &FakeDocuments),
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
        verify_after_team_head(head, of, start.at, &FakeDocuments, rest)
    };
    assert_eq!(read(ANNA, &head, &entries[5..]), Ok(entries[11].head()));
    assert_eq!(read(ANNA, &head, &[]), Ok(start.head()));
    assert_eq!(read(BEN, &head, &[]), Err(ChainRefusal::WrongChain));
    assert!(matches!(
        read(ANNA, &head, &entries[6..]),
        Err(ChainRefusal::Gap { .. })
    ));
    let mut forged = head.clone();
    forged.says.state = hash_of_fill(8);
    assert_eq!(read(ANNA, &forged, &[]), Err(ChainRefusal::Corrupt));

    // The entries of the time before a restore do not follow a head from after it.
    let after = group_signs(TeamHead {
        place: Place {
            restores: epoch(100),
            ..head.says.place
        },
        ..head.says
    });
    assert!(matches!(
        read(ANNA, &after, &entries[5..]),
        Err(ChainRefusal::BelowRestoreEpoch { .. })
    ));

    let members = plain_chain(ChainId::space(PLANS), 3);
    let mut space = plans(0, 0, 1_000, 1);
    space.says.place.hash = members[0].hash;
    let space = group_signs(space.says);
    let rest = &members[1..];
    let by = &FakeDocuments;
    assert_eq!(
        verify_after_space_head(&space, ANNA, PLANS, members[0].at, by, rest),
        Ok(members[2].head())
    );
    assert_eq!(
        verify_after_space_head(&space, BEN, PLANS, members[0].at, by, rest),
        Err(ChainRefusal::WrongChain)
    );
}
