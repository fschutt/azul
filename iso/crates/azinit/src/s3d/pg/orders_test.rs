use azlin_proto::pghealth::{ShardSeen, ShardState};

use super::*;
use crate::s3d::pg::tests::{chunk, put_on, Stage0};

/// `azctl locate --disk` lists a disk over every placement group: the digests go to the
/// store in parts it takes, not all 16,384 groups in one request it refuses.
#[tokio::test]
async fn a_disk_s_shards_are_listed_over_every_group() {
    let s = Stage0::new();
    let c = chunk(3);
    put_on(&s, &c, 0, 4, &c.shards[0]).await;
    let b = PgDiskRequest {
        disk: 4,
        limit: None,
        after_pg: None,
        after_chunk: None,
        after_pos: None,
    };
    let v = on_disk(&s.members(), &s.map, &b).await.unwrap();
    assert_eq!(v.total_shards, 1);
    assert_eq!(
        v.entries.first().map(|e| e.chunk.clone()),
        Some(azlin_proto::hex(&c.id))
    );
}

/// One shard of a disk's listing, in the listing's sort order: group, chunk (hex), position.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    pg: u32,
    chunk: String,
    pos: u8,
}

impl azlin_proto::page::Keyed for Row {
    type Key = (u32, String, u8);
    fn key(&self) -> Self::Key {
        (self.pg, self.chunk.clone(), self.pos)
    }
}

/// REVIEW28 B6-9 (ARCH28 RF30 4e, page conformance): the disk listing paged by group only. A group
/// with more shards on the disk than the page restarted from its first shard on every call, so
/// `--after-pg N` repeated the same entries for ever and `azctl locate disk` could not list past
/// the first group of a full disk, whatever `--limit`. The answer carries the last shard's chunk
/// and position when the page ends inside a group; pages of EVERY size from 1 to one past the
/// list add up to the whole list, each shard once, in order. The disk has five chunks of one
/// group (one with a second position too) beside two groups of one shard each. RED by reasoning:
/// on the old code a page that ends inside the five-chunk group is continued from the group's
/// first shard, and the pager does not end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn b6_9_every_page_size_lists_a_disks_shards_once_each_even_inside_one_group() {
    use azlin_proto::page::{assert_pages_cover, Cursor, Page};
    use std::cell::RefCell;
    use std::collections::HashMap;
    let s = Stage0::new();
    let disk = 7;
    let base = chunk(100);
    let mut group: Vec<_> = vec![chunk(100)];
    for n in 101..105 {
        group.push(crate::s3d::pg::tests::Chunk {
            pg: base.pg,
            ..chunk(n)
        });
    }
    let (other, third) = (chunk(200), chunk(300));
    assert!(other.pg != base.pg && third.pg != base.pg && other.pg != third.pg);
    for c in group.iter().chain([&other, &third]) {
        put_on(&s, c, 0, disk, &c.shards[0]).await;
    }
    put_on(&s, &group[1], 3, disk, &group[1].shards[3]).await;
    let members = s.members();
    let map = s.map.clone();
    let handle = tokio::runtime::Handle::current();
    let ask = |b: PgDiskRequest| -> PgDiskList {
        let read = on_disk(&members, &map, &b);
        tokio::task::block_in_place(|| handle.block_on(read)).unwrap()
    };
    let rows = |l: &PgDiskList| -> Vec<Row> {
        l.entries
            .iter()
            .map(|e| Row {
                pg: e.pg,
                chunk: e.chunk.clone(),
                pos: e.pos,
            })
            .collect()
    };
    let whole = ask(PgDiskRequest {
        disk,
        limit: Some(2000),
        after_pg: None,
        after_chunk: None,
        after_pos: None,
    });
    assert!(!whole.more);
    let all = rows(&whole);
    assert_eq!(all.len(), 8, "{all:?}");
    // the tokens the node handed back, by page size and the last shard of the page
    type Token = (Option<u32>, Option<String>, Option<u8>);
    let tokens: RefCell<HashMap<(usize, (u32, String, u8)), Token>> = RefCell::new(HashMap::new());
    let lister = |after: Option<Cursor<(u32, String, u8)>>, size: usize| {
        let (after_pg, after_chunk, after_pos) = match &after {
            None => (None, None, None),
            Some(c) => tokens.borrow()[&(size, c.key().clone())].clone(),
        };
        let list = ask(PgDiskRequest {
            disk,
            limit: Some(u32::try_from(size).unwrap()),
            after_pg,
            after_chunk,
            after_pos,
        });
        let items = rows(&list);
        let next = match (list.more, items.last()) {
            (true, Some(last)) => {
                let token = (list.next_pg, list.next_chunk.clone(), list.next_pos);
                tokens.borrow_mut().insert((size, last.key_of()), token);
                Some(Cursor::after(last))
            }
            _ => None,
        };
        Page { items, next }
    };
    assert_pages_cover(lister, &all).unwrap_or_else(|e| panic!("{e}"));
}

impl Row {
    fn key_of(&self) -> (u32, String, u8) {
        azlin_proto::page::Keyed::key(self)
    }
}

/// A cursor that names a chunk without the rest is a bad request, not a listing from the start.
#[tokio::test]
async fn b6_9_a_half_a_cursor_is_refused() {
    let s = Stage0::new();
    for (chunk, pos, pg) in [
        (Some("00".repeat(16)), None, Some(1)),
        (None, Some(2), Some(1)),
        (Some("00".repeat(16)), Some(2), None),
        (Some("not hex".to_string()), Some(2), Some(1)),
    ] {
        let b = PgDiskRequest {
            disk: 4,
            limit: None,
            after_pg: pg,
            after_chunk: chunk,
            after_pos: pos,
        };
        let refused = on_disk(&s.members(), &s.map, &b).await;
        assert!(matches!(refused, Err(StoreNo::Wrong { .. })), "{b:?}");
    }
}

fn checked(pg: u32, good: u8) -> ChunkCheck {
    let state = |pos| {
        if pos < good {
            ShardState::Ok
        } else {
            ShardState::Missing
        }
    };
    let shard = |pos| ShardSeen {
        pos,
        disk: Some(u32::from(pos)),
        state: state(pos),
    };
    ChunkCheck {
        pg,
        chunk: "00".repeat(16),
        shards: (0..6).map(shard).collect(),
        parity_ok: Some(true),
        chunk_hash_ok: Some(true),
        catalog_ok: Some(true),
        receipts_ok: Some(true),
        fixed: Vec::new(),
    }
}

/// `azctl check --deep` over many groups reads thousands of chunks, and their list is longer than an answer may be. The chunk with a fault is in the
/// answer all the same, and every other one is counted.
#[test]
fn a_long_check_leaves_out_what_is_fine_and_never_a_fault() {
    let mut chunks: Vec<_> = (0..200).map(|pg| checked(pg, 6)).collect();
    chunks.insert(150, checked(777, 3));
    let long = serde_json::to_vec(&chunks[0]).unwrap().len() + 1;
    let mut errors = Vec::new();
    let (fits, also_fine) = that_fit(chunks, 10 * long, &mut errors);
    assert_eq!(fits.first().map(|chunk| chunk.pg), Some(777));
    assert!((9..=11).contains(&fits.len()), "{}", fits.len());
    assert_eq!(fits.len() as u64 + also_fine, 201);
    assert!(errors.is_empty(), "{errors:?}");
}

/// So many faults that not even they fit. The answer says that it is not the whole list.
#[test]
fn a_check_with_too_many_faults_says_that_some_are_missing() {
    let chunks: Vec<_> = (0..20).map(|pg| checked(pg, 3)).collect();
    let long = serde_json::to_vec(&chunks[0]).unwrap().len() + 1;
    let mut errors = Vec::new();
    let (fits, also_fine) = that_fit(chunks, 5 * long + 60, &mut errors);
    assert_eq!(also_fine, 0);
    let left_out = 20 - fits.len();
    assert_eq!(errors.len(), 1);
    assert!(errors[0].starts_with(&left_out.to_string()), "{errors:?}");
}
