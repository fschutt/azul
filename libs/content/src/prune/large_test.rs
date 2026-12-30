//! A space with a million chunks in an account that is full.
//!
//! Most of the packs are made up: the index names them, and nobody ever reads them. The few that a cleaning reads have
//! real bytes.

use std::collections::{BTreeMap, BTreeSet};

use azlin_keys::UnixTime;

use super::*;
use crate::{
    dedup::Trusted,
    ids::{ChunkId, PackClass, PackEntry, PackId, PackName, PackSummary},
    index::{
        samples_test::{entry, seal_key, space, Proof, Sealer, Stored},
        ChunkIndex, EntryAt, PackIs, PackState,
    },
    pack::{pack_id, PackGeometry},
    units::{ChunkLen, PackLen, PackOffset},
};

/// 4,096 packs of 256 KiB with 256 chunks each.
const PACKS: u32 = 4_096;
const CHUNKS: u32 = 256;
const SIZES: PackGeometry = PackGeometry {
    target: PackLen::new(256 * 1024),
    hard_max: PackLen::new(320 * 1024),
    pad_step: PackLen::new(8 * 1024),
    max_chunks: CHUNKS,
};

/// Besides them 12 packs with 60 chunks each. Files need five of the chunks.
const LITTLE: u32 = 12;

/// No file needs the first 300 packs any more, later.
const EMPTIED: u32 = 300;

fn chunk(number: u32) -> ChunkId {
    let mut id = [0x11; 16];
    // An odd factor gives another id for each number, and the first bits are evenly divided.
    id[..4].copy_from_slice(&number.wrapping_mul(0x9e37_79b1).to_be_bytes());
    ChunkId::from_bytes(id)
}

fn name(number: u32) -> PackName {
    let mut hash = [0x22; 32];
    hash[..4].copy_from_slice(&number.wrapping_mul(0x9e37_79b1).to_be_bytes());
    PackName::from_bytes(hash)
}

fn made_up(number: u32) -> PackSummary {
    let line = |n: u32| PackEntry {
        id: chunk(number * CHUNKS + n),
        offset: PackOffset::new(24 + n * 1_000),
        length: ChunkLen::new(1_000).unwrap(),
    };
    let name = name(number);
    PackSummary {
        id: pack_id(&name),
        name,
        len: SIZES.target,
        class: PackClass::Content,
        entries: (0..CHUNKS).map(line).collect(),
    }
}

/// 4,000 bytes that differ for each number.
fn piece(number: u32) -> Vec<u8> {
    let text = format!("piece {number} ");
    text.bytes().cycle().take(4_000).collect()
}

/// An account that takes one small pack more, and not a byte beyond that.
struct Full {
    /// The length of each pack.
    packs: BTreeMap<PackId, u64>,
    bytes: BTreeMap<PackId, Vec<u8>>,
    objects: Stored,
    used: u64,
    most: u64,
    entries: usize,
    /// How much was stored after the last deletion.
    last: u64,
    sealer: Sealer,
}

impl Full {
    /// The account is so full that one small pack fits, as soon as so many bytes are deleted.
    fn is_full_after(&mut self, deleted: u64) {
        self.most = self.used - deleted + u64::from(SIZES.target.get());
        self.last = self.used;
    }

    fn cleaning(&self, index: ChunkIndex, live: LiveChunks) -> Cleaning {
        let place = Place {
            judge: Judge::Storage,
            now: UnixTime::from_secs(1_800_000_000),
            held: BTreeSet::new(),
            trusted: &Trusted::new(space(7)),
            listed: Vec::new(),
            takes: Takes::Plan {
                used: self.used,
                most: self.most,
                beyond: 0,
            },
        };
        let rules = Rules {
            geometry: SIZES,
            ..Rules::default()
        };
        let keys = SealKeys::new(seal_key(3), [seal_key(2)]);
        Cleaning::start(index, live, rules, keys, place).unwrap()
    }

    /// Does the next step. After each entry and its deletions there is more room than before.
    fn does(&mut self, cleaning: &mut Cleaning) -> Did {
        let proof;
        let mut did = Did::Other;
        let answer = match cleaning.step() {
            Step::Publish { at, objects, .. } => {
                let then = self.used + objects.room();
                assert!(then <= self.most, "entry {at} does not fit");
                for (name, bytes) in &objects.write {
                    let old = self.objects.0.get(name).map_or(0, Vec::len);
                    self.used = self.used + bytes.len() as u64 - old as u64;
                }
                for name in &objects.gone {
                    self.used -= self.objects.0[name].len() as u64;
                }
                self.objects.take(objects);
                // The text of the entry, with its signature.
                self.used += 1_000;
                self.entries += 1;
                did = Did::Entry(objects.write.len());
                Answer::Publish(Published::Yes)
            }
            Step::Read(info) => Answer::Read(Ok(self.bytes[&info.id()].clone())),
            Step::Store(pack) => {
                let len = u64::from(pack.len().get());
                assert!(self.used + len <= self.most, "a pack does not fit");
                self.used += len;
                self.packs.insert(pack.id(), len);
                self.bytes.insert(pack.id(), pack.bytes().to_vec());
                proof = Proof {
                    space: space(7),
                    pack: pack.id(),
                };
                Answer::Store(StoreAnswer::Safe(&proof))
            }
            Step::Delete(names) => {
                let mut became = Vec::new();
                for name in names {
                    match self.packs.remove(&pack_id(name)) {
                        Some(len) => {
                            self.used -= len;
                            became.push(Became::Gone);
                        }
                        None => became.push(Became::NotThere),
                    }
                }
                assert!(self.used < self.last, "it takes more than it gives");
                self.last = self.used;
                Answer::Delete(Deleted::Each(became))
            }
            Step::Done(report) => return Did::All(report.ended),
        };
        cleaning.give(answer, &mut self.sealer.ent).unwrap();
        did
    }

    /// The newest index, as another device reads it. Every file has its content in a pack that is there.
    fn is_whole(&self, live: &LiveChunks) -> ChunkIndex {
        let index = ChunkIndex::open(space(7), &self.objects).unwrap();
        assert!(index.without_place(live).is_empty());
        for (info, state) in index.packs() {
            if state == PackState::Live {
                assert!(self.packs.contains_key(&info.id()));
            }
        }
        index
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Did {
    /// An entry with so many objects.
    Entry(usize),
    Other,
    All(Ended),
}

/// There is only room for one small pack more, and the index is more than 150 times as long. First twelve packs with
/// little in them are put together, a few at a time. The cleaning is interrupted between two entries. Then a person
/// removes files, others fill the account again, and another device goes on.
#[test]
fn a_full_account_with_a_space_of_a_million_chunks_gets_room_again() {
    let mut full = Full {
        packs: BTreeMap::new(),
        bytes: BTreeMap::new(),
        objects: Stored::default(),
        used: 0,
        most: 0,
        entries: 0,
        last: 0,
        sealer: Sealer::new(space(7)),
    };
    full.sealer.geometry = SIZES;
    let mut packs: Vec<PackSummary> = (0..PACKS).map(made_up).collect();
    let mut needed: Vec<ChunkId> = (0..PACKS * CHUNKS).map(chunk).collect();
    let mut little = BTreeSet::new();
    for number in 0..LITTLE {
        let contents: Vec<Vec<u8>> = (0..60).map(|n| piece(number * 100 + n)).collect();
        let pack = full.sealer.pack(2, &contents);
        needed.extend(contents[..5].iter().map(|content| full.sealer.id(content)));
        little.insert(pack.id());
        full.bytes.insert(pack.id(), pack.bytes().to_vec());
        packs.push(pack.summary());
    }
    for pack in &packs {
        full.packs.insert(pack.id, u64::from(pack.len.get()));
    }
    let none = BTreeSet::new();
    let mut index = ChunkIndex::of_a_new_space(space(7));
    index.write_entry(entry(5), &packs, &none, &none).unwrap();
    index.divide();
    drop(packs);
    let first = index.for_entry().unwrap();
    full.objects.take(first.objects());
    let all = first.objects().write.len();
    assert!(all > 8_000);
    let of_objects: usize = full.objects.0.values().map(Vec::len).sum();
    full.used = full.packs.values().sum::<u64>() + of_objects as u64;
    full.is_full_after(0);
    assert!(of_objects as u64 > 150 * u64::from(SIZES.target.get()));

    // The first cleaning.
    let live = LiveChunks::made_of(space(7), entry(5), needed.iter().copied());
    let mut cleaning = full.cleaning(first.is_head(), live.clone());
    while full.entries < 2 {
        match full.does(&mut cleaning) {
            Did::Entry(objects) => assert!(objects < 100, "{objects} of {all}"),
            Did::Other => {}
            Did::All(ended) => panic!("{ended:?} after {} entries", full.entries),
        }
    }
    drop(cleaning);
    let index = full.is_whole(&live);
    drop(live);
    assert_eq!(index.at(), Some(entry(7)));
    let is_there = |index: &ChunkIndex, pack: &&PackId| matches!(index.pack(pack), PackIs::Live(_));
    let left = little.iter().filter(|pack| is_there(&index, pack)).count();
    assert!(left > 0 && left < 11, "{left} of 12 are left for later");

    // The second one, after entry 8 has removed files.
    let is_old = |(pack, _): &(&PackId, &u64)| !is_there(&index, pack);
    let old: u64 = full.packs.iter().filter(is_old).map(|(_, len)| *len).sum();
    assert!(old > 0, "the first cleaning has not deleted its last packs");
    full.is_full_after(old);
    let kept = needed.split_off((EMPTIED * CHUNKS) as usize);
    let live = LiveChunks::made_of(space(7), entry(8), kept);
    let mut cleaning = full.cleaning(index, live.clone());
    let before = full.entries;
    let mut first = None;
    loop {
        match full.does(&mut cleaning) {
            Did::Entry(objects) => {
                first.get_or_insert(objects);
            }
            Did::Other => {}
            Did::All(ended) => {
                assert_eq!(ended, Ended::Clean);
                break;
            }
        }
    }
    assert!(first.is_some_and(|objects| objects < 100));
    assert!(full.entries - before >= 4, "{}", full.entries - before);
    assert!(
        full.used < full.last,
        "the last entry makes the index shorter"
    );
    let index = full.is_whole(&live);
    assert_eq!(index.at(), EntryAt::new(8 + (full.entries - before) as u64));
    for pack in (0..EMPTIED)
        .map(|number| pack_id(&name(number)))
        .chain(little)
    {
        assert!(!full.packs.contains_key(&pack));
        assert!(!matches!(index.pack(&pack), PackIs::Live(_)));
    }
    let gives = u64::from(EMPTIED * SIZES.target.get());
    assert!(full.used + gives < full.most);
    // The storage has the packs in use and no others.
    let live_packs = index.packs().filter(|(_, state)| *state == PackState::Live);
    assert_eq!(live_packs.count(), full.packs.len());
}
