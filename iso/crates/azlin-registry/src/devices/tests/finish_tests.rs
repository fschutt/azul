//! S9C-09: `device_enroll_finish`, the first token family of an active device (planning/architecture.md
//! section 5.3 `reg_family`, section 2.4 "refresh: device key or token"; the old `fresh_grant` and
//! `grant_again` of the token server).

use azlin_regbase::{
    AccountId, FamilyId, Generation, HardwareChip, HardwareSignature, KeyProof, ProofPurpose,
    SignatureSet,
};

use crate::devices::{apply_device, Canceller, DeviceCmd, DeviceRefusal, DeviceReply};
use crate::error::ApplyError;
use crate::family;
use crate::rows::{DeviceState, FamilyRow, ProofOnConnection};
use crate::store::Change;
use crate::testkit::{connection, key_proof, public_point, TestToken};

use super::support::*;

/// The command of a finish with the proof of `n` and the family id of `family` bytes.
fn finish(w: &World, n: &NewDevice, family: u8, token: &TestToken) -> DeviceCmd {
    DeviceCmd::EnrollFinish {
        account: w.account,
        device: n.id,
        proof: n.proof(&w.account, 1),
        family: FamilyId::from_bytes([family; 16]),
        new_hash: token.hash,
    }
}

/// S9C-09 `finish_issues_the_first_family_once` [M] (old `fresh_grant`, `grant_again`): a valid proof
/// of an active device makes its first family (generation 0, unused); the same call again before the
/// token was presented rotates once more and answers generation 1, with the same family id; after the
/// token was presented it is `already_answered`.
#[test]
fn s9c_09_finish_issues_the_first_family_once() {
    let mut w = World::business();
    let alice = w.alice;
    let n = new_device(1);
    w.enroll_own(alice, &n);
    let t1 = TestToken::from_bytes([11; 32]);
    let applied = w.run(NOW, finish(&w, &n, 0xa1, &t1));
    assert_eq!(
        reply(&applied),
        DeviceReply::FirstFamily {
            generation: Generation::ZERO
        }
    );
    assert_eq!(applied.changes.len(), 1);
    assert!(applied.events.is_empty() && applied.effects.is_empty());
    let families = w.families(n.id);
    assert_eq!(families.len(), 1);
    let first: FamilyRow = families[0].clone();
    assert_eq!(first.family, FamilyId::from_bytes([0xa1; 16]));
    assert_eq!(first.account, w.account);
    assert_eq!(first.member, alice);
    assert_eq!(first.device, n.id);
    assert_eq!(first.current, t1.hash);
    assert_eq!(first.generation, Generation::ZERO);
    assert!(!first.current_used);
    assert!(first.used.is_empty());
    assert_eq!(first.revoked_at, None);
    assert_eq!(first.created_at, day(NOW));

    // the answer was lost: asked again before the token was presented, another id and token
    let t2 = TestToken::from_bytes([12; 32]);
    let again = w.run(NOW + 60, finish(&w, &n, 0xa2, &t2));
    assert_eq!(
        reply(&again),
        DeviceReply::FirstFamily {
            generation: Generation::new(1)
        }
    );
    let families = w.families(n.id);
    assert_eq!(families.len(), 1, "a device never holds a second family");
    assert_eq!(families[0].family, first.family, "the same family id");
    assert_eq!(families[0].current, t2.hash);
    assert_eq!(families[0].used.as_slice(), &[t1.hash]);
    assert!(!families[0].current_used);
    // lost twice
    let t3 = TestToken::from_bytes([13; 32]);
    let third = w.run(NOW + 120, finish(&w, &n, 0xa3, &t3));
    assert_eq!(
        reply(&third),
        DeviceReply::FirstFamily {
            generation: Generation::new(2)
        }
    );
    // the token was presented: the claim is over
    let used = family::mark_used(&w.families(n.id)[0], day(NOW));
    w.f.reg.seed(&[Change::PutFamily(used.clone())]);
    let t4 = TestToken::from_bytes([14; 32]);
    let over = w.run(NOW + 180, finish(&w, &n, 0xa4, &t4));
    assert_eq!(refusal(&over), DeviceRefusal::AlreadyAnswered);
    assert_eq!(w.families(n.id), vec![used]);
}

/// S9C-09 (continued): a pending device (in its hold or not approved yet) gets no family and is told
/// when its hold ends; a revoked device is `credentials_revoked`; a family that was revoked is not
/// replaced by a second claim; two live families are a broken invariant.
#[test]
fn s9c_09_only_an_active_device_claims_and_only_once() {
    let mut w = World::business();
    let (account, alice, owner) = (w.account, w.alice, w.owner);
    let t = TestToken::from_bytes([21; 32]);
    // in its hold
    let q = new_device(2);
    w.begin(alice, &q);
    w.run(NOW, DeviceCmd::EnrollApprove(w.quorum_facts(alice, &q)));
    let applied = w.run(NOW + 60, finish(&w, &q, 0xb1, &t));
    assert_eq!(
        refusal(&applied),
        DeviceRefusal::DevicePending {
            hold_until: Some(at(NOW + HOLD))
        }
    );
    assert!(w.families(q.id).is_empty());
    // not approved yet
    let b = new_device(3);
    w.begin(alice, &b);
    let applied = w.run(NOW + 60, finish(&w, &b, 0xb2, &t));
    assert_eq!(
        refusal(&applied),
        DeviceRefusal::DevicePending { hold_until: None }
    );
    assert!(w.families(b.id).is_empty());
    // revoked (cancelled): the proof is valid, the device is dead
    let c = new_device(4);
    w.begin(alice, &c);
    w.run(
        NOW,
        DeviceCmd::EnrollCancel {
            account,
            device: c.id,
            by: Canceller::Admin(owner),
        },
    );
    let applied = w.run(NOW + 60, finish(&w, &c, 0xb3, &t));
    assert_eq!(refusal(&applied), DeviceRefusal::CredentialsRevoked);
    assert!(w.families(c.id).is_empty());
    // a family that was revoked (a reuse) is not answered by a second claim: the key-proof refresh is
    let d = new_device(5);
    w.enroll_own(alice, &d);
    w.run(NOW, finish(&w, &d, 0xb4, &t));
    let live = w.families(d.id)[0].clone();
    let dead = family::revoke(&live, day(NOW), crate::rows::RevokeReason::Reuse);
    w.f.reg.seed(&[Change::PutFamily(dead)]);
    let applied = w.run(NOW + 60, finish(&w, &d, 0xb5, &t));
    assert_eq!(refusal(&applied), DeviceRefusal::AlreadyAnswered);
    assert_eq!(w.families(d.id).len(), 1);
    // two live families of one device cannot happen: the registry says so
    let e = new_device(6);
    w.enroll_own(alice, &e);
    w.run(NOW, finish(&w, &e, 0xb6, &t));
    let (_, _extra) = w.f.add_family(e.id).unwrap();
    let cmd = finish(&w, &e, 0xb7, &t);
    let ctx = w.f.ctx(w.index + 1, NOW + 60);
    match apply_device(&w.f.reg, &ctx, &cmd) {
        Err(ApplyError::Invariant(broken)) => {
            assert_eq!(broken.name, "device_has_many_live_families");
        }
        other => panic!("expected a broken invariant, got {other:?}"),
    }
}

/// S9C-09 (continued): a wrong or foreign proof is `bad_proof`, nothing created: a signature of
/// another key, of another device, for another purpose or account, a corrupted signature; a device
/// of another account or none at all is `no_such_device`; a family id that names another device's
/// family is `family_exists`.
#[test]
fn s9c_09_a_wrong_or_foreign_proof_creates_nothing() {
    let mut w = World::business();
    let (account, alice) = (w.account, w.alice);
    let n = new_device(7);
    let other = new_device(8);
    w.enroll_own(alice, &n);
    let t = TestToken::from_bytes([31; 32]);
    let good = n.proof(&account, 1);
    // the set has the classical signature first and the post-quantum one last: one changed bit in either
    // of the two is enough, whatever the other says
    let changed = |byte: usize| {
        let mut bytes = good.proof.signature.as_bytes().to_vec();
        bytes[byte] ^= 1;
        ProofOnConnection {
            proof: KeyProof {
                signature: SignatureSet::from_bytes(&bytes).unwrap(),
                ..good.proof.clone()
            },
            ..good.clone()
        }
    };
    let last = good.proof.signature.as_bytes().len() - 1;
    let proofs = [
        ("another key", other.proof(&account, 1)),
        (
            "another device",
            key_proof(
                ProofPurpose::EnrollFinish,
                &account,
                other.id.as_bytes(),
                1,
                &n.pair,
            ),
        ),
        (
            "another connection",
            ProofOnConnection {
                exporter: connection(2),
                ..good.clone()
            },
        ),
        (
            "another purpose",
            key_proof(ProofPurpose::Refresh, &account, n.id.as_bytes(), 1, &n.pair),
        ),
        (
            "another account",
            key_proof(
                ProofPurpose::EnrollFinish,
                &AccountId::from_bytes([1; 16]),
                n.id.as_bytes(),
                1,
                &n.pair,
            ),
        ),
        ("a bit of the classical signature changed", changed(60)),
        ("a bit of the post-quantum signature changed", changed(last)),
    ];
    for (what, proof) in proofs {
        let cmd = DeviceCmd::EnrollFinish {
            account,
            device: n.id,
            proof,
            family: FamilyId::from_bytes([0xc1; 16]),
            new_hash: t.hash,
        };
        let applied = w.run(NOW, cmd);
        assert_eq!(refusal(&applied), DeviceRefusal::BadProof, "{what}");
        assert!(w.families(n.id).is_empty(), "{what}");
    }
    // the proof of the pending device of the same member is no proof for this one either
    // a device of another account, and none at all
    let cmd = DeviceCmd::EnrollFinish {
        account: AccountId::from_bytes([0xdd; 16]),
        device: n.id,
        proof: n.proof(&AccountId::from_bytes([0xdd; 16]), 1),
        family: FamilyId::from_bytes([0xc2; 16]),
        new_hash: t.hash,
    };
    assert_eq!(refusal(&w.run(NOW, cmd)), DeviceRefusal::NoSuchDevice);
    let ghost = new_device(9);
    let cmd = DeviceCmd::EnrollFinish {
        account,
        device: ghost.id,
        proof: ghost.proof(&account, 1),
        family: FamilyId::from_bytes([0xc3; 16]),
        new_hash: t.hash,
    };
    assert_eq!(refusal(&w.run(NOW, cmd)), DeviceRefusal::NoSuchDevice);
    // a family id of another device's family
    let bobs = w.active_device(w.bob);
    let (taken, _token) = w.f.add_family(bobs).unwrap();
    let cmd = DeviceCmd::EnrollFinish {
        account,
        device: n.id,
        proof: n.proof(&account, 1),
        family: taken,
        new_hash: t.hash,
    };
    assert_eq!(refusal(&w.run(NOW, cmd)), DeviceRefusal::FamilyExists);
    assert!(w.families(n.id).is_empty());
    assert_eq!(w.device(n.id).state, DeviceState::Active);
    // the valid proof still works
    let ok = w.run(NOW, finish(&w, &n, 0xc4, &t));
    assert_eq!(
        reply(&ok),
        DeviceReply::FirstFamily {
            generation: Generation::ZERO
        }
    );
}

/// A device that registered a key in its security chip gets no token without a signature of that key:
/// not with a proof that leaves it out, and not with 64 bytes that the chip did not make. Its own
/// signature is good both times. The other way round, a chip signature of a device that registered no
/// such key is refused too, so nobody takes it for a second key that was checked.
#[test]
fn s9c_09_a_device_with_a_key_in_a_chip_needs_its_signature() {
    let mut w = World::business();
    let (account, alice) = (w.account, w.alice);
    let mut with_chip = new_device(0x21);
    with_chip.keys.hardware = Some(public_point(HardwareChip::SecureEnclave));
    w.enroll_own(alice, &with_chip);
    let plain = new_device(0x22);
    w.enroll_own(alice, &plain);
    let t = TestToken::from_bytes([41; 32]);
    let foreign = HardwareSignature::from_bytes([7; HardwareSignature::LEN]);
    let cases = [
        ("missing", &with_chip, with_chip.proof(&account, 1)),
        (
            "wrong",
            &with_chip,
            with_chip.proof(&account, 1).with_hardware(foreign),
        ),
        (
            "not registered",
            &plain,
            plain.proof(&account, 1).with_hardware(foreign),
        ),
    ];
    for (what, device, proof) in cases {
        let cmd = DeviceCmd::EnrollFinish {
            account,
            device: device.id,
            proof,
            family: FamilyId::from_bytes([0xd1; 16]),
            new_hash: t.hash,
        };
        let applied = w.run(NOW, cmd);
        assert_eq!(refusal(&applied), DeviceRefusal::BadProof, "{what}");
        assert!(w.families(device.id).is_empty(), "{what}");
    }
    // the control: the device without such a key finishes with its own signature alone
    let ok = w.run(NOW, finish(&w, &plain, 0xd2, &t));
    assert_eq!(
        reply(&ok),
        DeviceReply::FirstFamily {
            generation: Generation::ZERO
        }
    );
}
