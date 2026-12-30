//! S9D-23: the operator's key revocation row (coordinator, 2026-11-14, answer to X-DELTA-W1S9D-5): the
//! stored anchors are the revocation record, and a signed row sets `revoked_from` in them.

use azlin_regbase::{AnchorSet, KeyWindow, LeaderTime, SignerPublic};

use super::support::{
    account_id, at, ctx_at, day, facts, signed, with_map_keys, FakeDefaults, FnVerifier, World,
};
use crate::account::{
    apply_entitlement, carry_revocations, AccountOutcome, AccountRefusal, AccountWrite,
    EntitlementError, EntitlementPut, KeyRevocationFacts, KeyRevocationOutcome, KeyRevocationReply,
    OperatorError, RevokedKind,
};
use crate::digest::registry_digest;
use crate::store::{Change, RegistryRead, RegistryStore};
use crate::testkit::{filler_signer, from_map};

/// The payments (or operator) key of this number.
fn key(n: u8) -> SignerPublic {
    filler_signer(n)
}

/// A window of a key, in service from the first day, not revoked unless `revoked_from` says so.
fn window(public: &SignerPublic, revoked_from: Option<LeaderTime>) -> KeyWindow {
    KeyWindow {
        public: public.clone(),
        not_before: at(0, 0),
        not_after: None,
        revoked_from,
    }
}

/// Anchors with these payments windows, an operator window and a map epoch.
fn anchors_of(payments: Vec<KeyWindow>) -> AnchorSet {
    AnchorSet {
        payments,
        operator: vec![window(&key(0x01), None)],
        from: from_map(5),
        ..AnchorSet::default()
    }
}

/// The facts of a row that revokes `key` from `from`.
fn row(key: &SignerPublic, from: LeaderTime) -> KeyRevocationFacts {
    KeyRevocationFacts {
        of: RevokedKind::Payments,
        key: key.id(),
        from,
    }
}

/// S9D-23 `a_signed_row_sets_revoked_from_in_the_stored_window`: the row names the key and the second;
/// the stored window of that key gets `revoked_from`, nothing else of the anchors changes.
#[test]
fn s9d_23_a_signed_row_sets_revoked_from_in_the_stored_window() {
    let (a, b) = (key(0x61), key(0x62));
    let mut world = World::new();
    let stored = anchors_of(vec![window(&a, None), window(&b, None)]);
    world.reg.seed(&[Change::PutAnchors(stored.clone())]);
    let applied = world.revoke_applied("revoke a", row(&a, at(10, 0)), at(11, 0));
    assert_eq!(
        applied.reply,
        KeyRevocationOutcome::Done(KeyRevocationReply {
            key: a.id(),
            write: AccountWrite::Updated
        })
    );
    assert!(applied.events.is_empty() && applied.effects.is_empty());
    assert_eq!(applied.changes.len(), 1);
    let mut expected = stored;
    expected.payments[0].revoked_from = Some(at(10, 0));
    assert_eq!(world.reg.anchors().unwrap(), expected);
}

/// A revocation only moves earlier: a later `from` (a replayed old row), the same one and a row for a
/// key revoked from before change nothing; an earlier one moves it.
#[test]
fn s9d_23_a_revocation_only_moves_earlier() {
    let a = key(0x61);
    let mut world = World::new();
    world.reg.seed(&[Change::PutAnchors(anchors_of(vec![window(
        &a,
        Some(at(10, 0)),
    )]))]);
    let before = registry_digest(&world.reg).unwrap();
    for (tag, from) in [("later", at(20, 0)), ("same", at(10, 0))] {
        let applied = world.revoke_applied(tag, row(&a, from), at(30, 0));
        assert_eq!(
            applied.reply,
            KeyRevocationOutcome::Done(KeyRevocationReply {
                key: a.id(),
                write: AccountWrite::Unchanged
            }),
            "{tag}"
        );
        assert!(applied.changes.is_empty(), "{tag}");
    }
    assert_eq!(registry_digest(&world.reg).unwrap(), before);
    let earlier = world.revoke_applied("earlier", row(&a, at(5, 0)), at(30, 0));
    assert!(matches!(
        earlier.reply,
        KeyRevocationOutcome::Done(reply) if reply.write == AccountWrite::Updated
    ));
    assert_eq!(
        world.reg.anchors().unwrap().payments[0].revoked_from,
        Some(at(5, 0))
    );
}

/// Every stored window of the named key is revoked, a window of another key and the operator's list are
/// not.
#[test]
fn s9d_23_every_window_of_the_key_and_no_other() {
    let (a, b) = (key(0x61), key(0x62));
    let mut world = World::new();
    let second = KeyWindow {
        not_before: at(40, 0),
        ..window(&a, Some(at(50, 0)))
    };
    let stored = anchors_of(vec![window(&a, None), window(&b, None), second]);
    world.reg.seed(&[Change::PutAnchors(stored.clone())]);
    world.revoke("revoke a", row(&a, at(10, 0)), at(11, 0));
    let after = world.reg.anchors().unwrap();
    assert_eq!(after.payments[0].revoked_from, Some(at(10, 0)));
    assert_eq!(after.payments[1].revoked_from, None, "another key");
    assert_eq!(
        after.payments[2].revoked_from,
        Some(at(10, 0)),
        "earlier than its own"
    );
    assert_eq!(after.operator, stored.operator);
    assert_eq!(after.identity, stored.identity);
    assert_eq!(after.from, stored.from);
}

/// A row that does not verify is `forbidden` and changes nothing (also for a key the anchors do not
/// know); a key that is in no payments window is `no_such_key`.
#[test]
fn s9d_23_a_row_that_does_not_verify_or_names_no_key_changes_nothing() {
    let a = key(0x61);
    let mut world = World::new();
    world
        .reg
        .seed(&[Change::PutAnchors(anchors_of(vec![window(&a, None)]))]);
    let before = registry_digest(&world.reg).unwrap();
    for error in [
        OperatorError::BadSignature,
        OperatorError::UnknownKey,
        OperatorError::KeyWindow,
        OperatorError::KeyRevoked,
        OperatorError::Malformed,
    ] {
        let unsigned = world.keys.refuse("bad", error);
        let applied = world.revoke_signed(unsigned, at(11, 0));
        assert_eq!(
            applied.reply,
            KeyRevocationOutcome::Refused(AccountRefusal::BadOperatorRow),
            "{error:?}"
        );
        assert!(applied.changes.is_empty());
    }
    let unknown_bytes = world.revoke_signed(signed("never taught"), at(11, 0));
    assert_eq!(
        unknown_bytes.reply,
        KeyRevocationOutcome::Refused(AccountRefusal::BadOperatorRow)
    );
    // a key that no payments window names (an operator key is no payments key)
    let nobody = world.revoke_applied("nobody", row(&key(0x01), at(10, 0)), at(11, 0));
    assert_eq!(
        nobody.reply,
        KeyRevocationOutcome::Refused(AccountRefusal::NoSuchKey)
    );
    assert!(nobody.changes.is_empty());
    let stranger = world.revoke_applied("stranger", row(&key(0x77), at(10, 0)), at(11, 0));
    assert_eq!(
        stranger.reply,
        KeyRevocationOutcome::Refused(AccountRefusal::NoSuchKey)
    );
    assert_eq!(registry_digest(&world.reg).unwrap(), before);
}

/// The row reaches the entitlements that follow: with the verifier applying azlin-creds' rule over the
/// anchors the registry hands it, an entitlement issued at or after the second is refused `key_revoked`
/// once the row is applied, and one issued before it is still accepted.
#[test]
fn s9d_23_a_revocation_reaches_the_entitlements_that_follow() {
    let account = account_id(1);
    let payments = key(0x61);
    let named = payments.id();
    let mut world = World::new();
    world.reg.seed(&[Change::PutAnchors(anchors_of(vec![window(
        &payments, None,
    )]))]);
    let verifier = FnVerifier(
        move |signed: &azlin_regbase::SignedBytes,
              anchors: &AnchorSet,
              _now: azlin_regbase::LeaderTime| {
            let (issued, version) = match signed.as_bytes() {
                b"before" => (5, 1),
                b"late" => (12, 2),
                _ => return Err(EntitlementError::Malformed),
            };
            let mut f = facts(account_id(1), version);
            f.issued_at = day(issued);
            let hit = anchors
                .payments
                .iter()
                .filter(|w| w.id() == named)
                .any(|w| {
                    w.revoked_from
                        .is_some_and(|from| f.issued_at.start() >= from)
                });
            if hit {
                Err(EntitlementError::KeyRevoked)
            } else {
                Ok(f)
            }
        },
    );
    let put = |world: &mut World, tag: &str, index: u64| {
        let cmd = EntitlementPut {
            account,
            signed: signed(tag),
        };
        let applied = apply_entitlement(
            &world.reg,
            &verifier,
            &FakeDefaults,
            &ctx_at(index, at(20, 0)),
            &cmd,
        )
        .unwrap();
        world.reg.commit(&applied.changes).unwrap();
        applied
    };
    // before the row, a key nobody revoked signs whatever it signs
    assert!(matches!(
        put(&mut world, "before", 1).reply,
        AccountOutcome::Done(_)
    ));
    // the operator revokes it from the 10th day
    world.revoke("revoke", row(&payments, at(10, 0)), at(20, 0));
    // dated on the 12th: refused, with the alarm word, and nothing changes
    let late = put(&mut world, "late", 3);
    assert_eq!(
        late.reply,
        AccountOutcome::Refused(AccountRefusal::KeyRevoked)
    );
    assert!(late.changes.is_empty());
    // what it signed on the 5th is untouched (the registry already holds it)
    let repeat = put(&mut world, "before", 4);
    assert!(
        matches!(repeat.reply, AccountOutcome::Done(reply) if reply.write == AccountWrite::Unchanged)
    );
}

/// The check of a word about a key gets the map keys that the registry holds and the leader's stamp, once for
/// each word.
#[test]
fn s9d_23_the_verifier_gets_the_map_keys_and_the_stamp() {
    let a = key(0x61);
    let mut world = World::new();
    let trust = with_map_keys(&mut world.reg);
    let stored = anchors_of(vec![window(&a, None)]);
    world.reg.seed(&[Change::PutAnchors(stored)]);
    world.revoke("revoke", row(&a, at(1, 0)), at(2, 0));
    assert_eq!(world.keys.calls(), vec![(trust, at(2, 0))]);
}

/// `carry_revocations`: a new map's anchors keep the revocations of the stored ones: the window that
/// names a revoked key gets the earliest `revoked_from`, the others and the rest of the set stay as the
/// map gave them.
#[test]
fn s9d_23_carry_revocations_keeps_what_a_new_map_forgets() {
    let (a, b, c) = (key(0x61), key(0x62), key(0x63));
    let stored = anchors_of(vec![
        window(&a, Some(at(10, 0))),
        window(&b, None),
        window(&c, Some(at(30, 0))),
    ]);
    let incoming = AnchorSet {
        payments: vec![
            window(&a, None),
            window(&b, None),
            window(&c, Some(at(5, 0))),
            window(&key(0x64), None),
        ],
        operator: vec![window(&key(0x09), None)],
        from: from_map(6),
        ..AnchorSet::default()
    };
    let carried = carry_revocations(&stored, incoming.clone());
    assert_eq!(
        carried.payments[0].revoked_from,
        Some(at(10, 0)),
        "forgotten by the map"
    );
    assert_eq!(carried.payments[1].revoked_from, None, "never revoked");
    assert_eq!(
        carried.payments[2].revoked_from,
        Some(at(5, 0)),
        "the map's is earlier"
    );
    assert_eq!(carried.payments[3].revoked_from, None, "a new key");
    assert_eq!(carried.operator, incoming.operator);
    assert_eq!(carried.from, from_map(6));
    // a stored revocation is carried onto every incoming window of its key
    let two_windows = AnchorSet {
        payments: vec![window(&a, None), window(&a, None)],
        ..AnchorSet::default()
    };
    let carried = carry_revocations(&stored, two_windows);
    assert!(carried
        .payments
        .iter()
        .all(|w| w.revoked_from == Some(at(10, 0))));
    // nothing stored: the incoming set as it is
    assert_eq!(
        carry_revocations(&AnchorSet::default(), incoming.clone()),
        incoming
    );
}

/// A key revocation row writes only the anchors, emits no event and no effect.
#[test]
fn s9d_23_a_row_writes_only_the_anchors() {
    let a = key(0x61);
    let mut world = World::new();
    world
        .reg
        .seed(&[Change::PutAnchors(anchors_of(vec![window(&a, None)]))]);
    let applied = world.revoke_applied("revoke", row(&a, at(1, 0)), at(2, 0));
    assert!(applied.events.is_empty() && applied.effects.is_empty());
    for change in &applied.changes {
        match change {
            Change::PutAnchors(anchors) => assert_eq!(anchors.from, from_map(5)),
            other => panic!("a key revocation wrote {other:?}"),
        }
    }
}
