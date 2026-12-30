//! What an account has paid for, and who belongs to it.

use azlin_seams::Hash48;
use azlin_wire::{
    ids::EntitlementNumber,
    values::{Setting, TeamStateRow, TreePlace, TreeRows},
    verbs::*,
};

use super::{chain, device, group, list, member, papers, space, Rows};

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
    rows.answer::<EntitlementPut>(
        " when it never counts",
        &EntitlementPutAnswer {
            outcome: EntitlementTaken::Never {
                why: WhyNever::Erased,
            },
        },
    );

    rows.ask(MemberGet {
        space: Setting::Is(space()),
        who: WhoIs::InGroup {
            member: member(),
            group: group(),
        },
    });
    rows.ask_too(
        " about somebody of the account",
        MemberGet {
            space: Setting::Unset,
            who: WhoIs::Device { device: device() },
        },
    );
    rows.answer::<MemberGet>(
        "",
        &MemberGetAnswer {
            head: papers::team_head(),
        },
    );
    rows.add("member_get", "body of the answer", &there());
    rows.add(
        "member_get",
        "body of the answer about somebody who is not there",
        &MemberProof {
            entries: list(vec![]),
            size: TreeRows::new(5).unwrap(),
            rows: list(vec![]),
            neighbours: Setting::Is(Neighbours {
                before: Setting::Is(row(2)),
                after: Setting::Is(row(3)),
            }),
        },
    );
}

/// A row of a tree with five, whose way to the root has three steps.
pub fn row(place: u64) -> ProvenRow {
    ProvenRow {
        row: TeamStateRow::new(vec![0x2d]).unwrap(),
        place: TreePlace::new(place).unwrap(),
        path: list(vec![
            Hash48::from_bytes([0x51; 48]),
            Hash48::from_bytes([0x52; 48]),
            Hash48::from_bytes([0x53; 48]),
        ]),
    }
}

pub fn there() -> MemberProof {
    MemberProof {
        entries: list(vec![chain::team_entry()]),
        size: TreeRows::new(5).unwrap(),
        rows: list(vec![row(2)]),
        neighbours: Setting::Unset,
    }
}
