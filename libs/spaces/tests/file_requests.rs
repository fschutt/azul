//! Who can make a file request, or change one, at a moment that is over.
//!
//! A request is an entry of the member list and has no paper of its own. Eve managed the space until Monday. With a paper she could write on
//! Friday "this request is of last Thursday", and on Thursday she was a manager. In the list the order decides.

mod common;

use std::num::NonZeroU32;

use azlin_regbase::SealPublic;
use azlin_seams::{AccountKind, ByteCount};
use azlin_spaces::{
    FileRequest, HistoryMode, SpaceKind, SpaceOp, SpaceOpName, SpaceRefusal, SpaceRole,
};
use azul_crypto::registry::SUITE_STRONG_1024;
use common::*;

/// Anna owns the space, and Eve managed it for a while.
const ANNA: u8 = 1;
const EVE: u8 = 5;

const DAY: u64 = 86_400;

/// A request whose files only the holder of this key can open.
fn inbox(n: u8, whose: u8) -> FileRequest {
    let key = SealPublic::new(SUITE_STRONG_1024, vec![whose; 1_665]);
    FileRequest {
        request: request(n),
        key: key.expect("the length of the suite"),
        writer: None,
        expires: None,
        most_files: FileRequest::START_FILES,
        most_bytes: FileRequest::START_SIZE,
    }
}

/// RED when an entry counts that somebody signed while she was a manager and kept back until she was none, or one that she signs now for back then.
#[test]
fn a_former_manager_makes_no_request_of_last_week() {
    let mut w = World::created(AccountKind::Team, SpaceKind::Shared, HistoryMode::Full);
    w.do_by(ANNA, grant_op(m(EVE), SpaceRole::Manager));
    w.do_by(ANNA, SpaceOp::RequestSet(inbox(1, ANNA)));

    // Thursday. Eve signs three entries, and nobody would refuse one of them now. She sends none.
    let more_files = FileRequest {
        most_files: NonZeroU32::new(100_000).expect("not 0"),
        most_bytes: ByteCount::gib(1_000),
        ..inbox(1, ANNA)
    };
    let orders = [
        SpaceOp::RequestSet(inbox(2, EVE)),
        SpaceOp::RequestSet(more_files),
        SpaceOp::RequestEnd {
            request: request(1),
        },
    ];
    let of_thursday = orders.clone().map(|op| w.build(device(EVE), op, &[]));
    for entry in &of_thursday {
        assert!(w.admit_entry(entry).is_ok(), "{:?}", entry.text.op);
    }

    // Monday, and then Friday.
    w.clock += 4 * DAY;
    w.do_by(ANNA, revoke_op(m(EVE)));
    w.clock += 4 * DAY;
    let before = w.state.state_hash();
    for entry in &of_thursday {
        let refused = refusal_of(w.admit_entry(entry));
        assert!(matches!(refused, SpaceRefusal::Chain(_)), "{refused:?}");
    }
    // She signs them anew for the place where the list is now.
    for op in orders {
        let order = match op {
            SpaceOp::RequestEnd { .. } => SpaceOpName::RequestEnd,
            _ => SpaceOpName::RequestSet,
        };
        let refused = w.refused_by(EVE, op);
        assert_eq!(refused, SpaceRefusal::NotAManager { op: order });
    }
    assert_eq!(w.state.state_hash(), before);
    assert_eq!(w.state.requests().count(), 1);
}
