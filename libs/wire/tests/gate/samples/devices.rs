//! The devices of a person.

use azlin_regbase::{written::group, Written};
use azlin_seams::RestoreEpoch;
use azlin_wire::{
    ids::{ChipPublic, DeskSalt, HardwareSignature, PeerAddress, PeerId},
    values::*,
    verbs::*,
};

use super::{
    account, chain, device, list, member, restore, signature_set, signatures, space, time, Rows,
    NOW,
};

/// Where a device can be reached for the next ten minutes.
pub fn address() -> PeerAddress {
    let fields = [
        device().to_value(),
        PeerId::from_bytes([0x1c; 32]).to_value(),
        time(NOW + 600).to_value(),
        signature_set().to_value(),
    ];
    PeerAddress::from_value(&group(fields)).expect("an address")
}

pub(super) fn rows(rows: &mut Rows) {
    rows.ask(DeviceEnrollBegin {
        account: account(),
        member: member(),
        device: device(),
    });
    rows.add(
        "device_enroll_begin",
        "body",
        &Enrollment {
            keys: DeviceKeys::new(vec![0x38, 0x39]).unwrap(),
            chip: Setting::Is(ChipKey::P256 {
                chip: Chip::Tpm,
                public: ChipPublic::from_bytes([4; 65]),
            }),
            label: Setting::Is(SealedLabel::new(vec![0x3a]).unwrap()),
            way: EnrollWay::Admins,
            evidence: list(vec![Evidence {
                kind: EvidenceKind::SignOn,
                bytes: EvidenceBytes::new(vec![0x3b]).unwrap(),
            }]),
        },
    );
    rows.answer::<DeviceEnrollBegin>(
        "",
        &DeviceEnrollBeginAnswer {
            state: Enrolled::Held { until: time(NOW) },
        },
    );

    rows.ask(DeviceRemove {});
    rows.add(
        "device_remove",
        "body",
        &TeamChange {
            entries: list(vec![chain::team_entry()]),
            keys: list(vec![]),
            note: Setting::Unset,
        },
    );
    rows.answer::<DeviceRemove>("", &chain::added());

    rows.ask(MemberAssert {});
    rows.answer::<MemberAssert>("", &MemberAssertAnswer { until: time(NOW) });

    rows.ask(PushRegister {
        reach: Reach::Peer { address: address() },
    });
    rows.answer::<PushRegister>("", &PushRegisterAnswer {});
    ordering(rows);
    restored(rows);
}

/// What the operator says to one server.
fn ordering(rows: &mut Rows) {
    rows.ask(NodeOrder {
        desk: OrderDesk::Machine,
        what: OrderAsk::CarryOut {
            order: OrderLength::new(4000).unwrap(),
            file: OrderFileLength::new(0).unwrap(),
        },
    });
    rows.ask_too(
        " who it is",
        NodeOrder {
            desk: OrderDesk::Store,
            what: OrderAsk::WhoAreYou,
        },
    );
    let salt = DeskSalt::from_bytes([0x19; 32]);
    rows.answer::<NodeOrder>(
        "",
        &NodeOrderAnswer {
            salt,
            says: DeskSays::Answer,
        },
    );
    rows.answer::<NodeOrder>(
        " who it is",
        &NodeOrderAnswer {
            salt,
            says: DeskSays::Salt,
        },
    );
}

/// The record of a restore, for a member and for somebody without an account.
fn restored(rows: &mut Rows) {
    rows.ask(RestoreGet {
        number: Setting::Is(RestoreEpoch::new(1)),
        of: WhoseRow::Own,
    });
    rows.ask_too(
        " for the newest one",
        RestoreGet {
            number: Setting::Unset,
            of: WhoseRow::Own,
        },
    );
    rows.ask_too(
        " for the account of a guest",
        RestoreGet {
            number: Setting::Is(RestoreEpoch::new(1)),
            of: WhoseRow::InSpace {
                space: space(),
                account: account(),
            },
        },
    );
    let found = RestoreFound::Here;
    rows.answer::<RestoreGet>("", &RestoreGetAnswer { found });
    let found = RestoreFound::NotThere;
    rows.answer::<RestoreGet>(" when there was none", &RestoreGetAnswer { found });
    let shown = restore().shown.into_vec().into_iter().take(1).collect();
    let record = SignedRestore {
        shown: list(shown),
        ..restore()
    };
    rows.add("restore_get", "body of the answer", &record);
    let record = SignedRestore {
        shown: list(vec![]),
        ..record
    };
    rows.add("restore_get", "body of the answer to a stranger", &record);
}
