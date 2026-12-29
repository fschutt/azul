//! The state hash of a space is SHA-384 over one written layout of all its fields
//! (planning/architecture.md section 5.9 "a replay of the chain is the state the node holds").

mod common;

use azlin_seams::{hash48, AccountKind, Hash48};
use azlin_spaces::{HistoryMode, SpaceKind, SpaceRole, SpaceState, STATE_HASH_DOMAIN};
use common::*;

#[test]
fn a_state_without_entries_has_the_known_hash() {
    let state = SpaceState::new(space(1), account(1));
    // Its fields, written by hand in the order of the layout: the space, the account, "no core", six
    // empty collections, no rekey due, not archived, no head, the restore epoch 0 and no entries.
    let (id, zero, none) = ([1u8; 16], 0u64.to_le_bytes(), [0u8]);
    let fields: [&[u8]; 14] = [
        &id, &id, &none, &zero, &zero, &zero, &zero, &zero, &zero, &none, &none, &none, &zero,
        &zero,
    ];
    assert_eq!(state.state_hash(), hash48(STATE_HASH_DOMAIN, &fields));
    // Made with Python's hashlib over the same layout.
    assert_eq!(
        state.state_hash().to_string(),
        "91fea63e172cafcf251a524201d766656715e11376a43a490d830930e04f9dbf362bc3f7bfee897c52c55a00d6dd144a"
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
