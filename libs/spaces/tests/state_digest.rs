//! The state hash of a space is a digest that names its version: SHA-384 today, and the BLAKE3 hash
//! of every earlier state hash stays readable as version 1 (planning/architecture.md section 5.9 "a
//! replay of the chain is the state the node holds"; crypto audit 2026-12-09, CRYPTO-37).

mod common;

use azlin_seams::{AccountKind, Digest, HashVersion};
use azlin_spaces::{HistoryMode, SpaceKind, SpaceRole, SpaceState, STATE_HASH_DOMAIN};
use azul_crypto::kdf::blake3_derive_key;
use common::*;

/// A field as the state hash frames it: its length (`u64`, little-endian), then its bytes.
fn frame(bytes: &[u8]) -> Vec<u8> {
    let mut out = (bytes.len() as u64).to_le_bytes().to_vec();
    out.extend_from_slice(bytes);
    out
}

/// The fields of the state of a space that has no entry, written by hand in the order of the layout:
/// the space, the account, "no core", five empty collections, no rekey due, not archived, no head,
/// the restore epoch 0 and no entries.
fn fresh_layout() -> Vec<u8> {
    let zero = 0u64.to_le_bytes();
    let mut out = Vec::new();
    out.extend(frame(&[1; 16]));
    out.extend(frame(&[1; 16]));
    out.extend(frame(&[0]));
    for _ in 0..5 {
        out.extend(frame(&zero));
    }
    out.extend(frame(&[0]));
    out.extend(frame(&[0]));
    out.extend(frame(&[0]));
    out.extend(frame(&zero));
    out.extend(frame(&zero));
    out
}

fn created() -> World {
    World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full)
}

#[test]
fn the_state_hash_is_a_digest_of_the_current_version() {
    let w = created();
    let hash = w.state.state_hash();
    assert_eq!(hash.version(), HashVersion::CURRENT);
    assert_eq!(hash.version(), HashVersion::V2);
    assert_eq!(hash.as_bytes().len(), 48);
    assert_eq!(hash.to_string().len(), 96);
    assert_eq!(hash, w.state.state_digest(HashVersion::CURRENT));
    // The text and the binary form read back.
    assert_eq!(hash.to_string().parse::<Digest>(), Ok(hash));
    assert_eq!(
        Digest::from_versioned_bytes(&hash.to_versioned_bytes()),
        Ok(hash)
    );
}

#[test]
fn a_state_without_entries_has_the_known_digest_of_each_version() {
    let state = SpaceState::new(space(1), account(1));
    let layout = fresh_layout();
    assert_eq!(layout.len(), 196, "the layout of the empty state");

    // Version 2: SHA-384 over the prefix, the domain and the layout. Made with Python's hashlib.
    assert_eq!(
        state.state_digest(HashVersion::V2).to_string(),
        "40aae4ac7add3a527f8c390520eadd266999782b9e8a381ca559a84f431356dfbb64fa72a1e503b4f6126f079fc461e6"
    );
    assert_eq!(state.state_hash(), state.state_digest(HashVersion::V2));

    // Version 1: the BLAKE3 derive-key hash of the same layout, as every state hash was before.
    let old = state.state_digest(HashVersion::V1);
    assert_eq!(old.version(), HashVersion::V1);
    assert_eq!(
        old.as_bytes(),
        blake3_derive_key(STATE_HASH_DOMAIN, &layout).as_slice()
    );
    assert_eq!(
        old.as_hash32().map(|h| h.to_string()),
        Some(old.to_string())
    );
}

#[test]
fn both_versions_follow_the_state_and_the_old_one_stays_32_bytes() {
    let mut w = created();
    let (v1, v2) = (
        w.state.state_digest(HashVersion::V1),
        w.state.state_digest(HashVersion::V2),
    );
    assert_eq!(v1.as_bytes().len(), 32);
    assert_eq!(v2.as_bytes().len(), 48);
    assert_ne!(
        v1.as_bytes(),
        &v2.as_bytes()[..32],
        "two hashes, not one cut short"
    );
    w.do_by(1, grant_op(m(7), SpaceRole::Viewer));
    assert_ne!(
        w.state.state_digest(HashVersion::V1),
        v1,
        "version 1 sees the grant"
    );
    assert_ne!(
        w.state.state_digest(HashVersion::V2),
        v2,
        "version 2 sees the grant"
    );
    // The same state gives the same digest of either version, however often it is asked.
    assert_eq!(
        w.state.state_digest(HashVersion::V1),
        w.state.state_digest(HashVersion::V1)
    );
    assert_eq!(w.state.state_hash(), w.state.state_hash());
}
