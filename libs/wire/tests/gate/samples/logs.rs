//! The logs inside a space.

use azlin_wire::{ids::RecordNumber, values::*, verbs::*};

use super::{device, list, log, signatures, space, time, Rows, NOW};

fn record() -> Record {
    Record {
        author: device(),
        sealed: RecordBytes::new(vec![0x34, 0x35]).unwrap(),
        signatures: signatures(),
    }
}

pub(super) fn rows(rows: &mut Rows) {
    let number = |number| RecordNumber::new(number).unwrap();
    rows.ask(LogAppend {
        space: space(),
        log: log(),
    });
    rows.add("log_append", "body", &record());
    rows.answer::<LogAppend>(
        "",
        &LogAppendAnswer {
            number: number(41),
            time: time(NOW),
        },
    );

    rows.ask(LogRead {
        space: space(),
        log: log(),
        from: number(41),
        most: RecordCount::new(256).unwrap(),
    });
    rows.answer::<LogRead>(
        "",
        &LogReadAnswer {
            page: LogPage::Records { rest: Rest::End },
        },
    );
    rows.answer::<LogRead>(
        " when they lie in packs",
        &LogReadAnswer {
            page: LogPage::InPacks {
                through: number(40),
            },
        },
    );
    rows.add(
        "log_read",
        "body of the answer",
        &Records {
            records: list(vec![LoggedRecord {
                number: number(41),
                time: time(NOW),
                record: record(),
            }]),
        },
    );
}
