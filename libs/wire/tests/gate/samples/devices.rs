//! The devices of a person.

use azlin_regbase::Challenge;
use azlin_wire::{
    ids::{ChipPublic, HardwareSignature, PeerId},
    values::*,
    verbs::*,
};

use super::{account, device, list, member, signatures, time, Rows, NOW};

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
            way: EnrollWay::Contacts,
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

    rows.ask(DeviceEnrollFinish {
        account: account(),
        device: device(),
    });
    rows.add(
        "device_enroll_finish",
        "body",
        &EnrollmentProof {
            challenge: Challenge::from_bytes([6; 16]),
            signatures: signatures(),
            hardware: Setting::Is(Hardware::P256 {
                signature: HardwareSignature::from_bytes([7; 64]),
            }),
        },
    );
    rows.answer::<DeviceEnrollFinish>(
        "",
        &DeviceEnrollFinishAnswer {
            state: Finished::Now,
        },
    );

    rows.ask(DeviceRemove {
        device: device(),
        which: Removing::InUse,
        wipe: Wipe::Erase,
    });
    rows.answer::<DeviceRemove>(
        "",
        &DeviceRemoveAnswer {
            outcome: DeviceRemoved::Already,
        },
    );

    rows.ask(AccountLockdown {});
    rows.answer::<AccountLockdown>(
        "",
        &AccountLockdownAnswer {
            revoked: Amount::of(4),
        },
    );

    rows.ask(MemberAssert {});
    rows.answer::<MemberAssert>("", &MemberAssertAnswer { until: time(NOW) });

    rows.ask(PushRegister {
        reach: Reach::Peer {
            peer: PeerId::from_bytes([0x1c; 32]),
        },
    });
    rows.answer::<PushRegister>("", &PushRegisterAnswer {});
}
