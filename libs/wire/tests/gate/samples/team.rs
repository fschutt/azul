//! What an account has paid for, and who belongs to it.

use azlin_wire::{ids::EntitlementNumber, values::Setting, verbs::*};

use super::{group, key, member, space, time, Rows, NOW};

pub(super) fn rows(rows: &mut Rows) {
    rows.ask(EntitlementPut {});
    rows.answer::<EntitlementPut>(
        "",
        &EntitlementPutAnswer {
            outcome: EntitlementTaken::Older {
                newest: EntitlementNumber::new(15).unwrap(),
            },
        },
    );

    rows.ask(AuditConfig {});
    rows.answer::<AuditConfig>(
        "",
        &AuditConfigAnswer {
            level: AuditLevel::AccessFull,
            place: Setting::Is(AuditPlace {
                space: space(),
                key: key(),
            }),
        },
    );

    rows.ask(IsMember {
        member: member(),
        group: group(),
    });
    rows.answer::<IsMember>(
        "",
        &IsMemberAnswer {
            membership: Membership::Yes {
                until: Setting::Is(time(NOW)),
            },
        },
    );
}
