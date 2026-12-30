//! The state hash of a space is SHA-384 over one written layout of all its fields
//! (planning/architecture.md section 5.9 "a replay of the chain is the state the node holds").

mod common;

use azlin_seams::{hash48, AccountId, AccountKind, Hash48};
use azlin_spaces::{HistoryMode, SpaceKind, SpaceRole, SpaceState, STATE_HASH_DOMAIN};
use common::*;

#[test]
fn a_state_without_entries_has_the_known_hash() {
    let state = SpaceState::new(space(1), AccountId::from_bytes([1; 16]));
    // Its fields, written by hand in the order of the layout: the space, the account, "no core", eleven
    // empty collections, no rekey due, not archived, no head, the restore epoch 0 and no entries.
    let (id, zero, none) = ([1u8; 16], 0u64.to_le_bytes(), [0u8]);
    let fields: [&[u8]; 19] = [
        &id, &id, &none, &zero, &zero, &zero, &zero, &zero, &zero, &zero, &zero, &zero, &zero,
        &zero, &none, &none, &none, &zero, &zero,
    ];
    assert_eq!(state.state_hash(), hash48(STATE_HASH_DOMAIN, &fields));
    // Made with Python's hashlib over the same layout.
    assert_eq!(
        state.state_hash().to_string(),
        "e0ae2fab8da329378afd0d91a3625cf854fa261cad771ae732ef9a1e77403026e68d809f2f4ffe80bbd93a698cc1df95"
    );
}

#[test]
fn the_state_hash_follows_the_state() {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    let before: Hash48 = w.state.state_hash();
    assert_eq!(w.state.state_hash(), before);
    w.do_by(1, grant_op(m(7), SpaceRole::Viewer));
    assert_ne!(w.state.state_hash(), before, "a grant is part of it");
}
