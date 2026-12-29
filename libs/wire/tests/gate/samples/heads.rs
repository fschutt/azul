//! The older heads of a space, a restore, and how long it keeps what was deleted.

use azlin_seams::{Hash48, RestoreEpoch};
use azlin_wire::{
    ids::{HeadNumber, TreeHash},
    values::*,
    verbs::*,
};

use super::{device, head_hash, list, signatures, space, time, Rows, NOW};

/// The record that sets the log of a space back to its entry 4. It is the only row, so it is the root itself and needs no proof.
pub fn set_back() -> SignedRestore {
    SignedRestore {
        number: RestoreEpoch::new(2),
        time: time(NOW),
        rows: TreeRows::new(1).unwrap(),
        root: TreeHash::from_bytes([0x50; 48]),
        signed: list(vec![RestoreSigned {
            key: Hash48::from_bytes([0x58; 48]),
            signatures: signatures(),
        }]),
        shown: list(vec![RestoredRow {
            row: Survived::SpaceLog {
                space: space(),
                number: HeadNumber::new(4).unwrap(),
                hash: Hash48::from_bytes([0x57; 48]),
            },
            place: TreePlace::new(0).unwrap(),
            path: list(vec![]),
        }]),
    }
}

pub(super) fn rows(rows: &mut Rows) {
    let number = |number| HeadNumber::new(number).unwrap();
    rows.ask(HeadHistory {
        space: space(),
        from: number(2),
        most: HeadCount::new(50).unwrap(),
    });
    rows.answer::<HeadHistory>(
        "",
        &HeadHistoryAnswer {
            kept: KeptHeads::From {
                oldest: number(4),
                newest: number(6),
            },
            rest: Rest::End,
        },
    );
    rows.add(
        "head_history",
        "body of the answer",
        &Heads {
            heads: list(vec![
                PastHead {
                    number: number(4),
                    time: time(NOW - 60),
                    writer: Writer::Device { device: device() },
                    restores: RestoreEpoch::ZERO,
                    locked: Setting::Is(time(NOW + 60)),
                    restored: Setting::Unset,
                    value: HeadBytes::new(vec![0xd0, 0xd1]).unwrap(),
                },
                PastHead {
                    number: number(6),
                    time: time(NOW),
                    writer: Writer::Operator,
                    restores: RestoreEpoch::new(1),
                    locked: Setting::Unset,
                    restored: Setting::Is(number(4)),
                    value: HeadBytes::new(vec![0xd0, 0xd1]).unwrap(),
                },
            ]),
        },
    );

    rows.ask(RestoreAsOf {
        space: space(),
        what: Restoring::SetBack {
            now: number(6),
            hash: head_hash(),
            from: number(4),
        },
    });
    rows.add("restore_as_of", "body", &set_back());
    rows.answer::<RestoreAsOf>(
        "",
        &RestoreAsOfAnswer {
            outcome: Restored::SetBack {
                number: number(7),
                hash: head_hash(),
                time: time(NOW),
            },
        },
    );

    rows.ask(RetentionSet {
        space: space(),
        keep: Retention::Days365,
    });
    rows.answer::<RetentionSet>(
        "",
        &RetentionSetAnswer {
            outcome: RetentionNow::NotInThePlan {
                longest: Retention::Days60,
            },
        },
    );
}
