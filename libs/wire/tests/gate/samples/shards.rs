//! Objects by their shards.

use azlin_wire::{
    ids::{MapEpoch, ObjectName, ObjectVersion, ShardHash, StripeId},
    values::{ReadBytes, ReadLength, SessionToken, ShardPlace, StripeLength},
    verbs::*,
};

use super::{list, node, pack, space, Rows};

fn shard() -> Shard {
    Shard {
        stripe: StripeId::from_bytes([0x19; 16]),
        place: ShardPlace::new(5).unwrap(),
        length: StripeLength::new(1_048_576).unwrap(),
        hash: ShardHash::from_bytes([0x1a; 32]),
        stripe_length: StripeLength::new(4_194_304).unwrap(),
        stripe_hash: ShardHash::from_bytes([0x1b; 32]),
    }
}

pub(super) fn rows(rows: &mut Rows) {
    let token = || SessionToken::new(vec![0x36, 0x37]).unwrap();
    let map = MapEpoch::new(25).unwrap();
    rows.ask(ShardPut {
        token: token(),
        map,
        shard: shard(),
    });
    rows.answer::<ShardPut>(
        "",
        &ShardPutAnswer {
            kept: ShardKept::Stored,
        },
    );

    rows.ask(ShardForward {
        token: token(),
        map,
        shard: shard(),
        parity: list(vec![node()]),
    });
    rows.answer::<ShardForward>(
        "",
        &ShardForwardAnswer {
            kept: ShardKept::Full,
        },
    );

    let (hash, id) = pack();
    rows.ask(ObjectLocate {
        space: space(),
        object: ObjectName::Pack { id },
        from: ReadBytes::new(0).unwrap(),
        much: HowMuch::ToTheEnd,
    });
    rows.answer::<ObjectLocate>(
        "",
        &ObjectLocateAnswer {
            whole: ReadLength::new(300).unwrap(),
            hash,
            version: ObjectVersion::FIRST,
            stripes: azlin_wire::values::Rows::new(1).unwrap(),
        },
    );
    rows.add(
        "object_locate",
        "document of the answer",
        &Stripe {
            id: StripeId::from_bytes([0x19; 16]),
            length: StripeLength::new(300).unwrap(),
            hash: ShardHash::from_bytes([0x1b; 32]),
            shards: list(vec![ShardAt {
                place: ShardPlace::new(0).unwrap(),
                node: node(),
            }]),
        },
    );
}
