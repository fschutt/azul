//! S9F-12 and S9F-14: a voter opens its own copy and nobody else's, a copy that does not open is an error
//! with a name, and no secret key is anywhere in the registry (planning/architecture.md section 2.19
//! "Plaintext only in memory ... On disk only sealed").

use std::fs;
use std::path::PathBuf;

use azlin_regbase::KeyFault;

use super::support::*;
use crate::keys::{
    key_status, make_credential_key, open_identity, open_live, reseal_command, try_waiting_key,
    HolderError, KeyCmd, KeyError, KeyHolder, KeyOutcome, KeyTrouble, SealLabel,
};
use crate::rows::{KeyFailure, KeyKind};
use crate::store::RegistryRead;
use crate::testkit::SeededEntropy;

/// S9F-12: each voter opens the key with its own copy, and what it opens is the key the row names.
#[test]
fn s9f_12_the_holder_opens_only_its_own_blob() {
    let world = World::founded(&[1, 2, 3]);
    let row = world.row(KeyKind::Credential, 1);
    for voter in [1, 2, 3] {
        let key = world.open(voter).unwrap();
        assert_eq!(key.epoch(), e(1));
        assert_eq!(key.signer().public(), row.public);
        assert_eq!(
            key.certificate().encode().unwrap(),
            row.cert.clone().unwrap().as_bytes()
        );
    }
    assert_eq!(world.open(4).unwrap_err(), KeyError::NotAVoter);

    // Voter 2 is shown voter 3's copy, and voter 1's copy of the identity key as a credential key.
    let holder = world.vault.holder(v(2));
    let label = |kind, voter| SealLabel {
        group: GROUP,
        kind,
        epoch: e(1),
        voter: v(voter),
    };
    let foreign = &row.sealed[2].1;
    assert!(matches!(
        holder.open_own(&label(KeyKind::Credential, 2), foreign),
        Err(HolderError::NotForMe)
    ));
    let identity = world.row(KeyKind::Identity, 1).sealed[1].1.clone();
    assert!(matches!(
        holder.open_own(&label(KeyKind::Credential, 2), &identity),
        Err(HolderError::Broken)
    ));
}

/// S9F-12: a copy that is not this voter's, one that holds another key, one that is missing and a holder
/// that does not answer are four different answers. None of them is a key.
#[test]
fn s9f_12_each_way_to_have_no_key_has_its_own_name() {
    let world = World::founded(&[1, 2, 3]);
    let row = world.row(KeyKind::Credential, 1);

    // Voter 1 finds voter 2's copy in its place.
    let mut swapped = world.clone();
    let mut bad = row.clone();
    bad.sealed[0].1 = row.sealed[1].1.clone();
    swapped.force_row(bad);
    assert_eq!(
        swapped.open(1).unwrap_err(),
        KeyError::Holder(HolderError::NotForMe)
    );
    assert!(swapped.open(3).is_ok(), "voter 3 still has its own");

    // The copy opens and holds a key that is not the one of the row.
    let mut other = world.clone();
    let mut bad = row.clone();
    bad.public = identity_key(5).public().clone();
    other.force_row(bad);
    assert_eq!(
        other.open(1).unwrap_err(),
        KeyError::AnotherKey {
            kind: KeyKind::Credential,
            epoch: e(1)
        }
    );

    // Voter 1 has no copy: the status line says it before voter 1 has to lead.
    let mut missing = world.clone();
    let mut bad = row.clone();
    bad.sealed.remove(0);
    missing.force_row(bad);
    assert_eq!(
        missing.open(1).unwrap_err(),
        KeyError::NoCopy {
            kind: KeyKind::Credential,
            epoch: e(1)
        }
    );
    let faults = |voter: u64| {
        key_status(&missing.reg, GROUP, v(voter), at(0, 0), &missing.pinned())
            .unwrap()
            .faults
    };
    assert_eq!(faults(1), [KeyTrouble::NoCopyHere(KeyKind::Credential)]);
    assert!(faults(2).is_empty());
    assert!(
        faults(9).is_empty(),
        "a node that is no voter misses nothing"
    );

    // The program with the node's key does not answer.
    let mut silent = world.holder();
    silent.answers = false;
    let pinned = world.pinned();
    assert_eq!(
        open_live(&world.reg, &silent, GROUP, &pinned).unwrap_err(),
        KeyError::Holder(HolderError::Unavailable)
    );
    assert_eq!(
        open_identity(&world.reg, &silent, GROUP, &pinned).unwrap_err(),
        KeyError::Holder(HolderError::Unavailable)
    );
}

/// A holder that does not answer says nothing about the key: the leader tries again, and the key is not
/// noted as failed. A copy that does not open is the key's own failure.
#[test]
fn s9f_12_a_silent_holder_does_not_fail_the_key() {
    let mut world = World::founded(&[1, 2, 3]);
    let now = at(23, 0);
    let cmd = world.new_key(now);
    assert_eq!(world.apply(&cmd, now), KeyOutcome::Done);
    let mut silent = world.holder();
    silent.answers = false;
    let pinned = world.pinned();
    let mut ent = world.ent.clone();
    assert_eq!(
        try_waiting_key(&world.reg, &silent, GROUP, &pinned, now, &mut ent),
        Err(KeyError::Holder(HolderError::Unavailable))
    );
    let mut row = world.row(KeyKind::Credential, 2);
    row.sealed[0].1 = row.sealed[1].1.clone();
    world.force_row(row);
    assert_eq!(
        world.tried(now),
        KeyCmd::ProbeFailed {
            epoch: e(2),
            why: KeyFailure::SealOpenFailed
        }
    );
}

/// The hostile act: server 3 was removed from the cluster because somebody took it over. The registry is set back
/// to a copy whose list of voters has server 3 again. The leader makes no new key as long as that list stands:
/// the holder seals nothing to a server that the newest map does not name, and a key with one copy fewer is no
/// way out, neither for a new key nor for a further copy of the old one. When the list is right again, the new
/// key goes to servers 1 and 2 only.
#[test]
fn a_key_is_not_sealed_to_a_removed_server() {
    let mut world = World::founded(&[1, 2, 3]);
    let copy = world.clone();
    let now = at(1, 0);
    world.vault.remove(v(3));
    world.set_voters(&[1, 2]);
    world.lead(now);
    assert_eq!(world.active(), Some(e(2)), "server 3 knew key 1");

    let mut world = restored(&copy, &world);
    let refused = KeyError::Holder(HolderError::UnknownVoter);
    let made = world.vault.sealed_to().len();
    let (holder, pinned) = (world.holder(), world.pinned());
    let plan = world.plan(now).stage.expect("key 1 is too old");
    let identity = open_identity(&world.reg, &holder, GROUP, &pinned).unwrap();
    let mut ent = SeededEntropy::new(12);
    let new = make_credential_key(&world.reg, &holder, &identity, GROUP, &plan, &mut ent);
    assert_eq!(new.unwrap_err(), refused);
    let missing = (KeyKind::Identity, e(1), v(3));
    let more = reseal_command(&world.reg, &holder, GROUP, missing, &pinned, &mut ent);
    assert_eq!(more.unwrap_err(), refused);

    world.set_voters(&[1, 2]);
    world.lead(now);
    assert_eq!(world.active(), Some(e(3)));
    let since = &world.vault.sealed_to()[made..];
    assert!(!since.contains(&v(3)), "{since:?}");
}

/// The label of a sealed copy, written down by hand: a name, then group, kind, number and voter. A change
/// of it would make every copy of a running group useless.
#[test]
fn the_label_of_a_sealed_copy_is_these_bytes() {
    let label = SealLabel {
        group: azlin_regbase::MetaGroupId::new(2),
        kind: KeyKind::Credential,
        epoch: e(7),
        voter: v(9),
    };
    let mut expected = b"azlin-group-key-seal-v1\0".to_vec();
    expected.extend([0, 2, 1, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0, 9]);
    assert_eq!(label.to_bytes(), expected);
}

/// S9F-14: a whole life of keys leaves no secret in the registry: not in a row, not in what a row or an
/// error prints.
#[test]
fn s9f_14_no_secret_in_the_state() {
    let mut world = World::founded(&[1, 2, 3]);
    for day in [23, 30, 53, 60] {
        world.lead(at(day, 0));
    }
    let secrets = world.vault.secrets();
    assert!(secrets.len() >= 12, "{} copies were made", secrets.len());
    let key = world.open(1).unwrap();
    let rows = world.reg.key_epochs(GROUP).unwrap();
    let mut printed = format!("{rows:?} {key:?} {:?}", world.reg.anchors());
    for error in [
        KeyError::Holder(HolderError::Key(KeyFault::BadSecret)),
        world.open(4).unwrap_err(),
    ] {
        printed.push_str(&format!("{error:?} {error}"));
    }
    let mut stored = Vec::new();
    for row in &rows {
        stored.extend(row.public.to_bytes());
        for (_, blob) in &row.sealed {
            stored.extend_from_slice(blob.as_bytes());
        }
        if let Some(cert) = &row.cert {
            stored.extend_from_slice(cert.as_bytes());
        }
    }
    for secret in &secrets {
        // The suite has two bytes; the seeds of the two algorithms follow, 32 bytes each.
        for seed in secret[2..].chunks(32) {
            assert!(!stored.windows(32).any(|part| part == seed), "stored");
            let hex: String = seed.iter().map(|byte| format!("{byte:02x}")).collect();
            assert!(!printed.contains(&hex[..16]), "printed as hex");
            assert!(!printed.contains(&format!("{seed:?}")), "printed as a list");
        }
    }
}

/// S9F-14, the source: a secret key has one place in this module, `holder.rs`. No file asks for the bytes of
/// one, no file but `holder.rs` names the type, and none names a signature scheme: what a signature is made
/// of is azlin-crypto's to say.
#[test]
fn s9f_14_only_the_holder_file_touches_a_secret_key() {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/keys");
    let mut read = Vec::new();
    for entry in fs::read_dir(&folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ending| ending != "rs") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let text = fs::read_to_string(&path).unwrap();
        for scheme in ["ed25519", "Ed25519", "mldsa", "MlDsa", ".secret()"] {
            assert!(!text.contains(scheme), "{name} names {scheme}");
        }
        for key in ["DocumentKey", "SeedSigner"] {
            let allowed = name == "holder.rs";
            assert!(allowed || !text.contains(key), "{name} names {key}");
        }
        read.push(name);
    }
    for file in ["custody.rs", "holder.rs", "life.rs", "rotation.rs"] {
        assert!(read.iter().any(|name| name == file), "{file} was not read");
    }
}
