//! File requests.

use azlin_wire::{ids::DropId, values::*, verbs::*};

use super::{chain, list, pack, papers, request, signatures, space, time, Rows, NOW};

pub(super) fn rows(rows: &mut Rows) {
    let drop = DropId::from_bytes([0x1e; 16]);
    let length = ObjectLength::new(300).unwrap();
    chain::adding(
        rows,
        RequestCreate { space: space() },
        &chain::space_change(),
    );

    rows.ask(RequestUpload {
        request: request(),
        drop,
        length,
        hash: pack().0,
        sender: Setting::Is(signatures()),
        first: Setting::Unset,
    });
    rows.ask_too(
        " with a later piece",
        RequestUpload {
            request: request(),
            drop: DropId::from_bytes([0x2f; 16]),
            length,
            hash: pack().0,
            sender: Setting::Unset,
            first: Setting::Is(drop),
        },
    );
    rows.answer::<RequestUpload>(
        "",
        &RequestUploadAnswer {
            outcome: Dropped::Now {
                pieces: Pieces::Home {
                    may_lose: MayLose::TwoServers,
                },
            },
        },
    );
    rows.answer::<RequestUpload>(
        " when it is refused",
        &RequestUploadAnswer {
            outcome: Dropped::TooManyFiles,
        },
    );
    rows.answer::<RequestUpload>(
        " when a device has taken it out",
        &RequestUploadAnswer {
            outcome: Dropped::TakenOut,
        },
    );
    rows.add(
        "request_upload",
        "body of the answer",
        &DropReceipts {
            receipts: list(vec![papers::receipt()]),
        },
    );
    rows.add(
        "request_upload",
        "body of the answer to a stranger",
        &DropReceipts {
            receipts: list(vec![]),
        },
    );

    chain::adding(
        rows,
        RequestRevoke { space: space() },
        &chain::space_change(),
    );

    rows.ask(InboxList {
        of: InboxOf::Space { space: space() },
        after: AfterDrop::Drop {
            request: request(),
            drop,
        },
        most: InboxCount::new(256).unwrap(),
    });
    rows.answer::<InboxList>("", &InboxListAnswer { rest: Rest::End });
    rows.add(
        "inbox_list",
        "body of the answer",
        &Inbox {
            files: list(vec![InboxFile {
                request: request(),
                drop,
                space: space(),
                length,
                hash: pack().0,
                time: time(NOW),
                sender: Setting::Is(signatures()),
                first: Setting::Unset,
            }]),
        },
    );
}
