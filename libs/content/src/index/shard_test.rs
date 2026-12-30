use std::collections::{BTreeMap, BTreeSet};

use super::shard::{Cut, ShardName};
use crate::ids::ChunkId;

fn id(first: u16) -> ChunkId {
    let mut id = [0x33; 16];
    id[..2].copy_from_slice(&first.to_be_bytes());
    ChunkId::from_bytes(id)
}

/// Every id belongs into one object and no other, with any number of objects.
#[test]
fn every_chunk_has_one_object() {
    for objects in [1, 2, 3, 4, 5, 100, 128, 129, 5_000, 65_535, 65_536] {
        let cut = Cut::new(objects).unwrap();
        let names: BTreeSet<ShardName> = cut.chunks().collect();
        assert_eq!(names.len() as u64, objects);
        for first in (0..=u16::MAX).step_by(257) {
            let name = cut.of_chunk(&id(first));
            assert!(names.contains(&name), "{objects}: {name}");
            assert!(name.has_chunk(&id(first)));
            let (low, high) = name.range();
            let bytes = id(first);
            assert!(low <= *bytes.as_bytes() && *bytes.as_bytes() <= high);
        }
        if objects <= 129 {
            let ids = (0..=u16::MAX).step_by(97);
            for first in ids {
                let has = names.iter().filter(|name| name.has_chunk(&id(first)));
                assert_eq!(has.count(), 1, "{objects}: {first}");
            }
        }
    }
    assert_eq!(Cut::new(0), None);
    assert_eq!(Cut::new(65_537), None);
}

/// One object more changes one of the old ones.
#[test]
fn a_new_cut_leaves_the_other_objects_as_they_are() {
    for objects in 1..300 {
        let before: BTreeSet<ShardName> = Cut::new(objects).unwrap().packs().collect();
        let after: BTreeSet<ShardName> = Cut::new(objects + 1).unwrap().packs().collect();
        assert_eq!(before.difference(&after).count(), 1);
        assert_eq!(after.difference(&before).count(), 2);
    }
}

#[test]
fn the_number_of_objects_follows_the_lines_slowly() {
    let one = Cut::ONE;
    assert_eq!(one.for_lines(0), one);
    assert_eq!(one.for_lines(128), one);
    assert_eq!(one.for_lines(129).get(), 2);
    assert_eq!(one.for_lines(1_000_000).get(), 7_813);
    assert_eq!(one.for_lines(usize::MAX).get(), 65_536);
    // Half of the lines are gone, and it stays.
    let many = Cut::new(7_813).unwrap();
    assert_eq!(many.for_lines(500_000), many);
    // Almost all are gone. Each entry joins a few.
    assert_eq!(many.for_lines(1_000).get(), 7_813 - 64);
    assert_eq!(Cut::new(40).unwrap().for_lines(1_000).get(), 32);
}

#[test]
fn the_names_are_paths_with_short_folders() {
    let name = ShardName::Chunks {
        bits: 13,
        prefix: 0x1f05,
    };
    assert_eq!(name.to_string(), "chunks-13/03e/05");
    let name = ShardName::Packs { bits: 3, prefix: 5 };
    assert_eq!(name.to_string(), "packs-03/000/05");
    assert_eq!(ShardName::Head.to_string(), "head");
    let names: Vec<ShardName> = Cut::new(5_000).unwrap().chunks().collect();
    let texts: BTreeSet<String> = names.iter().map(ShardName::to_string).collect();
    assert_eq!(texts.len(), names.len());
    let mut in_folder: BTreeMap<ShardName, usize> = BTreeMap::new();
    for name in &names {
        *in_folder.entry(name.folder()).or_default() += 1;
    }
    assert!(in_folder.values().all(|objects| *objects <= 128));
}
