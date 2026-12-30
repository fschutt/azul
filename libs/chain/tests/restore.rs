//! What a device does after an announced restore: a record that the group alone signed is refused, one
//! that the map key signed re-anchors every chain that has a row in it and no other, a row that the
//! signed tree does not hold counts for nothing, a replayed record is refused, an older head without a
//! record stays refused, the device learns what it must send again, and the verified record is a
//! witness.
//!
//! Implements planning/architecture.md section 2.17 ("What a restore re-anchors"), section 5.13
//! ("A head never goes backwards ... The only way back is a restore"), section 6.10 S15 and V3 and
//! section 12 E4 ("devices accept going back only through a restore signed by the map key").

use std::num::NonZeroU64;

use azlin_chain::{
    reanchor, rollback_alarm, verify_record, Alarm, ChainId, ChainKind, Head, HeadPin, HeadRefusal,
    Kept, LogEnd, Moved, PinVerdict, RefusalClass, Resend, ResendRange, RestoreNotice, RestoreOf,
    RestoreRefusal, RestoreRow, RestoreRows, RestoreSigner, RowName, RowsError, StrictTrust,
    VerifiedRestore, MAX_SHOWN_ROWS, RESTORE_RECORD_V2,
};
use azlin_merkle::{LeafIndex, MemStore, Tree, TreeAlg, TreeSize};
use azlin_regbase::Place;
use azlin_seams::{Hash48, SpaceId, VerifyError};

mod common;
use common::{
    at, chain_rows, epoch, group_head, group_head_in, group_key, group_signed, head_at, map_key,
    map_signed, map_signed_at, read, restore_notice, restore_sig, seq, sign_record, space,
    team_log, AmbiguousIfClone, AmbiguousIfDefault, FakeHeadVerifier, FakeRestoreVerifier,
};

/// A device that pinned the team log at 10, the space 1 at 4 and the space 2 at 20.
fn device() -> HeadPin {
    let verifier = FakeHeadVerifier::group();
    let mut pin = HeadPin::new();
    for (chain, position) in [(team_log(1), 10u64), (space(1), 4), (space(2), 20)] {
        assert_eq!(
            pin.offer(group_head(chain, position, 0), &verifier),
            PinVerdict::Advanced
        );
    }
    pin
}

/// The surviving positions of a restore: the team log back to 6, the space 1 where it was, the
/// space 2 ahead of the device.
fn survivors() -> Vec<Head> {
    vec![
        head_at(team_log(1), 6, 0),
        head_at(space(1), 4, 0),
        head_at(space(2), 25, 0),
    ]
}

/// The state of a pin that a refusal must leave alone.
fn snapshot(pin: &HeadPin) -> (Vec<(ChainId, Option<Head>)>, azlin_seams::RestoreEpoch) {
    let chains = [team_log(1), space(1), space(2), team_log(2), space(3)];
    (
        chains.iter().map(|c| (*c, pin.head(c))).collect(),
        pin.restore_epoch(),
    )
}

#[test]
fn restore_record_signed_by_group_alone_is_refused_under_strict_trust() {
    let verifier = FakeRestoreVerifier;
    let strict = StrictTrust::new(&verifier);
    let mut pin = device();
    let before = snapshot(&pin);

    // E4: an announcement signed by the group alone is refused, and the pin is as it was.
    let rec = group_signed(1, survivors());
    let refusal = reanchor(&mut pin, &rec, &strict).expect_err("the group alone");
    assert_eq!(refusal, RestoreRefusal::MapKeySignatureMissing);
    assert_eq!(refusal.class(), RefusalClass::Alarm);
    assert_eq!(snapshot(&pin), before);
    assert!(verify_record(&rec, &strict).is_err());
    // The refusal would have moved the team log back from 10 to 6: that is the alarm to raise.
    assert_eq!(
        rollback_alarm(&pin, &rec),
        Some(Alarm::Rollback {
            chain: team_log(1),
            pinned: seq(10),
            offered: seq(6)
        })
    );

    // The map key's signature, with or without the group's, is followed.
    for also_group in [false, true] {
        let mut fresh = device();
        let rec = map_signed(1, survivors(), also_group);
        let (_, done) = reanchor(&mut fresh, &rec, &strict).expect("the map key");
        assert_eq!(done.moved.len(), 3);
        assert_eq!(fresh.seq(&team_log(1)), Some(seq(6)));
    }
}

#[test]
fn the_trust_by_every_signature_set() {
    let verifier = FakeRestoreVerifier;
    let strict = StrictTrust::new(&verifier);
    let base = restore_notice(1, survivors());
    let sig = |by, k| restore_sig(&base.record, by, k);
    let bad = |by, k| {
        let mut s = restore_sig(&base.record, by, k);
        s.sig[0] ^= 1;
        s
    };
    use RestoreSigner::{Group, MapKey};
    type Case = (
        &'static str,
        Vec<azlin_chain::RestoreSig>,
        Result<(), RestoreRefusal>,
    );
    let bad_sig = RestoreRefusal::BadSignature(VerifyError::BadSignature);
    let bad_key = RestoreRefusal::BadSignature(VerifyError::BadKey);
    let cases: Vec<Case> = vec![
        ("none", vec![], Err(RestoreRefusal::Unsigned)),
        (
            "group",
            vec![sig(Group, group_key())],
            Err(RestoreRefusal::MapKeySignatureMissing),
        ),
        ("map key", vec![sig(MapKey, map_key())], Ok(())),
        (
            "both",
            vec![sig(Group, group_key()), sig(MapKey, map_key())],
            Ok(()),
        ),
        (
            "group bad, map ok",
            vec![bad(Group, group_key()), sig(MapKey, map_key())],
            Ok(()),
        ),
        (
            "group ok, map bad",
            vec![sig(Group, group_key()), bad(MapKey, map_key())],
            Err(bad_sig),
        ),
        ("map bad", vec![bad(MapKey, map_key())], Err(bad_sig)),
        (
            "group bad",
            vec![bad(Group, group_key())],
            Err(RestoreRefusal::MapKeySignatureMissing),
        ),
        // A key claimed for the wrong role is a bad key.
        (
            "map role, group key",
            vec![sig(MapKey, group_key())],
            Err(bad_key),
        ),
        (
            "group role, map key",
            vec![sig(Group, map_key())],
            Err(RestoreRefusal::MapKeySignatureMissing),
        ),
        // A signature of another record does not carry over.
        (
            "map key over another record",
            vec![restore_sig(
                &restore_notice(2, survivors()).record,
                MapKey,
                map_key(),
            )],
            Err(bad_sig),
        ),
    ];
    for (name, signatures, want) in cases {
        let mut rec = base.clone();
        rec.record.signatures = signatures;
        assert_eq!(verify_record(&rec, &strict).map(|_| ()), want, "{name}");
    }
    // The classes: refused for want of authority is an alarm.
    assert_eq!(RestoreRefusal::Unsigned.class(), RefusalClass::Alarm);
    assert_eq!(
        RestoreRefusal::MapKeySignatureMissing.class(),
        RefusalClass::Alarm
    );
    assert_eq!(bad_sig.class(), RefusalClass::Alarm);
    assert_eq!(RestoreRefusal::TooManyRows.class(), RefusalClass::Refuse);
    assert_eq!(
        RestoreRefusal::NotInOrder(RowName::Chain(team_log(1))).class(),
        RefusalClass::Refuse
    );
}

#[test]
fn restore_record_signed_by_map_key_reanchors_every_listed_chain() {
    let verifier = FakeRestoreVerifier;
    let strict = StrictTrust::new(&verifier);
    let mut pin = device();
    let before_team_log = pin.place(&team_log(1));
    let known = |head: Head| Place {
        seq: head.seq,
        hash: head.hash,
        restores: epoch(0),
    };
    let rec = map_signed(1, survivors(), true);

    let (verified, done) = reanchor(&mut pin, &rec, &strict).expect("the map key signed it");
    // Every listed chain is SET to the record's position: back (10 to 6), where it was (4), and
    // forward (20 to 25): a restore says where the history stands.
    for head in survivors() {
        assert_eq!(pin.head(&head.chain), Some(head), "{}", head.chain);
    }
    assert_eq!(pin.restore_epoch(), epoch(1));
    assert_eq!(pin.len(), 3);
    // What moved, in the order of the record, with where each came from.
    assert_eq!(done.epoch, epoch(1));
    assert_eq!(
        done.moved,
        vec![
            Moved {
                chain: team_log(1),
                before: before_team_log,
                after: head_at(team_log(1), 6, 0),
                restore: epoch(1),
            },
            Moved {
                chain: space(1),
                before: Some(known(head_at(space(1), 4, 0))),
                after: head_at(space(1), 4, 0),
                restore: epoch(1),
            },
            Moved {
                chain: space(2),
                before: Some(known(head_at(space(2), 20, 0))),
                after: head_at(space(2), 25, 0),
                restore: epoch(1),
            },
        ]
    );
    // The witness reads like the record.
    assert_eq!(verified.epoch(), epoch(1));
    assert_eq!(verified.at(), rec.record.at);
    assert!(verified.positions().eq(survivors().iter()));
    assert_eq!(
        verified.position(&space(2)),
        Some(&head_at(space(2), 25, 0))
    );
    assert!(
        verified.covers(&team_log(1)) && verified.covers(&space(1)) && verified.covers(&space(2))
    );
    assert!(!verified.covers(&space(3)));
    assert_eq!(verified.position(&space(3)), None);
    // A position set by a record has no signed head to hand to a peer, until a signed head of it
    // arrives (the same head: unchanged, but it now carries its signature).
    assert_eq!(pin.signed_head(&team_log(1)), None);
    let verifier = FakeHeadVerifier::group();
    assert_eq!(
        pin.offer(group_head_in(team_log(1), 6, 0, 1, 60), &verifier),
        PinVerdict::Unchanged
    );
    assert!(pin.signed_head(&team_log(1)).is_some());
    // Going on from the anchor: newer heads advance, older ones are refused again.
    assert_eq!(
        pin.offer(group_head_in(team_log(1), 7, 0, 1, 70), &verifier),
        PinVerdict::Advanced
    );
    assert_eq!(
        pin.offer(group_head_in(team_log(1), 5, 0, 1, 50), &verifier),
        PinVerdict::RefusedOlder { newest: seq(7) }
    );
    // Another hash at the anchored position of another chain is a fork.
    assert!(matches!(
        pin.offer(group_head_in(space(1), 4, 1, 1, 40), &verifier),
        PinVerdict::Fork(_)
    ));
}

#[test]
fn replayed_restore_record_refused() {
    let verifier = FakeRestoreVerifier;
    let strict = StrictTrust::new(&verifier);
    let mut pin = device();
    let rec = map_signed(3, survivors(), false);
    reanchor(&mut pin, &rec, &strict).expect("the first time");
    assert_eq!(pin.restore_epoch(), epoch(3));
    let after = snapshot(&pin);

    // The same record again: its epoch is not above the accepted one.
    let again = reanchor(&mut pin, &rec, &strict).expect_err("a replay");
    assert_eq!(
        again,
        RestoreRefusal::Replayed {
            record: epoch(3),
            pinned: epoch(3)
        }
    );
    assert_eq!(
        again.class(),
        RefusalClass::Refuse,
        "the same epoch again is no attack"
    );
    assert_eq!(snapshot(&pin), after);
    // An older record, validly signed by the map key: a replay of an old announcement. Alarmed.
    for old in [2u64, 1, 0] {
        let old_rec = map_signed(old, vec![head_at(team_log(1), 2, 0)], false);
        let refusal = reanchor(&mut pin, &old_rec, &strict).expect_err("older");
        assert_eq!(
            refusal,
            RestoreRefusal::Replayed {
                record: epoch(old),
                pinned: epoch(3)
            }
        );
        assert_eq!(refusal.class(), RefusalClass::Alarm, "epoch {old}");
        assert_eq!(snapshot(&pin), after, "an old record moved the pin");
        assert!(
            rollback_alarm(&pin, &old_rec).is_some(),
            "it would have moved the team log back"
        );
    }
    // A later epoch is followed.
    let later = map_signed(4, vec![head_at(team_log(1), 5, 0)], false);
    reanchor(&mut pin, &later, &strict).expect("a newer epoch");
    assert_eq!(pin.restore_epoch(), epoch(4));
    assert_eq!(pin.seq(&team_log(1)), Some(seq(5)));

    // A device born after a restore starts at its epoch: that restore's record is a replay for it.
    let mut born = HeadPin::starting_at(epoch(3));
    assert_eq!(
        reanchor(&mut born, &rec, &strict).expect_err("born after it"),
        RestoreRefusal::Replayed {
            record: epoch(3),
            pinned: epoch(3)
        }
    );
    assert!(born.is_empty());
    // One epoch above is followed, even by a device with no pins at all.
    let next = map_signed(4, vec![head_at(team_log(1), 5, 0)], false);
    let (_, done) = reanchor(&mut born, &next, &strict).expect("one above");
    assert_eq!(done.moved.len(), 1);
    assert_eq!(done.moved[0].before, None);
    assert_eq!(born.restore_epoch(), epoch(4));
}

#[test]
fn restore_older_than_newest_head_without_record_stays_refused_as_rollback() {
    // S15: a head older than the newest this device has seen is refused unless a signed restore
    // announcement raised the restore epoch (V3).
    let verifier = FakeHeadVerifier::group();
    let restore_verifier = FakeRestoreVerifier;
    let strict = StrictTrust::new(&restore_verifier);
    let mut pin = device();
    let chain = team_log(1);
    // Without any record: refused, whatever is offered, however often.
    for older in [9u64, 8, 7, 6, 0] {
        assert_eq!(
            pin.offer(group_head(chain, older, 0), &verifier),
            PinVerdict::RefusedOlder { newest: seq(10) }
        );
    }
    assert_eq!(pin.seq(&chain), Some(seq(10)));
    // With a record that is not the authority's (the group alone): refused,
    // and still a rollback: the pin stays and the alarm names the positions.
    let unauthorised = group_signed(1, vec![head_at(chain, 7, 0)]);
    assert_eq!(
        reanchor(&mut pin, &unauthorised, &strict).expect_err("not the map key"),
        RestoreRefusal::MapKeySignatureMissing
    );
    assert_eq!(pin.seq(&chain), Some(seq(10)));
    assert_eq!(pin.restore_epoch(), epoch(0));
    assert_eq!(
        rollback_alarm(&pin, &unauthorised),
        Some(Alarm::Rollback {
            chain,
            pinned: seq(10),
            offered: seq(7)
        })
    );
    assert_eq!(
        pin.offer(group_head(chain, 7, 0), &verifier),
        PinVerdict::RefusedOlder { newest: seq(10) },
        "the head is still refused after a refused record"
    );
    // With the map key's record the way back is open: exactly to the survivors, and no further.
    let record = map_signed(1, vec![head_at(chain, 7, 0)], false);
    reanchor(&mut pin, &record, &strict).expect("the map key");
    assert_eq!(pin.seq(&chain), Some(seq(7)));
    assert_eq!(
        pin.offer(group_head_in(chain, 6, 0, 1, 60), &verifier),
        PinVerdict::RefusedOlder { newest: seq(7) },
        "below the survivor is still refused"
    );
    assert_eq!(
        pin.offer(group_head_in(chain, 7, 0, 1, 70), &verifier),
        PinVerdict::Unchanged
    );
    assert_eq!(
        pin.offer(group_head_in(chain, 8, 0, 1, 80), &verifier),
        PinVerdict::Advanced
    );
    // No alarm for a record that moves nothing back.
    assert_eq!(
        rollback_alarm(&pin, &restore_notice(9, vec![head_at(chain, 20, 0)])),
        None
    );
    assert_eq!(
        rollback_alarm(&pin, &restore_notice(9, vec![head_at(team_log(9), 1, 0)])),
        None
    );
    assert_eq!(rollback_alarm(&pin, &restore_notice(9, Vec::new())), None);
}

/// The entries `from` to `through` of a chain are to be sent again.
fn again(chain: ChainId, from: u64, through: u64) -> Resend {
    Resend::Range(ResendRange {
        chain,
        from: seq(from),
        through: seq(through),
    })
}

#[test]
fn reanchor_returns_the_positions_the_device_must_send_again() {
    let verifier = FakeRestoreVerifier;
    let strict = StrictTrust::new(&verifier);
    let mut pin = device();
    // Back from 10 to 6 on the team log (positions 7 to 10 are beyond the survivors); where it was
    // on the space 1; the space 2 ahead; the space 4 never pinned; the space 3 back to 1 from a
    // pin that the record lists.
    let extra = {
        let verifier = FakeHeadVerifier::group();
        assert_eq!(
            pin.offer(group_head(space(3), 9, 0), &verifier),
            PinVerdict::Advanced
        );
        space(3)
    };
    let mut positions = survivors();
    positions.push(head_at(space(4), 2, 0));
    positions.push(head_at(extra, 1, 0));
    let rec = map_signed(1, positions, false);
    let (_, done) = reanchor(&mut pin, &rec, &strict).expect("the map key");

    let known = read(&[&rec]);
    let of_the_team = again(team_log(1), 7, 10);
    let of_the_space = again(space(3), 2, 9);
    assert_eq!(done.resend(&known), vec![of_the_team, of_the_space]);
    // Per chain: ahead of the survivor, level with it, behind it, not pinned before.
    let each: Vec<Resend> = done.moved.iter().map(|m| m.resend(&known)).collect();
    assert_eq!(
        each,
        [
            of_the_team,
            Resend::Nothing,
            Resend::Nothing,
            of_the_space,
            Resend::Nothing,
        ]
    );
    // Nothing to send again for a record that moves no pin back.
    let mut quiet = device();
    let rec = map_signed(
        1,
        vec![head_at(team_log(1), 10, 0), head_at(space(1), 5, 0)],
        false,
    );
    let (_, done) = reanchor(&mut quiet, &rec, &strict).expect("level or ahead");
    assert!(done.resend(&read(&[&rec])).is_empty());
    // The largest position has no position after it to send again.
    let mut top = HeadPin::new();
    let verifier_h = FakeHeadVerifier::group();
    assert_eq!(
        top.offer(group_head_in(space(5), u64::MAX, 0, 0, 10), &verifier_h),
        PinVerdict::Advanced
    );
    let rec = map_signed(1, vec![head_at(space(5), 7, 0)], false);
    let (_, done) = reanchor(&mut top, &rec, &strict).expect("back");
    assert_eq!(
        done.resend(&read(&[&rec])),
        vec![again(space(5), 8, u64::MAX)]
    );
}

#[test]
fn reanchor_never_moves_a_chain_the_record_does_not_list() {
    let verifier = FakeRestoreVerifier;
    let strict = StrictTrust::new(&verifier);
    let mut pin = device();
    let unlisted = [space(1), space(2)];
    let before: Vec<_> = unlisted
        .iter()
        .map(|c| (pin.head(c), pin.signed_head(c).cloned()))
        .collect();
    // The record lists the team log only (and a chain the device never pinned).
    let rec = map_signed(
        1,
        vec![head_at(team_log(1), 6, 0), head_at(space(9), 3, 0)],
        false,
    );
    let (verified, done) = reanchor(&mut pin, &rec, &strict).expect("the map key");
    assert_eq!(done.moved.len(), 2);
    assert_eq!(pin.seq(&team_log(1)), Some(seq(6)));
    assert_eq!(pin.seq(&space(9)), Some(seq(3)));
    // The unlisted chains: same head, same signed copy, untouched.
    let after: Vec<_> = unlisted
        .iter()
        .map(|c| (pin.head(c), pin.signed_head(c).cloned()))
        .collect();
    assert_eq!(after, before);
    assert!(after.iter().all(|(_, signed)| signed.is_some()));
    assert!(!verified.covers(&space(1)) && !verified.covers(&space(2)));
    assert_eq!(pin.len(), 4);
    // The epoch is the device's, not a chain's: it moved once.
    assert_eq!(pin.restore_epoch(), epoch(1));
}

#[test]
fn a_verified_restore_is_a_witness_and_apply_checks_the_epoch_of_each_pin() {
    // No Clone, no Default: the only way to hold one is `verify_record`.
    <VerifiedRestore as AmbiguousIfClone<_>>::check();
    <VerifiedRestore as AmbiguousIfDefault<_>>::check();

    let verifier = FakeRestoreVerifier;
    let strict = StrictTrust::new(&verifier);
    let rec = map_signed(2, survivors(), false);
    let verified = verify_record(&rec, &strict).expect("sound and signed by the map key");
    assert_eq!(verified.epoch(), epoch(2));
    assert!(format!("{verified:?}").contains("epoch: RestoreEpoch(2)"));
    // Verifying changes no pin. Applying to two devices works for each; to the same one twice does
    // not.
    let mut one = device();
    let mut two = device();
    assert_eq!(one.restore_epoch(), epoch(0));
    assert!(verified.apply(&mut one).is_ok());
    assert!(verified.apply(&mut two).is_ok());
    assert_eq!(
        verified.apply(&mut one).expect_err("twice"),
        RestoreRefusal::Replayed {
            record: epoch(2),
            pinned: epoch(2)
        }
    );
    // A device that already accepted a later epoch refuses it.
    let mut ahead = HeadPin::starting_at(epoch(5));
    assert_eq!(
        verified.apply(&mut ahead).expect_err("older"),
        RestoreRefusal::Replayed {
            record: epoch(2),
            pinned: epoch(5)
        }
    );
}

#[test]
fn a_malformed_record_is_refused_before_its_signatures_are_looked_at() {
    let verifier = FakeRestoreVerifier;
    let strict = StrictTrust::new(&verifier);
    let team = RowName::Chain(team_log(1));
    // A tree with the same chain twice, even with the same head, cannot be made.
    let twice = [head_at(team_log(1), 6, 0), head_at(team_log(1), 6, 0)];
    assert_eq!(
        RestoreRows::new(twice.map(chain_row)).err(),
        Some(RowsError::Twice(team))
    );
    // A server that shows a row twice, or two rows in the wrong order, is refused.
    let good = map_signed(1, survivors(), false);
    let mut again = good.clone();
    again.rows.insert(1, again.rows[0].clone());
    assert_eq!(
        verify_record(&again, &strict).expect_err("twice"),
        RestoreRefusal::NotInOrder(team)
    );
    let mut turned = good.clone();
    turned.rows.swap(0, 1);
    assert_eq!(
        verify_record(&turned, &strict).expect_err("the wrong order"),
        RestoreRefusal::NotInOrder(team)
    );
    // It is told even when the record is unsigned: the order comes first.
    again.record.signatures.clear();
    assert_eq!(
        verify_record(&again, &strict).expect_err("twice"),
        RestoreRefusal::NotInOrder(team)
    );
    // Two chains of different kinds with the same id bytes are two chains.
    let of = |kind| head_at(ChainId { kind, id: [4; 16] }, 1, 0);
    let both = map_signed(1, vec![of(ChainKind::TeamLog), of(ChainKind::Space)], false);
    assert!(verify_record(&both, &strict).is_ok());

    // More rows than a device is shown.
    let mut huge = good;
    huge.rows = vec![huge.rows[0].clone(); MAX_SHOWN_ROWS + 1];
    assert_eq!(
        verify_record(&huge, &strict).expect_err("too many"),
        RestoreRefusal::TooManyRows
    );

    // A pin with a smaller bound than the record needs: the whole record is refused, nothing moves.
    let mut small = HeadPin::with_limit(2);
    let hv = FakeHeadVerifier::group();
    assert_eq!(
        small.offer(group_head(team_log(1), 5, 0), &hv),
        PinVerdict::Advanced
    );
    let before = snapshot(&small);
    let rec = map_signed(
        1,
        vec![
            head_at(team_log(1), 3, 0),
            head_at(space(1), 1, 0),
            head_at(space(2), 1, 0),
        ],
        false,
    );
    assert_eq!(
        reanchor(&mut small, &rec, &strict).expect_err("does not fit"),
        RestoreRefusal::TooManyRows
    );
    assert_eq!(snapshot(&small), before, "an atomic refusal");
    // The record's epoch is not consumed by a refusal: the same record fits a larger pin.
    let mut roomy = HeadPin::with_limit(3);
    assert!(reanchor(&mut roomy, &rec, &strict).is_ok());
    // Messages.
    assert!(RestoreRefusal::Replayed {
        record: epoch(1),
        pinned: epoch(2)
    }
    .to_string()
    .contains("not above"));
    assert!(RestoreRefusal::NotInOrder(team)
        .to_string()
        .contains("team_log:"));
}

/// X-DELTA-W1S17A-3, the attack on the way forward: the restore moved the team log back from 10 to 6
/// and raised the floor to the epoch 1. The server replays the head of the lost timeline: validly
/// signed by the group BEFORE the restore (epoch 0), at position 10, above the survivor. Without the
/// floor it would advance the pin again (the old timeline's entries 7 to 10 chain correctly from the
/// survivor); with it, it is refused as an alarm, whatever its position.
#[test]
fn a_head_signed_before_the_restore_cannot_advance_the_pin() {
    let verifier = FakeHeadVerifier::group();
    let restore_verifier = FakeRestoreVerifier;
    let strict = StrictTrust::new(&restore_verifier);
    let chain = team_log(1);
    let mut pin = device();
    // The head of the lost timeline, signed before the restore: the one the server kept.
    let lost = group_head(chain, 10, 0);
    assert_eq!(lost.epoch, epoch(0));

    let rec = map_signed(1, vec![head_at(chain, 6, 0)], false);
    reanchor(&mut pin, &rec, &strict).expect("the map key signed it");
    assert_eq!(pin.seq(&chain), Some(seq(6)));
    assert_eq!(pin.restore_epoch(), epoch(1));

    // The replay: position 10 is above the survivor 6, the signature is the group's and good.
    let refusal = HeadRefusal::BelowRestoreEpoch {
        head: epoch(0),
        floor: epoch(1),
    };
    let verdict = pin.offer(lost.clone(), &verifier);
    assert_eq!(verdict, PinVerdict::Refused(refusal));
    assert_eq!(refusal.class(), RefusalClass::Alarm);
    assert_eq!(
        verdict.alarm(&chain),
        Some(Alarm::BelowRestoreEpoch {
            chain,
            got: epoch(0),
            floor: epoch(1)
        })
    );
    assert_eq!(pin.seq(&chain), Some(seq(6)), "the pin did not move");
    assert_eq!(pin.head(&chain), Some(head_at(chain, 6, 0)));
    // Not a head of the lost timeline at any position, in any variant, advances or even pins.
    for position in [0u64, 3, 6, 7, 10, 11, 500] {
        for variant in [0u8, 1] {
            assert_eq!(
                pin.offer(group_head(chain, position, variant), &verifier),
                PinVerdict::Refused(refusal),
                "position {position}, variant {variant}"
            );
        }
    }
    assert_eq!(pin.seq(&chain), Some(seq(6)));
    // The restored timeline goes on from the survivor: heads of the epoch 1 advance the pin.
    assert_eq!(
        pin.offer(group_head_in(chain, 7, 0, 1, 7_000), &verifier),
        PinVerdict::Advanced
    );
    assert_eq!(pin.seq(&chain), Some(seq(7)));
    // A second restore raises the floor again: the heads of the first restored timeline (epoch 1)
    // are now the lost ones.
    // (Stamped after the head the device pinned from the restored timeline, signed at 7,000.)
    let second = map_signed_at(2, 8_000, vec![head_at(chain, 5, 0)]);
    reanchor(&mut pin, &second, &strict).expect("a second restore");
    assert_eq!(pin.restore_epoch(), epoch(2));
    assert_eq!(pin.seq(&chain), Some(seq(5)));
    assert_eq!(
        pin.offer(group_head_in(chain, 7, 0, 1, 7_000), &verifier),
        PinVerdict::Refused(HeadRefusal::BelowRestoreEpoch {
            head: epoch(1),
            floor: epoch(2)
        })
    );
    assert_eq!(
        pin.offer(group_head_in(chain, 6, 0, 2, 9_000), &verifier),
        PinVerdict::Advanced
    );
    // A device born after the first restore refuses the lost timeline from its first head.
    let mut born = HeadPin::starting_at(epoch(1));
    assert_eq!(
        born.offer(lost, &verifier),
        PinVerdict::Refused(refusal),
        "a device born after the restore never pins a head of the lost timeline"
    );
    assert!(born.is_empty());
}

/// X-DELTA-W1S17A-3, the attack on the way back: a record that arrives late (the device missed it) is
/// not applied to a chain whose pinned signed head is of the restored timeline (its restore epoch is
/// the record's or above it): the device already follows the restored timeline there, and the
/// record's survivors are behind that progress. The other chains of the record are re-anchored, and
/// the floor is raised either way.
#[test]
fn a_late_record_cannot_reanchor_behind_a_newer_head() {
    let verifier = FakeHeadVerifier::group();
    let restore_verifier = FakeRestoreVerifier;
    let strict = StrictTrust::new(&restore_verifier);
    // A device that pinned the team log at 10 (signed at 100), the space 1 at 4 (40) and the space 2
    // at 20 (200) before the restore, then missed the record of epoch 1 (stamped 500) and met a head
    // of the restored timeline of the team log from a peer: position 12, epoch 1, signed at 600.
    let mut pin = device();
    assert_eq!(
        pin.offer(group_head_in(team_log(1), 12, 0, 1, 600), &verifier),
        PinVerdict::Advanced,
        "a head of a restore the device has not been announced yet is an ordinary head"
    );
    assert_eq!(
        pin.restore_epoch(),
        epoch(0),
        "the floor moves only with a record"
    );

    // The late record lists the survivors of all three chains.
    let rec = map_signed_at(
        1,
        500,
        vec![
            head_at(team_log(1), 6, 0),
            head_at(space(1), 3, 0),
            head_at(space(2), 18, 0),
        ],
    );
    let (verified, done) =
        reanchor(&mut pin, &rec, &strict).expect("a record signed by the map key");

    // The team log is KEPT where it is: its pinned head was signed at 600, after the record at 500.
    assert_eq!(
        done.kept,
        vec![Kept {
            chain: team_log(1),
            pinned: head_at(team_log(1), 12, 0),
            listed: head_at(team_log(1), 6, 0)
        }]
    );
    assert_eq!(pin.head(&team_log(1)), Some(head_at(team_log(1), 12, 0)));
    assert!(
        pin.signed_head(&team_log(1)).is_some(),
        "its signed head is still held"
    );
    // The other two were signed before the record (40 and 200): re-anchored to the survivors.
    assert_eq!(done.moved.len(), 2);
    assert_eq!(pin.head(&space(1)), Some(head_at(space(1), 3, 0)));
    assert_eq!(pin.head(&space(2)), Some(head_at(space(2), 18, 0)));
    assert_eq!(
        done.resend(&read(&[&rec])),
        vec![again(space(1), 4, 4), again(space(2), 19, 20)]
    );
    // The floor is the record's epoch in any case, and the witness still lists all three chains.
    assert_eq!(pin.restore_epoch(), epoch(1));
    assert_eq!(done.epoch, epoch(1));
    assert!(
        verified.covers(&team_log(1)) && verified.covers(&space(1)) && verified.covers(&space(2))
    );
    // Heads of the lost timeline are refused from now on, for the chain that was kept too.
    assert_eq!(
        pin.offer(group_head_in(team_log(1), 13, 0, 0, 130), &verifier),
        PinVerdict::Refused(HeadRefusal::BelowRestoreEpoch {
            head: epoch(0),
            floor: epoch(1)
        })
    );

    // The epoch decides, not the stamp: a pinned head of the old epoch signed AT the record's stamp
    // is of the lost timeline.
    let mut level = device();
    assert_eq!(
        level.offer(group_head_in(team_log(1), 12, 0, 0, 500), &verifier),
        PinVerdict::Advanced
    );
    let rec = map_signed_at(1, 500, vec![head_at(team_log(1), 6, 0)]);
    let (_, done) = reanchor(&mut level, &rec, &strict).expect("the map key");
    assert!(done.kept.is_empty());
    assert_eq!(level.seq(&team_log(1)), Some(seq(6)));
    // A pin that holds a position set by an earlier record has no signed head to compare: a later
    // record (epoch 2) re-anchors it.
    let second = map_signed_at(2, 400, vec![head_at(team_log(1), 4, 0)]);
    let (_, done) = reanchor(&mut level, &second, &strict).expect("a second record");
    assert!(done.kept.is_empty());
    assert_eq!(level.seq(&team_log(1)), Some(seq(4)));
    // Nothing is kept for a chain the device pinned nothing of.
    let mut empty = HeadPin::new();
    let rec = map_signed_at(1, 500, vec![head_at(team_log(1), 6, 0)]);
    let (_, done) = reanchor(&mut empty, &rec, &strict).expect("the map key");
    assert!(done.kept.is_empty());
    assert_eq!(done.moved.len(), 1);
}

/// Stamps are whole seconds, so the leader can sign a head of the restored timeline in the second of
/// the record. That head is of the restored timeline all the same: a late record keeps it. A head of
/// the lost timeline with a later stamp than the record is not: the record takes it back.
#[test]
fn a_late_record_is_judged_by_the_restore_epoch_and_not_by_the_stamp() {
    let verifier = FakeHeadVerifier::group();
    let restore_verifier = FakeRestoreVerifier;
    let strict = StrictTrust::new(&restore_verifier);

    // A head of epoch 1 signed in the very second of the record (500): kept.
    let mut same_second = device();
    assert_eq!(
        same_second.offer(group_head_in(team_log(1), 12, 0, 1, 500), &verifier),
        PinVerdict::Advanced
    );
    let rec = map_signed_at(1, 500, vec![head_at(team_log(1), 6, 0)]);
    let (_, done) = reanchor(&mut same_second, &rec, &strict).expect("the map key");
    assert_eq!(
        done.kept,
        vec![Kept {
            chain: team_log(1),
            pinned: head_at(team_log(1), 12, 0),
            listed: head_at(team_log(1), 6, 0)
        }]
    );
    assert_eq!(same_second.seq(&team_log(1)), Some(seq(12)));

    // A head of epoch 0 with a stamp after the record (600): it is of the lost timeline, so the
    // record moves the pin back to the survivor.
    let mut lost = device();
    assert_eq!(
        lost.offer(group_head_in(team_log(1), 12, 0, 0, 600), &verifier),
        PinVerdict::Advanced
    );
    let rec = map_signed_at(1, 500, vec![head_at(team_log(1), 6, 0)]);
    let (_, done) = reanchor(&mut lost, &rec, &strict).expect("the map key");
    assert!(done.kept.is_empty());
    assert_eq!(done.moved.len(), 1);
    assert_eq!(lost.seq(&team_log(1)), Some(seq(6)));

    // A head of a LATER epoch than the record (the device met epoch 2 before the record of epoch 1)
    // is of the restored timeline too: kept.
    let mut later = device();
    assert_eq!(
        later.offer(group_head_in(team_log(1), 12, 0, 2, 100), &verifier),
        PinVerdict::Advanced
    );
    let rec = map_signed_at(1, 500, vec![head_at(team_log(1), 6, 0)]);
    let (_, done) = reanchor(&mut later, &rec, &strict).expect("the map key");
    assert_eq!(done.kept.len(), 1);
    assert_eq!(later.seq(&team_log(1)), Some(seq(12)));
}

// ---------------------------------------------------------------------------------------------
// The rows
// ---------------------------------------------------------------------------------------------

/// The log of the space `fill` after a restore: its entry `number`, whose hash follows from `variant`.
fn log_row(fill: u8, number: u64, variant: u8) -> RestoreRow {
    RestoreRow::Log {
        space: SpaceId::from_bytes([fill; 16]),
        end: end_of(number, variant),
        before: epoch(0),
    }
}

fn end_of(number: u64, variant: u8) -> LogEnd {
    LogEnd::Entry {
        number: NonZeroU64::new(number).expect("entries are counted from 1"),
        hash: Hash48::from_bytes([variant; 48]),
    }
}

/// The row of a chain, from a copy that was made before any restore.
fn chain_row(head: Head) -> RestoreRow {
    RestoreRow::Chain {
        head,
        before: epoch(0),
    }
}

/// The restore `number` of a server with two spaces, signed by the map key. A device sees the rows
/// that `may_see` allows.
fn two_spaces(number: u64, may_see: impl Fn(&RowName) -> bool) -> RestoreNotice {
    let rows = RestoreRows::new([
        chain_row(head_at(team_log(1), 6, 0)),
        chain_row(head_at(space(1), 3, 0)),
        chain_row(head_at(space(2), 18, 0)),
        log_row(1, 40, 0),
        log_row(2, 50, 0),
    ])
    .expect("five different rows");
    let mut record = rows.record(epoch(number), at(500)).expect("the root");
    sign_record(&mut record, false);
    RestoreNotice {
        record,
        rows: rows.show(may_see).expect("the proofs"),
    }
}

/// Whether a row is about the space `fill`.
fn is_of(name: &RowName, fill: u8) -> bool {
    *name == RowName::Chain(space(fill)) || *name == RowName::Log(SpaceId::from_bytes([fill; 16]))
}

/// The server that shows the rows is the one a device must not trust here: it wants the device to go
/// back further than the operator said. The record is honestly signed in every case.
#[test]
fn a_row_that_the_signed_record_does_not_hold_is_refused() {
    let verifier = FakeRestoreVerifier;
    let strict = StrictTrust::new(&verifier);
    let good = two_spaces(1, |name| is_of(name, 1));
    assert!(verify_record(&good, &strict).is_ok());
    let chain = RowName::Chain(space(1));
    let log = RowName::Log(SpaceId::from_bytes([1; 16]));

    let refused = |what: &str, name: RowName, change: &dyn Fn(&mut RestoreNotice)| {
        let mut notice = good.clone();
        change(&mut notice);
        let mut pin = device();
        let before = snapshot(&pin);
        let refusal = reanchor(&mut pin, &notice, &strict).expect_err(what);
        assert_eq!(refusal, RestoreRefusal::NotInTheRecord(name), "{what}");
        assert_eq!(refusal.class(), RefusalClass::Alarm, "{what}");
        assert_eq!(snapshot(&pin), before, "{what}: the pin moved");
    };
    // An older position of the chain, and an older entry of the log.
    refused("a changed head", chain, &|notice| {
        notice.rows[0].row = chain_row(head_at(space(1), 2, 0));
    });
    refused("a changed number", log, &|notice| {
        notice.rows[1].row = log_row(1, 39, 0);
    });
    refused("a changed hash", log, &|notice| {
        notice.rows[1].row = log_row(1, 40, 1);
    });
    refused("a log that is said to be empty", log, &|notice| {
        notice.rows[1].row = RestoreRow::Log {
            space: SpaceId::from_bytes([1; 16]),
            end: LogEnd::Empty,
            before: epoch(0),
        };
    });
    // The row of the member list, shown as if it were one of the log of files, and the other way.
    refused("a chain shown as a log", log, &|notice| {
        let head = head_at(space(1), 3, 0);
        notice.rows[1].row = RestoreRow::Log {
            space: SpaceId::from_bytes([1; 16]),
            end: LogEnd::Entry {
                number: NonZeroU64::new(head.seq.get()).expect("not 0"),
                hash: head.hash,
            },
            before: epoch(0),
        };
        notice.rows[1].index = notice.rows[0].index;
        notice.rows[1].path = notice.rows[0].path.clone();
        notice.rows.remove(0);
    });
    // A true row of another restore, with its true proof there.
    let other = RestoreRows::new([
        chain_row(head_at(space(1), 1, 0)),
        chain_row(head_at(space(7), 1, 0)),
    ])
    .expect("two different rows")
    .show(|name| is_of(name, 1))
    .expect("the proof");
    refused("a row of another restore", chain, &|notice| {
        notice.rows = other.clone();
    });
    // The right row with no proof, a short one, and that of its neighbour.
    refused("no proof", chain, &|notice| notice.rows[0].path.clear());
    refused("a short proof", chain, &|notice| {
        notice.rows[0].path.pop();
    });
    refused("the proof of another row", log, &|notice| {
        notice.rows[1].path = notice.rows[0].path.clone();
    });
    refused("a place beyond the tree", log, &|notice| {
        notice.rows[1].index = LeafIndex(notice.record.rows.0);
    });
}

/// A guest of the first space. The restore set the whole server back, and he learns that it covers his
/// space, and not even that there is a second one. What he was not shown stays refused.
#[test]
fn a_device_is_shown_its_own_rows_and_everything_else_stays_refused() {
    let verifier = FakeRestoreVerifier;
    let strict = StrictTrust::new(&verifier);
    let notice = two_spaces(1, |name| is_of(name, 1));
    assert_eq!(notice.rows.len(), 2);
    let restore = verify_record(&notice, &strict).expect("signed by the map key");
    let first = SpaceId::from_bytes([1; 16]);
    let second = SpaceId::from_bytes([2; 16]);
    assert!(restore.covers(&space(1)));
    assert!(!restore.covers(&space(2)) && !restore.covers(&team_log(1)));
    assert_eq!(
        restore.log(&first),
        Some(LogEnd::Entry {
            number: NonZeroU64::new(40).expect("not 0"),
            hash: Hash48::from_bytes([0; 48]),
        })
    );
    assert_eq!(restore.log(&second), None);

    // A device that follows the second space too goes on refusing the old state there.
    let mut pin = device();
    restore.apply(&mut pin).expect("the first restore");
    assert_eq!(pin.seq(&space(1)), Some(seq(3)));
    assert_eq!(pin.seq(&space(2)), Some(seq(20)));
    assert_eq!(
        pin.offer(
            group_head_in(space(2), 18, 0, 1, 600),
            &FakeHeadVerifier::group()
        ),
        PinVerdict::RefusedOlder { newest: seq(20) }
    );

    // The member list of a space and the log of its files are two things. A restore that has a row for
    // the one says nothing about the other.
    let only_the_chain = two_spaces(1, |name| *name == RowName::Chain(space(1)));
    let restore = verify_record(&only_the_chain, &strict).expect("signed by the map key");
    assert!(restore.covers(&space(1)));
    assert_eq!(restore.log(&first), None);
}

/// A device asks for its spaces one after the other. The first answer raises the floor, and the rows of
/// the second one count all the same. Without that, a server that keeps a row back once would lock the
/// device out of this space for good.
#[test]
fn the_rows_of_one_restore_can_come_one_after_the_other() {
    let verifier = FakeRestoreVerifier;
    let strict = StrictTrust::new(&verifier);
    let first = two_spaces(1, |name| is_of(name, 1));
    let second = two_spaces(1, |name| is_of(name, 2));
    let mut pin = device();
    reanchor(&mut pin, &first, &strict).expect("the rows of the first space");
    assert_eq!(pin.restore_epoch(), epoch(1));
    let (_, done) = reanchor(&mut pin, &second, &strict).expect("the rows of the second space");
    assert_eq!(
        done.resend(&read(&[&first, &second])),
        vec![again(space(2), 19, 20)]
    );
    assert_eq!(pin.seq(&space(1)), Some(seq(3)));
    assert_eq!(pin.seq(&space(2)), Some(seq(18)));

    // Each row counts once: the device has gone on since, and nothing takes it back.
    let heads = FakeHeadVerifier::group();
    assert_eq!(
        pin.offer(group_head_in(space(1), 9, 0, 1, 700), &heads),
        PinVerdict::Advanced
    );
    let both = two_spaces(1, |name| is_of(name, 1) || is_of(name, 2));
    for old in [&first, &second, &both] {
        assert_eq!(
            reanchor(&mut pin, old, &strict).expect_err("nothing new in it"),
            RestoreRefusal::Replayed {
                record: epoch(1),
                pinned: epoch(1)
            }
        );
    }
    assert_eq!(pin.seq(&space(1)), Some(seq(9)));

    // Another record with the same number, signed by the map key too. One of the two is wrong, and
    // the device cannot know which.
    let other = map_signed(1, vec![head_at(team_log(1), 2, 0)], false);
    let before = snapshot(&pin);
    let refusal = reanchor(&mut pin, &other, &strict).expect_err("a second one with this number");
    assert_eq!(refusal, RestoreRefusal::AnotherOne(epoch(1)));
    assert_eq!(refusal.class(), RefusalClass::Alarm);
    assert_eq!(snapshot(&pin), before);

    // The next restore begins from nothing again: it moves the chains that this one has moved.
    let next = two_spaces(2, |name| is_of(name, 1));
    let (_, done) = reanchor(&mut pin, &next, &strict).expect("a later restore");
    assert_eq!(done.moved.len(), 1);
    assert_eq!(pin.seq(&space(1)), Some(seq(3)));
}

/// Restore 1 set the whole server back. Restore 2 is about the files of the first space only, so it has
/// one row, the log of that space. The heads that the group signed after restore 1 are all still true,
/// and the device has not yet asked for the second space of restore 1.
#[test]
fn a_restore_of_one_space_leaves_the_chains_alone() {
    let verifier = FakeRestoreVerifier;
    let strict = StrictTrust::new(&verifier);
    let whole_server = two_spaces(1, |name| is_of(name, 1));
    let mut pin = device();
    reanchor(&mut pin, &whole_server, &strict).expect("restore 1");

    let of_one_space = |number: u64, entry: u64| {
        let (space, end) = (SpaceId::from_bytes([1; 16]), end_of(entry, 0));
        let rows = RestoreRows::of_space(space, end, epoch(0)).expect("one row");
        let mut record = rows.record(epoch(number), at(800)).expect("the root");
        sign_record(&mut record, false);
        RestoreNotice {
            record,
            rows: rows.show(|_| true).expect("the proof"),
        }
    };
    let before = snapshot(&pin);
    // The device may ask for it twice, there is no harm in that.
    for _ in 0..2 {
        let (restore, done) = reanchor(&mut pin, &of_one_space(2, 30), &strict).expect("restore 2");
        assert!(restore.log(&SpaceId::from_bytes([1; 16])).is_some());
        assert_eq!(done.epoch, epoch(1));
        assert!(done.moved.is_empty() && done.kept.is_empty());
        assert_eq!(snapshot(&pin), before);
    }
    assert_eq!(
        pin.offer(
            group_head_in(space(1), 9, 0, 1, 700),
            &FakeHeadVerifier::group()
        ),
        PinVerdict::Advanced
    );
    let rest = two_spaces(1, |name| is_of(name, 2));
    let (_, done) = reanchor(&mut pin, &rest, &strict).expect("the other rows of restore 1");
    assert_eq!(done.moved.len(), 1);
    assert_eq!(pin.seq(&space(2)), Some(seq(18)));

    // The whole server again, with the next number.
    let third = two_spaces(3, |name| is_of(name, 1));
    reanchor(&mut pin, &third, &strict).expect("restore 3");
    assert_eq!(pin.restore_epoch(), epoch(3));
    assert_eq!(pin.seq(&space(1)), Some(seq(3)));
    // A record with one row and the number of the restore that the pin follows is a second one.
    assert_eq!(
        reanchor(&mut pin, &of_one_space(3, 30), &strict).expect_err("two with the number 3"),
        RestoreRefusal::AnotherOne(epoch(3))
    );
}

/// Every field of the record is under the signature: nobody can say afterwards that it was another
/// restore, another time, or that there were more rows. A tree with a weak hash is refused before
/// anybody looks at a proof in it, although the map key has signed it.
#[test]
fn every_field_of_the_record_is_signed_and_the_tree_must_be_strong() {
    let verifier = FakeRestoreVerifier;
    let strict = StrictTrust::new(&verifier);
    let good = two_spaces(1, |_| true);
    let bad = RestoreRefusal::BadSignature(VerifyError::BadSignature);
    let other_root = chain_rows(survivors())
        .record(epoch(1), at(500))
        .expect("the root")
        .root;
    let one_space = RestoreOf::Space {
        space: SpaceId::from_bytes([1; 16]),
    };
    let changes: [(&str, &dyn Fn(&mut RestoreNotice)); 5] = [
        ("the number", &|notice| notice.record.epoch = epoch(2)),
        ("what was set back", &|notice| notice.record.of = one_space),
        ("the time", &|notice| notice.record.at = at(501)),
        ("the rows", &|notice| {
            notice.record.rows = TreeSize(notice.record.rows.0 + 1);
        }),
        ("the root", &|notice| notice.record.root = other_root),
    ];
    for (what, change) in changes {
        let mut notice = good.clone();
        change(&mut notice);
        assert_eq!(verify_record(&notice, &strict).err(), Some(bad), "{what}");
    }

    let row = chain_row(head_at(space(1), 3, 0));
    let mut weak = Tree::with_alg(TreeAlg::Sha256, MemStore::new()).expect("an empty tree");
    weak.append(&row.to_bytes()).expect("one row");
    let mut notice = two_spaces(1, |name| *name == row.name());
    notice.rows[0].index = LeafIndex(0);
    notice.rows[0].path.clear();
    notice.record.rows = TreeSize(1);
    notice.record.root = weak.root().expect("the root");
    sign_record(&mut notice.record, false);
    assert_eq!(
        verify_record(&notice, &strict).err(),
        Some(RestoreRefusal::WeakTree)
    );
}

/// What is hashed and signed is written down here byte by byte, because the operator's program, the
/// servers and every client have to make the same bytes.
#[test]
fn a_row_and_a_record_have_one_byte_form() {
    let head = Head {
        chain: team_log(1),
        seq: seq(0x0102),
        hash: Hash48::from_bytes([9; 48]),
    };
    let row = |kind: u8, id: [u8; 16], number: u64, hash: u8, before: u64| {
        let mut bytes = vec![kind];
        bytes.extend_from_slice(&id);
        bytes.extend_from_slice(&number.to_be_bytes());
        bytes.extend_from_slice(&[hash; 48]);
        bytes.extend_from_slice(&before.to_be_bytes());
        assert_eq!(bytes.len(), 81);
        bytes
    };
    let of_space = Head {
        chain: space(5),
        ..head
    };
    let empty = RestoreRow::Log {
        space: SpaceId::from_bytes([5; 16]),
        end: LogEnd::Empty,
        before: epoch(0x0304),
    };
    let after = |head| RestoreRow::Chain {
        head,
        before: epoch(0x0304),
    };
    let cases = [
        (after(head), row(1, head.chain.id, 0x0102, 9, 0x0304)),
        (after(of_space), row(2, [5; 16], 0x0102, 9, 0x0304)),
        (log_row(5, 0x0102, 9), row(3, [5; 16], 0x0102, 9, 0)),
        (empty, row(3, [5; 16], 0, 0, 0x0304)),
    ];
    for (made, wanted) in cases {
        assert_eq!(made.to_bytes().to_vec(), wanted, "{made:?}");
    }

    let record = chain_rows(vec![head])
        .record(epoch(3), at(500))
        .expect("the root");
    let mut wanted = Vec::new();
    wanted.extend_from_slice(&3u64.to_be_bytes());
    wanted.extend_from_slice(&500u64.to_be_bytes());
    // The whole storage was set back.
    wanted.push(1);
    wanted.extend_from_slice(&1u64.to_be_bytes());
    // The id of the tree with SHA-384, and the root: with one row it is the hash of that row.
    wanted.push(2);
    let leaf = TreeAlg::Sha384.leaf_hash(&row(1, head.chain.id, 0x0102, 9, 0));
    wanted.extend_from_slice(leaf.as_bytes());
    assert_eq!(record.signed_bytes(), wanted);

    // The files of the space 5 alone.
    let record = RestoreRows::of_space(SpaceId::from_bytes([5; 16]), end_of(0x0102, 9), epoch(0))
        .and_then(|rows| rows.record(epoch(3), at(500)))
        .expect("the root");
    let mut wanted = Vec::new();
    wanted.extend_from_slice(&3u64.to_be_bytes());
    wanted.extend_from_slice(&500u64.to_be_bytes());
    wanted.push(2);
    wanted.extend_from_slice(&[5; 16]);
    wanted.extend_from_slice(&1u64.to_be_bytes());
    wanted.push(2);
    let leaf = TreeAlg::Sha384.leaf_hash(&row(3, [5; 16], 0x0102, 9, 0));
    wanted.extend_from_slice(leaf.as_bytes());
    assert_eq!(record.signed_bytes(), wanted);
    assert_eq!(RESTORE_RECORD_V2.as_str(), "azlin-restore-record-v2");
}

/// The operator sets back one space, and his program puts the row of a team log beside it, or the files of another
/// space. He has signed "the files of the space 1", so nothing else may go back by it.
#[test]
fn a_restore_of_one_space_has_one_row() {
    let verifier = FakeRestoreVerifier;
    let strict = StrictTrust::new(&verifier);
    let log = |fill: u8| RowName::Log(SpaceId::from_bytes([fill; 16]));
    let signed = |of: RestoreOf, shown: RowName| {
        let mut notice = two_spaces(2, |name| *name == shown);
        notice.record.of = of;
        sign_record(&mut notice.record, false);
        verify_record(&notice, &strict).map(|restore| restore.of())
    };
    let of = RestoreOf::Space {
        space: SpaceId::from_bytes([1; 16]),
    };
    assert_eq!(signed(of, log(1)).ok(), Some(of));
    let others = [
        log(2),
        RowName::Chain(team_log(1)),
        // The member list of the same space.
        RowName::Chain(space(1)),
    ];
    for other in others {
        let refusal = signed(of, other).expect_err("the row of another list");
        assert_eq!(refusal, RestoreRefusal::NotAbout(other));
        assert_eq!(refusal.class(), RefusalClass::Refuse);
        assert_eq!(
            signed(RestoreOf::Storage, other).ok(),
            Some(RestoreOf::Storage)
        );
    }
}
