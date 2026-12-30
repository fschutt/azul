use std::collections::BTreeSet;

use super::{
    samples_test::{chunk, entry, id, index, pack, space, Stored},
    Bill, ChunkIndex, FalsePlace, ShardName,
};
use crate::ids::{PackId, PackSummary};

/// 3,000 packs with eight chunks each, in 188 objects for the chunks and 24 for the packs.
fn a_large_one() -> ChunkIndex {
    let packs: Vec<PackSummary> = (0..3_000).map(eight).collect();
    index(5, &packs)
}

fn eight(number: u16) -> PackSummary {
    let chunks: Vec<(u16, u32)> = (0..8).map(|n| (number * 8 + n, 100)).collect();
    pack(number, 5000, &chunks)
}

fn ids(packs: impl IntoIterator<Item = u16>) -> BTreeSet<PackId> {
    packs.into_iter().map(id).collect()
}

/// Whatever an entry does, the storage has the whole index after it, although only a few objects were written.
#[test]
fn an_entry_writes_only_the_objects_that_changed() {
    let first = a_large_one().for_entry().unwrap();
    let mut stored = Stored::default();
    stored.take(first.objects());
    let all = first.objects().write.len();
    assert_eq!(all, 1 + 24 + 188);
    let mut index = first.is_head();

    let none = BTreeSet::new();
    // What each entry does, and how many objects it writes at most.
    type Change<'a> = &'a dyn Fn(&mut ChunkIndex);
    let changes: [(usize, Change<'_>); 6] = [
        // One file more: the head, one object with its pack, and eight with its chunks.
        (10, &|index| {
            let new = [eight(3_100)];
            index.write_entry(entry(6), &new, &none, &none).unwrap();
            index.divide();
        }),
        (4, &|index| {
            let out = ids([3, 4, 5]);
            index.write_entry(entry(7), &[], &out, &none).unwrap();
        }),
        (29, &|index| {
            let gone = ids([3, 4, 5, 9_000]);
            index.write_entry(entry(8), &[], &none, &gone).unwrap();
        }),
        (2, &|index| {
            let place = FalsePlace {
                chunk: chunk(80),
                pack: id(10),
            };
            assert_eq!(index.note_false([place], entry(9)), [place]);
        }),
        // 128 chunks more, so one object is cut in two.
        (147, &|index| {
            let new: Vec<PackSummary> = (3_200..3_216).map(eight).collect();
            index.write_entry(entry(10), &new, &none, &none).unwrap();
            index.divide();
        }),
        // An entry that changes no pack.
        (1, &|_| {}),
    ];
    for (most, change) in changes {
        change(&mut index);
        let next = index.for_entry().unwrap();
        let objects = next.objects();
        assert!(objects.write.len() <= most, "{}", objects.write.len());
        assert_eq!(objects.write[0].0, ShardName::Head);
        stored.take(objects);
        index = next.is_head();
        assert_eq!(ChunkIndex::open(space(7), &stored).as_ref(), Ok(&index));
        let whole = Stored(index.save().unwrap().into_iter().collect());
        assert_eq!(stored, whole);
    }
    assert_eq!(index.for_entry().unwrap().objects().write.len(), 1);
}

/// The index that was read knows what the storage has, as the one that was written.
#[test]
fn after_reading_an_index_the_next_entry_is_short_too() {
    let stored = Stored(a_large_one().save().unwrap().into_iter().collect());
    let mut read = ChunkIndex::open(space(7), &stored).unwrap();
    let none = BTreeSet::new();
    read.write_entry(entry(6), &[], &ids([3]), &none).unwrap();
    let next = read.for_entry().unwrap();
    let names: Vec<ShardName> = next.objects().write.iter().map(|(name, _)| *name).collect();
    assert!(matches!(
        names[..],
        [ShardName::Head, ShardName::Packs { .. }]
    ));
    assert!(next.objects().stays() < next.objects().room());
}

/// The bill is made before the entry, and it is never too low.
#[test]
fn an_entry_never_takes_more_than_its_bill() {
    let before = a_large_one().for_entry().unwrap().is_head();
    let none = BTreeSet::new();
    for packs in [1u16, 2, 10, 100, 900] {
        let old = 0..packs;
        let old_ids = ids(old.clone());

        let mut out = Bill::default();
        old_ids.iter().for_each(|id| out.pack(&before, id));
        let mut index = before.clone();
        index
            .write_entry(entry(u64::MAX - 1), &[], &old_ids, &none)
            .unwrap();
        let objects = index.objects().unwrap();
        assert!(objects.room() <= out.written(), "{packs} go out");
        assert!(objects.stays() <= out.stays());

        // Their chunks go into a new pack each.
        let mut moved = Bill::default();
        let mut new = Vec::new();
        for number in old.clone() {
            moved.new_pack(&before);
            moved.pack(&before, &id(number));
            let mut pack = pack(20_000 + number, 5000, &[]);
            pack.entries = eight(number).entries;
            for line in &pack.entries {
                moved.chunk(&before, &line.id);
            }
            new.push(pack);
        }
        let mut index = before.clone();
        index.write_entry(entry(6), &new, &old_ids, &none).unwrap();
        let objects = index.objects().unwrap();
        assert!(objects.room() <= moved.written(), "{packs} are copied");
        assert!(objects.stays() <= moved.stays());

        // The storage has the old ones no more.
        index.has_stored(objects);
        let mut gone = Bill::default();
        for (pack, chunks) in index.chunks_in(&old_ids) {
            gone.pack(&index, &pack);
            chunks.iter().for_each(|id| gone.chunk(&index, id));
        }
        index.write_entry(entry(7), &[], &none, &old_ids).unwrap();
        let objects = index.objects().unwrap();
        assert!(objects.room() <= gone.written(), "{packs} are gone");
        assert!(objects.stays() <= gone.stays());
    }
}

/// Many files are gone. With each new entry the index gets fewer objects, until they are as long as before.
#[test]
fn an_index_that_got_small_gets_fewer_objects() {
    let mut index = a_large_one().for_entry().unwrap().is_head();
    let mut stored = Stored(index.save().unwrap().into_iter().collect());
    let none = BTreeSet::new();
    let old = ids(0..2_990);
    index.write_entry(entry(6), &[], &old, &none).unwrap();
    index.write_entry(entry(7), &[], &none, &old).unwrap();
    for number in 0..4u16 {
        let new = [eight(3_100 + number)];
        let at = entry(8 + u64::from(number));
        index.write_entry(at, &new, &none, &none).unwrap();
        index.divide();
        let next = index.for_entry().unwrap();
        stored.take(next.objects());
        index = next.is_head();
        assert_eq!(ChunkIndex::open(space(7), &stored).as_ref(), Ok(&index));
    }
    // One object for the chunks would be enough. Four are left, so that it does not begin to cut again at once.
    let chunks = stored.0.keys().filter(|name| match name {
        ShardName::Chunks { .. } => true,
        ShardName::Head | ShardName::Packs { .. } => false,
    });
    assert_eq!(chunks.count(), 4);
}
