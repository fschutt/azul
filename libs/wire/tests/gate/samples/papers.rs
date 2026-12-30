//! The signed documents that stand in several messages. Nobody has signed them: here they are only bytes of the right form.

use std::num::NonZeroU64;

use azlin_chain::{
    Document, LastEntry, LogRecordEnd, Signed, SignedEnds, SignedTime, SpaceHead, SpaceLog,
    TeamHead, TimeAnswer,
};
use azlin_merkle::{LeafIndex, TreeSize};
use azlin_regbase::{MetaGroupId, SignerId};
use azlin_seams::{Hash48, RestoreEpoch};
use azlin_wire::{
    ids::{ObjectName, RecordNumber, RecordPlace},
    values::{CertificateBytes, Setting, ShardPlace},
    verbs::*,
};

use super::{
    account, chain, list, log, map, node, pack, place, public_key, signatures, space, time, Rows,
    NOW,
};

/// What the metadata group says, and its signature.
fn signed<T: Document>(says: T) -> Signed<T> {
    let signer = SignerId::from_bytes([0x18; 48]);
    Signed::new(says, signer, signatures().as_bytes().to_vec()).unwrap()
}

pub fn team_head() -> Signed<TeamHead> {
    signed(TeamHead {
        account: account(),
        place: place(9),
        state: Hash48::from_bytes([0x2b; 48]),
        times: Hash48::from_bytes([0x2c; 48]),
        signed: time(NOW),
    })
}

fn head_of_the_space(log: SpaceLog) -> Signed<SpaceHead> {
    signed(SpaceHead {
        account: account(),
        space: space(),
        place: place(9),
        times: Hash48::from_bytes([0x2c; 48]),
        log,
        signed: time(NOW),
    })
}

/// The files end with entry 6.
pub fn space_head() -> Signed<SpaceHead> {
    head_of_the_space(SpaceLog::At {
        entry: LastEntry {
            number: NonZeroU64::new(6).unwrap(),
            hash: Hash48::from_bytes([0x57; 48]),
        },
        restores: RestoreEpoch::new(1),
    })
}

/// There is no entry.
pub fn empty_space() -> Signed<SpaceHead> {
    head_of_the_space(SpaceLog::Never {
        restores: RestoreEpoch::new(1),
    })
}

/// The time for the last one of three who asked.
pub fn signed_time() -> TimeAnswer {
    TimeAnswer {
        time: signed(SignedTime {
            group: MetaGroupId::new(2),
            time: time(NOW),
            rows: TreeSize(3),
            root: Hash48::from_bytes([0x26; 48]),
        }),
        place: LeafIndex(2),
        path: vec![Hash48::from_bytes([0x27; 48])],
    }
}

pub fn signed_ends() -> Signed<SignedEnds> {
    signed(SignedEnds {
        account: account(),
        space: space(),
        at: time(NOW),
        ends: vec![LogRecordEnd {
            log: log(),
            end: RecordPlace {
                number: RecordNumber::new(41).unwrap(),
                running: Hash48::from_bytes([0x2c; 48]),
            },
        }],
    })
}

/// The server has the parts 0 and 5.
pub fn receipt() -> PackReceipt {
    PackReceipt {
        text: ReceiptText {
            node: node(),
            space: space(),
            name: ObjectName::Pack { id: pack().1 },
            hash: pack().0,
            parts: list(vec![
                ShardPlace::new(0).unwrap(),
                ShardPlace::new(5).unwrap(),
            ]),
            map: map(25),
            time: time(NOW),
        },
        signatures: signatures(),
        public: public_key(),
    }
}

pub fn right_proof() -> RightProof {
    RightProof {
        team: list(vec![chain::team_entry()]),
        space: list(vec![chain::space_entry()]),
        team_head: team_head(),
        space_head: Setting::Is(space_head()),
        certificate: CertificateBytes::new(vec![0xc2, 0xc3]).unwrap(),
    }
}

pub(super) fn rows(rows: &mut Rows) {
    rows.add("pack_commit", "body that a server signs", &receipt().text);
}
