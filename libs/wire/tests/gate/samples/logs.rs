//! The logs inside a space.

use azlin_seams::{Epoch, Hash48};
use azlin_wire::{ids::RecordNumber, values::*, verbs::*};

use super::{chain, list, log, papers, passkey, signatures, space, time, Rows, NOW};

/// A message of somebody.
fn record() -> Record {
    Record {
        text: RecordBytes::new(vec![0x34, 0x35]).unwrap(),
        signatures: signatures(),
        passkeys: list(vec![]),
    }
}

/// An order that a person has said yes to: to delete objects, to lock them.
pub fn order() -> Record {
    Record {
        passkeys: list(vec![passkey()]),
        ..record()
    }
}

pub(super) fn rows(rows: &mut Rows) {
    let number = |number| RecordNumber::new(number).unwrap();
    rows.ask(LogAppend {
        space: space(),
        log: log(),
        kind: LogEntryKind::Message,
    });
    rows.add("log_append", "body", &record());
    rows.answer::<LogAppend>(
        "",
        &LogAppendAnswer {
            number: number(41),
            time: time(NOW),
            running: Hash48::from_bytes([0x2c; 48]),
            again: Again::Now,
        },
    );

    rows.ask(LogGet {
        space: space(),
        what: LogWanted::Records {
            of: RecordsOf::Named { log: log() },
            from: number(41),
            most: RecordCount::new(256).unwrap(),
        },
    });
    rows.ask_too(
        " for the ends of all logs",
        LogGet {
            space: space(),
            what: LogWanted::SignedEnds {
                key_epoch: Epoch::new(3).unwrap(),
            },
        },
    );
    rows.ask_too(
        " for the places of the guests",
        LogGet {
            space: space(),
            what: LogWanted::GuestsOfKey {
                key_epoch: Epoch::new(3).unwrap(),
            },
        },
    );
    rows.answer::<LogGet>(
        "",
        &LogGetAnswer {
            page: LogPage::Records { rest: Rest::End },
        },
    );
    rows.answer::<LogGet>(
        " when they lie in packs",
        &LogGetAnswer {
            page: LogPage::InPacks {
                through: number(40),
            },
        },
    );
    rows.add(
        "log_get",
        "body of the answer",
        &Records {
            records: list(vec![
                LoggedRecord {
                    number: number(41),
                    time: time(NOW),
                    record: record(),
                    without_effect: Setting::Unset,
                },
                LoggedRecord {
                    number: number(42),
                    time: time(NOW),
                    record: order(),
                    without_effect: Setting::Is(time(NOW)),
                },
            ]),
        },
    );
    rows.add("log_get", "body with the ends", &papers::signed_ends());
    rows.add("log_get", "body with the guests", &chain::guest_places());
}
