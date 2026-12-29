//! File requests.

use azlin_wire::{ids::DropId, values::*, verbs::*};

use super::{list, pack, request, space, time, Rows, NOW};

pub(super) fn rows(rows: &mut Rows) {
    let drop = DropId::from_bytes([0x1e; 16]);
    let length = ObjectLength::new(300).unwrap();
    rows.ask(RequestCreate {
        space: space(),
        request: request(),
        key: SealKey::new(vec![0x3c, 0x3d]).unwrap(),
        writer: Setting::Is(PublicKey::new(vec![0xb0]).unwrap()),
        expires: Setting::Is(time(NOW)),
        most_files: Setting::Is(CountLimit::new(100).unwrap()),
        most_bytes: Setting::Unset,
    });
    rows.answer::<RequestCreate>(
        "",
        &RequestCreateAnswer {
            outcome: RequestMade::PolicyForbids {
                rule: RequestRule::Expires,
            },
        },
    );

    rows.ask(RequestUpload {
        request: request(),
        drop,
        length,
        hash: pack().0,
    });
    rows.answer::<RequestUpload>(
        "",
        &RequestUploadAnswer {
            outcome: Dropped::TooManyFiles,
        },
    );

    rows.ask(RequestRevoke { request: request() });
    rows.answer::<RequestRevoke>(
        "",
        &RequestRevokeAnswer {
            outcome: RequestEnded::Now,
        },
    );

    rows.ask(InboxList {
        of: InboxOf::Space { space: space() },
        after: AfterDrop::Drop {
            request: request(),
            drop,
        },
        most: Count::new(1000).unwrap(),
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
                time: time(NOW),
            }]),
        },
    );
}
