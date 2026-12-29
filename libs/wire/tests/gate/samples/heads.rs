//! The older heads of a space, a restore, and how long it keeps what was deleted.

use azlin_seams::RestoreEpoch;
use azlin_wire::{ids::HeadNumber, values::*, verbs::*};

use super::{device, head_hash, list, signatures, space, time, Rows, NOW};

fn order() -> RestoreOrder {
    RestoreOrder {
        space: space(),
        to: time(NOW - 86_400),
        head: Expected::Head {
            number: HeadNumber::new(6).unwrap(),
            hash: head_hash(),
        },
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

    rows.add("restore_as_of", "order", &order());
    rows.ask(RestoreAsOf {
        order: order(),
        signatures: signatures(),
    });
    rows.answer::<RestoreAsOf>(
        "",
        &RestoreAsOfAnswer {
            outcome: Restored::Now {
                number: number(7),
                hash: head_hash(),
                from: number(4),
                restores: RestoreEpoch::new(2),
                time: time(NOW),
            },
        },
    );
    rows.answer::<RestoreAsOf>(
        " when it is too long ago",
        &RestoreAsOfAnswer {
            outcome: Restored::TooLongAgo {
                oldest: time(NOW - 60),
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
