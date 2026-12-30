use std::collections::{BTreeMap, BTreeSet};

use azlin_cbor::{decode, encode, Limits, Map, Value};

use super::{
    samples_test::{chunk, entry, id, index, pack, space},
    ChunkIndex, FalsePlace, Fault, NotOpened, NotRead, PackIs, ShardName, Shards,
};
use crate::ids::PackSummary;

/// The stored objects of an index.
#[derive(Clone)]
struct Stored(BTreeMap<ShardName, Vec<u8>>);

impl Shards for Stored {
    fn bytes(&self, name: ShardName) -> Result<Vec<u8>, NotRead> {
        self.0.get(&name).cloned().ok_or(NotRead::NotThere)
    }
}

/// No connection.
struct Offline;

impl Shards for Offline {
    fn bytes(&self, _: ShardName) -> Result<Vec<u8>, NotRead> {
        Err(NotRead::NotKnown)
    }
}

fn save(index: &ChunkIndex) -> Stored {
    Stored(index.save().unwrap().into_iter().collect())
}

fn open(stored: &Stored) -> Result<ChunkIndex, NotOpened> {
    ChunkIndex::open(space(7), stored)
}

/// The same head with another number in one field.
fn with_field(head: &[u8], field: u64, number: u64) -> Vec<u8> {
    let Ok(Value::Map(map)) = decode(head, &Limits::HEADER) else {
        panic!("the head is a map");
    };
    let mut fields: Vec<(Value, Value)> = map.iter().cloned().collect();
    let line = fields
        .iter_mut()
        .find(|(key, _)| *key == Value::Uint(field));
    line.expect("the field is there").1 = Value::Uint(number);
    let map = Value::Map(Map::from_entries(fields).unwrap());
    encode(&map, &Limits::HEADER).unwrap()
}

/// `packs` packs with eight chunks each. Some of the packs were taken out, and some are gone.
fn a_large_one(packs: u16) -> ChunkIndex {
    let packs: Vec<PackSummary> = (0..packs)
        .map(|number| {
            let chunks: Vec<(u16, u32)> = (0..8).map(|n| (number * 8 + n, 100)).collect();
            pack(number, 5000, &chunks)
        })
        .collect();
    let mut index = index(5, &packs);
    let none = BTreeSet::new();
    let (out, gone) = ([3, 5].map(id), [5, 9_999].map(id));
    index
        .write_entry(entry(6), &[], &out.into(), &none)
        .unwrap();
    index
        .write_entry(entry(7), &[], &none, &gone.into())
        .unwrap();
    index
}

#[test]
fn a_stored_index_is_read_as_it_was() {
    let empty = ChunkIndex::of_a_new_space(space(7));
    let small = index(1, &[pack(1, 5000, &[(1, 1000)])]);
    let forgetful = small.written_long_after(entry(900), entry(400));
    let mut with_a_false_place = a_large_one(20);
    let place = FalsePlace {
        chunk: chunk(17),
        pack: id(2),
    };
    with_a_false_place.note_false([place], entry(8));
    assert_eq!(with_a_false_place.place(&chunk(17)), None);
    for index in [
        empty,
        small,
        forgetful,
        with_a_false_place,
        a_large_one(20),
        a_large_one(2_000),
    ] {
        let stored = save(&index);
        assert_eq!(open(&stored), Ok(index));
    }
    let large = save(&a_large_one(2_000)).0;
    // 15,992 chunks in 16 objects, 1,999 packs and two that are gone in two, and the head.
    assert_eq!(large.len(), 19);
}

/// This is the danger: with an empty index a device would upload everything again and write over the good one. No
/// fault may end there, whatever object it is in.
#[test]
fn an_index_that_cannot_be_read_is_an_error_and_never_an_empty_one() {
    let index = a_large_one(300);
    let stored = save(&index);
    assert!(stored.0.len() > 4);
    assert_eq!(
        ChunkIndex::open(space(7), &Offline),
        Err(NotOpened::NotRead {
            shard: ShardName::Head,
            why: NotRead::NotKnown
        })
    );
    for (shard, bytes) in &stored.0 {
        let shard = *shard;
        let mut missing = stored.clone();
        missing.0.remove(&shard);
        let why = NotRead::NotThere;
        assert_eq!(open(&missing), Err(NotOpened::NotRead { shard, why }));

        let mut wrong: Vec<Vec<u8>> = vec![Vec::new(), vec![0; 64], b"<html>404</html>".to_vec()];
        wrong.push(bytes[..bytes.len() - 1].to_vec());
        wrong.push([bytes.as_slice(), &[0]].concat());
        wrong.push(encode(&Value::Map(Map::default()), &Limits::HEADER).unwrap());
        for position in (0..bytes.len()).step_by(bytes.len() / 40 + 1) {
            let mut flipped = bytes.clone();
            flipped[position] ^= 1;
            wrong.push(flipped);
        }
        for bytes in wrong {
            let mut damaged = stored.clone();
            damaged.0.insert(shard, bytes);
            // In the head a flipped bit can change the number of the entry, and that is signed elsewhere. All else
            // is an error.
            match open(&damaged) {
                Err(_) => {}
                Ok(read) => {
                    assert_eq!(shard, ShardName::Head);
                    assert!(read.packs().eq(index.packs()));
                }
            }
        }
    }
}

/// The objects of two entries, one of them from the older one: the storage did not have the new one yet.
#[test]
fn objects_of_two_entries_are_not_mixed() {
    let old = a_large_one(300);
    let mut new = old.clone();
    let none = BTreeSet::new();
    let more = [pack(5_000, 5000, &[(60_001, 100)])];
    let out = BTreeSet::from([id(7)]);
    new.write_entry(entry(8), &more, &out, &none).unwrap();
    let (old, new) = (save(&old).0, save(&new).0);
    assert!(old.keys().eq(new.keys()));
    let mut changed = 0;
    for (name, bytes) in &old {
        if bytes != &new[name] {
            changed += 1;
            let mut mixed = new.clone();
            mixed.insert(*name, bytes.clone());
            assert!(open(&Stored(mixed)).is_err(), "{name}");
        }
    }
    // The other objects stay as they are and are not stored again.
    assert!(changed >= 3 && changed < old.len());
}

#[test]
fn an_index_of_another_space_or_of_a_newer_program_is_refused() {
    let stored = save(&a_large_one(20));
    let other = ChunkIndex::open(space(8), &stored);
    assert_eq!(other, Err(NotOpened::OtherSpace));

    let mut newer = stored.clone();
    let bytes = with_field(&stored.0[&ShardName::Head], 1, 2);
    newer.0.insert(ShardName::Head, bytes);
    let shard = ShardName::Head;
    assert_eq!(open(&newer), Err(NotOpened::Newer { shard, form: 2 }));
}

/// Two devices that came to the same index on different ways write the same bytes. So an object that the
/// storage has already does not go up again.
#[test]
fn the_same_index_has_the_same_bytes() {
    let packs = [1, 2, 3].map(|number| pack(number, 5000, &[(number, 1000)]));
    let none = BTreeSet::new();
    let one_by_one = {
        let mut index = index(1, &packs[2..]);
        index
            .write_entry(entry(2), &packs[..1], &none, &none)
            .unwrap();
        index
            .write_entry(entry(3), &packs[1..2], &none, &none)
            .unwrap();
        index
    };
    assert_eq!(one_by_one.save(), index(3, &packs).save());
}

/// The head says that there are 16 million chunks, and there is one object with one. No memory is taken for
/// what was only claimed.
#[test]
fn a_head_that_claims_too_much_is_refused() {
    let stored = save(&index(1, &[pack(1, 5000, &[(1, 1000)])]));
    for (field, claim, refused) in [
        (6, 1 << 24, None),
        (6, u64::MAX, Some(Fault::TooMany)),
        (4, 1 << 60, Some(Fault::TooMany)),
        (5, 1 << 20, Some(Fault::TooMany)),
        (4, 2, None),
        (4, 0, None),
    ] {
        let mut claims = stored.clone();
        let bytes = with_field(&stored.0[&ShardName::Head], field, claim);
        claims.0.insert(ShardName::Head, bytes);
        let opened = open(&claims);
        match refused {
            Some(fault) => {
                let shard = ShardName::Head;
                assert_eq!(opened, Err(NotOpened::Damaged { shard, fault }));
            }
            None => assert!(opened.is_err(), "field {field}: {claim}"),
        }
    }
}

#[test]
fn a_chunk_has_the_place_that_was_written() {
    let index = open(&save(&a_large_one(20))).unwrap();
    let place = index.place(&chunk(17)).unwrap();
    assert_eq!(place.pack, id(2));
    assert_eq!(place.offset.get(), 24 + 100);
    // In pack 3, which was taken out.
    assert_eq!(index.place(&chunk(25)), None);
    assert!(matches!(index.pack(&id(5)), PackIs::Gone { at } if at == entry(6)));
    assert!(matches!(index.pack(&id(9_999)), PackIs::Gone { at } if at == entry(7)));
    assert_eq!(index.pack(&id(77)), PackIs::NotListed);
}
