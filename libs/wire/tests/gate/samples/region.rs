//! Copies of a space in another region.

use azlin_regbase::{LogIndex, MetaGroupEpoch, MetaGroupId, RegionId};
use azlin_wire::{
    ids::{HeadNumber, ObjectName, ObjectVersion},
    values::{Behind, HeadBytes, ObjectLength},
    verbs::*,
};

use super::{device, head_hash, list, pack, passkey, place, signatures, space, time, Rows, NOW};

pub fn order() -> PromoteOrder {
    PromoteOrder {
        space: space(),
        home: RegionId::new(1),
        to: RegionId::new(2),
        head: Expected::Never,
        by: OrderedBy::Admin { device: device() },
        team: place(9),
        time: time(NOW),
    }
}

pub(super) fn rows(rows: &mut Rows) {
    let number = HeadNumber::new(6).unwrap();
    let index = LogIndex::new(70_000);
    let (hash, id) = pack();
    rows.ask(ReplicateStream {
        home: RegionId::new(1),
        group: MetaGroupId::new(2),
        epoch: MetaGroupEpoch::new(1),
    });
    rows.answer::<ReplicateStream>("", &ReplicateStreamAnswer { has: index });
    let mut replicated =
        |what: &str, thing| rows.add("replicate_stream", what, &Replicated { index, thing });
    replicated(
        "document with an object",
        ReplicatedThing::Object {
            space: space(),
            name: ObjectName::Pack { id },
            version: ObjectVersion::FIRST,
            length: ObjectLength::new(300).unwrap(),
            hash,
            time: time(NOW),
        },
    );
    replicated(
        "document with a head",
        ReplicatedThing::Head {
            space: space(),
            number,
            hash: head_hash(),
            value: HeadBytes::new(vec![0xd0, 0xd1]).unwrap(),
        },
    );
    rows.add(
        "replicate_stream",
        "document of the answer",
        &ReplicaHas { index },
    );

    rows.ask(ReplicaStatus { space: space() });
    rows.answer::<ReplicaStatus>(
        "",
        &ReplicaStatusAnswer {
            home: RegionId::new(1),
            replicas: list(vec![
                Replica {
                    region: RegionId::new(2),
                    mode: ReplicaMode::Together,
                    state: ReplicaState::Follows {
                        head: number,
                        behind: Behind::new(0).unwrap(),
                    },
                },
                Replica {
                    region: RegionId::new(3),
                    mode: ReplicaMode::Later,
                    state: ReplicaState::Silent { since: time(NOW) },
                },
            ]),
        },
    );

    rows.ask(SpacePromote { space: space() });
    rows.add(
        "space_promote",
        "body",
        &SignedPromote {
            order: order(),
            signatures: signatures(),
            passkeys: list(vec![passkey()]),
        },
    );
    rows.add("space_promote", "body that somebody signs", &order());
    rows.answer::<SpacePromote>(
        "",
        &SpacePromoteAnswer {
            again: Again::Now,
            head: Newest::Head { number },
            time: time(NOW),
        },
    );
}
