//! The entry point of the fuzz target `index_shard` (`fuzz/fuzz_targets/index_shard.rs` includes this file by
//! path) and of the seeded run in `tests/index_fuzz.rs`.
//!
//! The objects of a stored index come from a server and were written by any member of the space. No bytes may
//! end the program, and what is accepted is written back to exactly the bytes that were read.
//!
//! Input: one byte that chooses, then the data. An even number: every object of the index has these bytes. An odd
//! one: a good index is damaged by them, four bytes each: which object, the position (two bytes), and with what
//! the byte there is changed.

use std::sync::OnceLock;

use azlin_content::{
    dedup::{OnTop, Trusted, Work},
    index::{ChunkIndex, EntryAt, NotRead, Safe, ShardName, Shards},
    pack::pack_id,
    ChunkId, ChunkLen, PackClass, PackEntry, PackId, PackLen, PackName, PackOffset, PackSummary,
};
use azlin_keys::SpaceId;

const SPACE: SpaceId = SpaceId::from_bytes([7; 16]);

struct Proof(PackId);

impl Safe for Proof {
    fn space(&self) -> SpaceId {
        SPACE
    }

    fn pack(&self) -> PackId {
        self.0
    }
}

/// Every object has the same bytes.
struct Same<'a>(&'a [u8]);

impl Shards for Same<'_> {
    fn bytes(&self, _: ShardName) -> Result<Vec<u8>, NotRead> {
        Ok(self.0.to_vec())
    }
}

struct Objects(Vec<(ShardName, Vec<u8>)>);

impl Shards for Objects {
    fn bytes(&self, name: ShardName) -> Result<Vec<u8>, NotRead> {
        let object = self.0.iter().find(|(this, _)| *this == name);
        object
            .map(|(_, bytes)| bytes.clone())
            .ok_or(NotRead::NotThere)
    }
}

/// The objects of an index with three packs of two chunks each.
fn good() -> &'static [(ShardName, Vec<u8>)] {
    static GOOD: OnceLock<Vec<(ShardName, Vec<u8>)>> = OnceLock::new();
    GOOD.get_or_init(|| {
        let empty = ChunkIndex::of_a_new_space(SPACE);
        let mut trusted = Trusted::new(SPACE);
        let mut work = Work::new(&empty);
        for number in [1u8, 90, 200] {
            let name = PackName::from_bytes([number; 32]);
            let line = |n: u8, offset| PackEntry {
                id: ChunkId::from_bytes([number + n; 16]),
                offset: PackOffset::new(offset),
                length: ChunkLen::new(500).expect("a length"),
            };
            let pack = PackSummary {
                id: pack_id(&name),
                name,
                len: PackLen::new(2_000),
                class: PackClass::Content,
                entries: vec![line(0, 24), line(1, 524)],
            };
            let proof = Proof(pack.id);
            work.stored(&mut trusted, pack, &proof)
                .expect("a pack of this space");
        }
        let at = EntryAt::new(5).expect("a number");
        match work.on_top_of(&empty, &trusted, at) {
            Ok(OnTop::Ready { index, .. }) => index.save().expect("a small index"),
            other => panic!("the sample is wrong: {other:?}"),
        }
    })
}

/// Reads the objects, and writes back what was accepted.
fn read(objects: &dyn Shards) {
    let Ok(index) = ChunkIndex::open(SPACE, objects) else {
        return;
    };
    for (name, bytes) in index.save().expect("it was read from bytes") {
        assert_eq!(objects.bytes(name), Ok(bytes), "{name}");
    }
}

/// The objects of a stored index.
pub fn index_shard(data: &[u8]) {
    let Some((choice, data)) = data.split_first() else {
        return;
    };
    if choice % 2 == 0 {
        return read(&Same(data));
    }
    let mut objects = good().to_vec();
    for change in data.chunks_exact(4) {
        let which = usize::from(change[0]) % objects.len();
        let bytes = &mut objects[which].1;
        let position = usize::from(u16::from_be_bytes([change[1], change[2]])) % bytes.len();
        bytes[position] ^= change[3];
    }
    read(&Objects(objects));
}
