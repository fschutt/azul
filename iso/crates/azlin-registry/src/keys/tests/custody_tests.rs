//! S9F-01 to S9F-03: what a new key has to show before the group takes it (planning/architecture.md
//! section 2.4 "The map names the group's long-lived identity key, which certifies each credential key",
//! "both sealed to each voter through the Raft log").

use azlin_creds::{sign_probe, ProbedKey, SeedSigner};
use azlin_regbase::{MetaGroupId, SealedBlob};

use super::support::*;
use crate::keys::{
    EpochPin, KeyCmd, KeyOutcome, KeyRefusal, CREDENTIAL_TAIL, KEY_BLOB_MAX, NO_END,
};
use crate::rows::{KeyKind, KeyState};
use crate::store::RegistryRead;
use crate::testkit::signing_key;

/// The answer to a refused command.
fn no(refusal: KeyRefusal) -> KeyOutcome {
    KeyOutcome::Refused(refusal)
}

/// S9F-01: the signed map decides which key is the group's identity key. A key it does not name is refused,
/// however well it is sealed and signed; the named one is active at once.
#[test]
fn s9f_01_the_identity_key_must_be_the_one_the_map_names() {
    let mut world = World::new(&[1, 2, 3]);
    let before = world.reg.key_epochs(GROUP).unwrap();
    assert_eq!(
        world.install(9, 1, at(0, 0)),
        no(KeyRefusal::IdentityNotInMap),
        "a key the map does not name"
    );
    assert_eq!(world.reg.key_epochs(GROUP).unwrap(), before);

    let cmd = world.identity(1, 1);
    assert_eq!(world.apply(&cmd, at(0, 0)), KeyOutcome::Done);
    let row = world.row(KeyKind::Identity, 1);
    assert_eq!(row.state, KeyState::Active);
    assert_eq!(row.public, *identity_key(1).public());
    assert_eq!(row.not_after, NO_END, "the map gives no end");
    assert_eq!(row.sealed.len(), 3);
    assert_eq!(
        row.cert, None,
        "nobody certifies the identity key but the map"
    );

    // The same command once more, as after a lost answer.
    assert_eq!(world.apply(&cmd, at(0, 5)), KeyOutcome::Stale);
    // The same number for another key, which the map names too.
    world.name_identities(&[1, 2]);
    assert_eq!(world.install(2, 1, at(0, 9)), no(KeyRefusal::EpochOrder));
    assert_eq!(world.row(KeyKind::Identity, 1), row);
}

/// S9F-01, the change of the identity key: the map names the new one first. The old key signs nothing from
/// then on, so its sealed copies are gone; its row stays as long as the map names it.
#[test]
fn s9f_01_a_new_identity_key_needs_the_map_first_and_the_old_one_stays_until_the_map_drops_it() {
    let mut world = World::founded(&[1, 2, 3]);
    assert_eq!(
        world.install(2, 2, at(1, 0)),
        no(KeyRefusal::IdentityNotInMap)
    );
    world.name_identities(&[1, 2]);
    assert_eq!(world.install(2, 2, at(1, 0)), KeyOutcome::Done);
    let old = world.row(KeyKind::Identity, 1);
    assert_eq!(old.state, KeyState::Previous);
    assert!(old.sealed.is_empty(), "the old secret key is wiped");
    assert_eq!(world.row(KeyKind::Identity, 2).state, KeyState::Active);
    // The credential key the old one certified goes on: the map still names the old one.
    assert!(world.plan(at(1, 0)).recertify.is_empty());

    assert!(world.sweep(at(1, 1)).retired.is_empty());
    world.name_identities(&[2]);
    assert_eq!(
        world.sweep(at(1, 2)).retired,
        [(KeyKind::Identity, e(1))],
        "the map dropped it"
    );
    assert_eq!(world.row(KeyKind::Identity, 1).state, KeyState::Retired);
}

/// The map names the key, and somebody who does not have its secret half brings it: the probe is a
/// signature of another key, or of the right key for another number. Without this lock such a command would
/// wipe the copies of the real identity key and put worthless ones in their place.
#[test]
fn s9f_01_whoever_brings_the_identity_key_proves_that_it_holds_it() {
    let mut world = World::founded(&[1, 2, 3]);
    world.name_identities(&[1, 2]);
    let good = world.identity(2, 2);
    let KeyCmd::InstallIdentity {
        epoch,
        public,
        sealed,
        seen,
        ..
    } = good.clone()
    else {
        panic!("not an install");
    };
    let mut with_proof_of = |key: u8, of: ProbedKey, number: u32| {
        let signer = SeedSigner::new(identity_key(key));
        KeyCmd::InstallIdentity {
            epoch,
            public: public.clone(),
            proof: sign_probe(&signer, of, GROUP, e(number), &mut world.ent).unwrap(),
            sealed: sealed.clone(),
            seen,
        }
    };
    let bad = [
        with_proof_of(3, ProbedKey::Identity, 2),
        with_proof_of(2, ProbedKey::Identity, 3),
        with_proof_of(2, ProbedKey::Credential, 2),
    ];
    for cmd in &bad {
        assert_eq!(world.apply(cmd, at(1, 0)), no(KeyRefusal::BadProbe));
    }
    assert_eq!(world.row(KeyKind::Identity, 1).sealed.len(), 3);
    assert_eq!(world.apply(&good, at(1, 0)), KeyOutcome::Done);
}

/// S9F-02: a credential key comes in with a certificate that counts now. Each case has one thing wrong.
#[test]
fn s9f_02_a_staged_key_needs_a_valid_certificate() {
    let mut world = World::founded(&[1, 2, 3]);
    let before = world.reg.key_epochs(GROUP).unwrap();
    let now = at(23, 0);
    let until = at(60, 0);
    let all = [1, 2, 3];

    // An identity key the group does not have, although the map names it.
    world.name_identities(&[1, 2]);
    let cmd = stage_with(&mut world, 2, signing_key(10), 2, now, until, &all);
    assert_eq!(world.apply(&cmd, now), no(KeyRefusal::BadCertificate));
    // The group's identity key, which the map does not name any more.
    world.name_identities(&[2]);
    let cmd = stage_with(&mut world, 1, signing_key(10), 2, now, until, &all);
    assert_eq!(world.apply(&cmd, now), no(KeyRefusal::BadCertificate));
    world.name_identities(&[1]);

    // A good certificate, one of whose two signatures is changed: byte 60 is Ed25519, byte 2,000 ML-DSA-87.
    for byte in [60, 2_000] {
        let KeyCmd::StageCredential {
            mut cert,
            sealed,
            seen,
        } = stage_with(&mut world, 1, signing_key(10), 2, now, until, &all)
        else {
            panic!("not a stage");
        };
        let mut set = cert.identity_sig.as_bytes().to_vec();
        set[byte] ^= 1;
        cert.identity_sig = azlin_regbase::SignatureSet::from_bytes(&set).unwrap();
        let cmd = KeyCmd::StageCredential { cert, sealed, seen };
        assert_eq!(
            world.apply(&cmd, now),
            no(KeyRefusal::BadCertificate),
            "byte {byte}"
        );
    }

    // A certificate whose key was exchanged afterwards.
    let KeyCmd::StageCredential {
        mut cert,
        sealed,
        seen,
    } = stage_with(&mut world, 1, signing_key(10), 2, now, until, &all)
    else {
        panic!("not a stage");
    };
    cert.cred_pub = signing_key(11).public().clone();
    let cmd = KeyCmd::StageCredential { cert, sealed, seen };
    assert_eq!(world.apply(&cmd, now), no(KeyRefusal::BadCertificate));

    // Another group's certificate, and windows that do not hold the moment.
    let mut foreign = stage_with(&mut world, 1, signing_key(10), 2, now, until, &all);
    if let KeyCmd::StageCredential { cert, .. } = &mut foreign {
        cert.group = MetaGroupId::new(1);
    }
    assert_eq!(world.apply(&foreign, now), no(KeyRefusal::WrongGroup));
    let good = stage_with(&mut world, 1, signing_key(10), 2, now, until, &all);
    for moment in [at(22, DAY - 1), until] {
        assert_eq!(world.apply(&good, moment), no(KeyRefusal::OutsideWindow));
    }

    // A gap in the numbers, and a number that is taken.
    for epoch in [1, 3] {
        let cmd = stage_with(&mut world, 1, signing_key(10), epoch, now, until, &all);
        assert_eq!(world.apply(&cmd, now), no(KeyRefusal::EpochOrder));
    }
    assert_eq!(world.reg.key_epochs(GROUP).unwrap(), before);

    // The good one comes in, and waits with its certificate.
    assert_eq!(world.apply(&good, now), KeyOutcome::Done);
    let row = world.row(KeyKind::Credential, 2);
    assert_eq!(row.state, KeyState::Staged);
    assert_eq!(
        row.cert.unwrap().as_bytes(),
        cert_of(&good).encode().unwrap()
    );
    assert_eq!(world.apply(&good, now), KeyOutcome::Stale, "a repeat");
    assert_eq!(world.state(1), KeyState::Active, "the old key goes on");
}

/// A new number always means a new key: the public key of any key the group knows is refused, and so a key
/// that was revoked cannot come back under another number.
#[test]
fn s9f_02_a_public_key_is_used_once() {
    let mut world = World::founded(&[1, 2, 3]);
    let now = at(5, 0);
    let first = stage_with(
        &mut world,
        1,
        signing_key(10),
        2,
        now,
        at(40, 0),
        &[1, 2, 3],
    );
    assert_eq!(world.apply(&first, now), KeyOutcome::Done);
    let revoke = KeyCmd::Revoke {
        kind: KeyKind::Credential,
        epoch: e(2),
        reason: crate::rows::RevokeReason::Compromised,
    };
    assert_eq!(world.apply(&revoke, now), KeyOutcome::Done);

    let again = stage_with(
        &mut world,
        1,
        signing_key(10),
        3,
        now,
        at(40, 0),
        &[1, 2, 3],
    );
    assert_eq!(world.apply(&again, now), no(KeyRefusal::KeyReused));
    // The identity key is no credential key either.
    let identity = stage_with(
        &mut world,
        1,
        identity_key(1),
        3,
        now,
        at(40, 0),
        &[1, 2, 3],
    );
    assert_eq!(world.apply(&identity, now), no(KeyRefusal::KeyReused));
}

/// Two leaders make a key at the same time: the second one is refused while the first is good.
#[test]
fn s9f_02_a_good_waiting_key_is_not_replaced() {
    let mut world = World::founded(&[1, 2, 3]);
    let now = at(23, 0);
    let first = stage_with(
        &mut world,
        1,
        signing_key(10),
        2,
        now,
        at(60, 0),
        &[1, 2, 3],
    );
    assert_eq!(world.apply(&first, now), KeyOutcome::Done);
    let second = stage_with(
        &mut world,
        1,
        signing_key(11),
        3,
        now,
        at(60, 0),
        &[1, 2, 3],
    );
    assert_eq!(world.apply(&second, now), no(KeyRefusal::AlreadyStaged));
    assert_eq!(world.state(2), KeyState::Staged);
}

/// S9F-03: one sealed copy for each voter of the registry's list, whatever the command says, with one,
/// three and five voters.
#[test]
fn s9f_03_the_sealed_set_is_exactly_the_voters() {
    for list in [&[1u64][..], &[1, 2, 3], &[1, 2, 3, 4, 5]] {
        let mut world = World::founded(list);
        let now = at(23, 0);
        let before = world.reg.key_epochs(GROUP).unwrap();
        let refused = |world: &mut World, holders: &[u64], what: &str| {
            let cmd = stage_with(world, 1, signing_key(10), 2, now, at(60, 0), holders);
            assert_eq!(
                world.apply(&cmd, now),
                no(KeyRefusal::SealSet),
                "{what}: {holders:?} for the voters {list:?}"
            );
        };
        refused(&mut world, &list[1..], "a voter has no copy");
        let mut more = list.to_vec();
        more.push(9);
        refused(&mut world, &more, "a copy for somebody who is no voter");
        let mut twice = list.to_vec();
        twice.push(list[0]);
        refused(&mut world, &twice, "two copies for one voter");
        let mut other = list.to_vec();
        other[0] = 9;
        refused(&mut world, &other, "a stranger in the place of a voter");
        assert_eq!(world.reg.key_epochs(GROUP).unwrap(), before);

        // Any order is taken, and the row has the voters' order.
        let mut turned = list.to_vec();
        turned.reverse();
        let cmd = stage_with(&mut world, 1, signing_key(10), 2, now, at(60, 0), &turned);
        assert_eq!(world.apply(&cmd, now), KeyOutcome::Done);
        let holders: Vec<u64> = world
            .row(KeyKind::Credential, 2)
            .sealed
            .iter()
            .map(|(voter, _)| voter.get())
            .collect();
        assert_eq!(holders, list);
    }
}

/// S9F-03, the same for the identity key, and the size of a copy.
#[test]
fn s9f_03_the_identity_key_too_and_no_copy_is_too_long() {
    let mut world = World::new(&[1, 2, 3]);
    let good = world.identity(1, 1);
    let with = |change: &dyn Fn(&mut crate::keys::Seals)| {
        let mut cmd = good.clone();
        if let KeyCmd::InstallIdentity { sealed, .. } = &mut cmd {
            change(sealed);
        }
        cmd
    };
    let short = with(&|sealed| {
        sealed.pop();
    });
    assert_eq!(world.apply(&short, at(0, 0)), no(KeyRefusal::SealSet));
    let limit = KEY_BLOB_MAX.get() as usize;
    let blob = |len: usize| SealedBlob::new(vec![7; len]).unwrap();
    let long = with(&|sealed| sealed[1].1 = blob(limit + 1));
    assert_eq!(world.apply(&long, at(0, 0)), no(KeyRefusal::BlobTooBig));
    let longest = with(&|sealed| sealed[1].1 = blob(limit));
    assert_eq!(world.apply(&longest, at(0, 0)), KeyOutcome::Done);
}

/// A registry without a list of voters takes no key: sealed to nobody is not "sealed to everybody".
#[test]
fn s9f_03_without_a_list_of_voters_no_key_comes_in() {
    let mut world = World::founded(&[1, 2, 3]);
    let now = at(23, 0);
    let to_nobody = stage_with(&mut world, 1, signing_key(10), 2, now, at(60, 0), &[]);
    world.set_voters(&[]);
    assert_eq!(world.apply(&to_nobody, now), no(KeyRefusal::NoVoters));
}

/// The leader's pin lifts the number after a restore, and only so far.
#[test]
fn s9f_02_the_number_goes_on_above_what_the_leader_has_seen() {
    let mut world = World::founded(&[1, 2, 3]);
    let now = at(5, 0);
    let until = at(40, CREDENTIAL_TAIL.as_secs());
    let with_pin = |world: &mut World, epoch: u32, given_out: u32| {
        let mut cmd = stage_with(world, 1, signing_key(10), epoch, now, until, &[1, 2, 3]);
        if let KeyCmd::StageCredential { seen, .. } = &mut cmd {
            *seen = EpochPin::new(e(given_out), e(1));
        }
        world.apply(&cmd, now)
    };
    let step = crate::keys::EPOCH_STEP_MAX;
    assert_eq!(
        with_pin(&mut world, step + 3, step + 2),
        no(KeyRefusal::EpochOrder),
        "too far"
    );
    assert_eq!(
        with_pin(&mut world, 7, 7),
        no(KeyRefusal::EpochOrder),
        "a number that was given out"
    );
    assert_eq!(with_pin(&mut world, 8, 7), KeyOutcome::Done);
}
