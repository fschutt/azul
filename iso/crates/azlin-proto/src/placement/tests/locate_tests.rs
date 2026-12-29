//! The locate facts over the stage ladder's maps: where every group lies, how far it is spread
//! and that the spread keeps each stage's rule - the proof an operator reads on the Locate page
//! after a test upload ("six different disks, three datacenters, two shards each").

use super::locate::{locate, spread_of, ChunkWhere, ShardFound};
use super::map::Rule;
use super::vectors::{even, grid, maps};
use super::{pg_of, Placer, PG_COUNT};

fn chunk_id(i: u32) -> [u8; 16] {
    let mut id = [0u8; 16];
    id[..4].copy_from_slice(&i.to_le_bytes());
    id[15] = 0xA5;
    id
}

#[test]
fn at_stage_0_a_chunk_lies_on_six_different_disks_of_the_one_server() {
    let m = grid(1, 1, 12, Rule::ONE_SERVER, even);
    let placer = Placer::new(&m);
    for i in 0..200u32 {
        let id = chunk_id(i);
        let c = locate(&m, &placer, &id).expect("placed");
        assert_eq!(c.pg, pg_of(&id));
        assert_eq!(c.shards.len(), 6);
        assert_eq!(
            (c.spread.disks, c.spread.servers, c.spread.datacenters),
            (6, 1, 1),
            "chunk {i}: {:?}",
            c.spread
        );
        assert_eq!(c.spread.max_per_disk, 1, "one shard per disk, always");
        assert!(
            c.spread.rule_kept && c.relax == 0,
            "chunk {i}: {:?}",
            c.spread
        );
        assert!(
            c.shards.iter().all(|s| !s.disk_tag.is_empty()
                && !s.server_name.is_empty()
                && !s.dc_name.is_empty()),
            "every position names its disk, server and datacenter"
        );
        let positions: Vec<u8> = c.shards.iter().map(|s| s.pos).collect();
        assert_eq!(positions, vec![0, 1, 2, 3, 4, 5]);
    }
}

#[test]
fn every_stage_keeps_its_rule_for_all_groups_and_the_spread_says_how_far() {
    let stages = [
        (
            "one server",
            grid(1, 1, 12, Rule::ONE_SERVER, even),
            (6u8, 1u8, 1u8),
        ),
        (
            "three servers",
            grid(1, 3, 12, Rule::THREE_SERVERS, even),
            (6, 3, 1),
        ),
        (
            "three dcs, two servers each",
            grid(3, 2, 12, Rule::THREE_DCS_TWO_SERVERS, even),
            (6, 6, 3),
        ),
        (
            "three dcs, three servers each",
            grid(3, 3, 12, Rule::THREE_DCS, even),
            (6, 6, 3),
        ),
    ];
    for (name, m, (disks, servers, dcs)) in &stages {
        let placer = Placer::new(m);
        for pg in 0..PG_COUNT {
            let p = placer.place(pg).expect(name);
            let s = spread_of(&placer, &p);
            assert!(s.rule_kept, "{name}, group {pg}: {s:?}");
            assert_eq!(s.disks, *disks, "{name}, group {pg}: {s:?}");
            assert_eq!(s.servers, *servers, "{name}, group {pg}: {s:?}");
            assert_eq!(s.datacenters, *dcs, "{name}, group {pg}: {s:?}");
            assert!(
                s.max_per_dc <= m.rule().max_per_dc,
                "{name}, group {pg}: {s:?}"
            );
            assert!(
                s.max_per_server <= m.rule().max_per_server,
                "{name}, group {pg}: {s:?}"
            );
        }
    }
}

#[test]
fn with_a_datacenter_out_every_chunk_still_lies_on_six_disks_and_the_loosening_is_reported() {
    let maps = maps();
    let (_, m) = maps
        .iter()
        .find(|(n, _)| *n == "dc_three_out")
        .expect("map");
    let placer = Placer::new(m);
    for pg in (0..PG_COUNT).step_by(5) {
        let p = placer.place(pg).expect("placeable");
        let s = spread_of(&placer, &p);
        assert_eq!(s.disks, 6, "group {pg}: {s:?}");
        assert_eq!(s.datacenters, 2, "group {pg}: the third is out");
        assert_eq!(s.max_per_dc, 3, "group {pg}: three and three");
        assert!(
            !s.rule_kept,
            "group {pg}: a loosened placement never claims the rule"
        );
    }
}

#[test]
fn a_disk_used_twice_shows_in_the_spread_and_breaks_the_rule() {
    let m = grid(1, 1, 12, Rule::ONE_SERVER, even);
    let placer = Placer::new(&m);
    let mut p = placer.place(0).expect("placed");
    p.disks[1] = p.disks[0];
    let s = spread_of(&placer, &p);
    assert_eq!(s.disks, 5);
    assert_eq!(s.max_per_disk, 2);
    assert!(!s.rule_kept);
}

#[test]
fn a_chunk_is_whole_with_all_six_at_home_and_readable_with_four_held() {
    let found = |pos: u8, state: &str, at: Option<u32>| ShardFound {
        pos,
        home: Some(u32::from(pos) + 1),
        at,
        state: state.into(),
        len: at.map(|_| 1024),
        written_at: at.map(|_| crate::units::UnixSecs::new(1_760_000_000)),
    };
    let mut w = ChunkWhere {
        pg: 7,
        chunk: "00".repeat(16),
        epoch: 4,
        shards: (0..6)
            .map(|p| found(p, "ok", Some(u32::from(p) + 1)))
            .collect(),
        errors: Vec::new(),
    };
    assert!(w.whole() && w.readable());
    w.shards[2] = found(2, "substitute", Some(42));
    assert!(!w.whole(), "a substitute is not home");
    assert!(w.readable());
    w.shards[3] = found(3, "missing", None);
    w.shards[4] = found(4, "unreachable", None);
    assert!(w.readable(), "four held: still readable");
    w.shards[5] = found(5, "missing", None);
    assert!(!w.readable(), "three held: lost until repaired");
}

#[test]
fn losing_what_the_stage_promises_to_survive_leaves_four_shards_of_every_chunk() {
    // stage 0: any two disks; stage 1: any one server; stage 1': any one datacenter
    let one = grid(1, 1, 12, Rule::ONE_SERVER, even);
    let placer = Placer::new(&one);
    for pg in (0..PG_COUNT).step_by(97) {
        let p = placer.place(pg).expect("placed");
        for a in 0..6 {
            for b in (a + 1)..6 {
                let left = p
                    .disks
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != a && *i != b)
                    .count();
                assert!(left >= 4, "group {pg}: disks {a} and {b} dead leave {left}");
            }
        }
    }
    let three = grid(1, 3, 12, Rule::THREE_SERVERS, even);
    let placer = Placer::new(&three);
    for pg in (0..PG_COUNT).step_by(97) {
        let p = placer.place(pg).expect("placed");
        for s in three.servers.iter().map(|s| s.id) {
            let left = p
                .disks
                .iter()
                .filter(|d| three.disk(**d).map(|k| k.server) != Some(s))
                .count();
            assert!(
                left >= 4,
                "group {pg}: server {s} lost leaves {left} shards"
            );
        }
    }
    let dcs = grid(3, 2, 12, Rule::THREE_DCS_TWO_SERVERS, even);
    let placer = Placer::new(&dcs);
    for pg in (0..PG_COUNT).step_by(97) {
        let p = placer.place(pg).expect("placed");
        for dc in dcs.dcs.iter().map(|d| d.id) {
            let left = p
                .disks
                .iter()
                .filter(|d| dcs.dc_of_disk(**d) != Some(dc))
                .count();
            assert!(
                left >= 4,
                "group {pg}: datacenter {dc} lost leaves {left} shards"
            );
        }
    }
}
