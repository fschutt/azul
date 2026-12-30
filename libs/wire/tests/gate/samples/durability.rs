//! Whether objects are safe, and what keeps somebody from deleting them.

use azlin_wire::{
    ids::ObjectName,
    values::{Days, Setting, ShardCount, Told, WhyNotKnown},
    verbs::*,
};

use super::{list, logs, pack, repository, space, time, Rows, LOG, NOW};

pub(super) fn rows(rows: &mut Rows) {
    let name = ObjectName::Pack { id: pack().1 };
    let days = Days::new(30).unwrap();
    rows.ask(ObjectVerify { space: space() });
    rows.add(
        "object_verify",
        "body",
        &ObjectVerifyBody {
            names: list(vec![name.clone(), repository(LOG)]),
        },
    );
    rows.answer::<ObjectVerify>("", &ObjectVerifyAnswer {});
    rows.add(
        "object_verify",
        "body of the answer",
        &Healths {
            outcomes: list(vec![
                ObjectHealth::Whole {
                    read: Setting::Is(time(NOW)),
                    pieces: Pieces::Home {
                        may_lose: MayLose::ThreeServers,
                    },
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

    let outcomes = Outcomes {
        outcomes: list(vec![
            Ordered::Now,
            Ordered::Waits { until: time(NOW) },
            Ordered::NotThere,
            Ordered::Locked {
                held: Held::LegalHold,
            },
            Ordered::NotKnown {
                why: WhyNotKnown::Failed,
            },
            Ordered::Changed { hash: pack().0 },
            Ordered::WithoutEffect,
        ]),
    };
    rows.ask(LockSet { space: space() });
    rows.add("lock_set", "body", &logs::order());
    rows.answer::<LockSet>("", &LockSetAnswer { again: Again::Now });
    rows.add("lock_set", "body of the answer", &outcomes);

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

    rows.ask(HoldSet { space: space() });
    rows.add("hold_set", "body", &logs::order());
    rows.answer::<HoldSet>(
        "",
        &HoldSetAnswer {
            again: Again::Already,
        },
    );
    rows.add("hold_set", "body of the answer", &outcomes);
}
