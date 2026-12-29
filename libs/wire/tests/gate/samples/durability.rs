//! Whether objects are safe, and what keeps somebody from deleting them.

use azlin_wire::{
    ids::ObjectName,
    values::{Days, Setting, ShardCount, Told, WhyNotKnown},
    verbs::*,
};

use super::{list, pack, repository, space, time, Rows, NOW};

pub(super) fn rows(rows: &mut Rows) {
    let name = ObjectName::Pack { id: pack().1 };
    let days = Days::new(30).unwrap();
    rows.ask(Verify { space: space() });
    rows.add(
        "verify",
        "body",
        &VerifyBody {
            names: list(vec![name.clone(), repository("log/a7-3f9c")]),
        },
    );
    rows.answer::<Verify>("", &VerifyAnswer {});
    rows.add(
        "verify",
        "body of the answer",
        &Healths {
            outcomes: list(vec![
                ObjectHealth::Whole {
                    read: Setting::Is(time(NOW)),
                },
                ObjectHealth::Short {
                    missing: ShardCount::new(1).unwrap(),
                    spare: ShardCount::new(1).unwrap(),
                    read: Setting::Unset,
                },
                ObjectHealth::Lost,
                ObjectHealth::NotThere,
                ObjectHealth::NotKnown {
                    why: WhyNotKnown::NoAnswer,
                },
            ]),
        },
    );

    rows.ask(LockSet {
        space: space(),
        change: LockChange::NewObjects {
            rule: LockRule::Compliance { days },
        },
    });
    rows.answer::<LockSet>("", &LockSetAnswer { time: time(NOW) });

    rows.ask(LockGet {
        space: space(),
        of: HeldThing::Object { name },
    });
    rows.answer::<LockGet>(
        "",
        &LockGetAnswer {
            lock: Told::Known(LockNow {
                rule: LockRule::Governance { days },
                until: Setting::Is(time(NOW)),
                hold: Setting::Unset,
            }),
        },
    );
    rows.answer::<LockGet>(
        " that is not known",
        &LockGetAnswer {
            lock: Told::NotKnown(WhyNotKnown::Failed),
        },
    );

    rows.ask(LegalHold {
        space: space(),
        on: HeldThing::Space,
        hold: Hold::Lift,
    });
    rows.answer::<LegalHold>(
        "",
        &LegalHoldAnswer {
            outcome: HoldChanged::Already,
        },
    );
}
