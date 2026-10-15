//! Placed storage on the node: where the metadata group keeps its files, who votes in it, what
//! the shard RPCs accept, and how a written body becomes its commit.

use std::path::Path;

use azlin_proto::node_toml::MetaToml;
use azlin_proto::placement::map::{ClusterMap, Dc, Disk, DiskState, Rule, Server};
use azlin_proto::placement::sign::{MapKey, MapRow};
use azlin_proto::placement::{pg_of, Placer};
use azlin_proto::raft::{ChunkRef, ObjectMeta, PartMeta, RaftRequest};

use super::*;
use crate::s3d::cluster::shards::MapView;

const T0: i64 = 1_760_000_000;

fn map(servers: u32) -> ClusterMap {
    let mut m = ClusterMap::first("eu1", Rule::ONE_SERVER, T0);
    m.dcs.push(Dc {
        id: 1,
        name: "ams1".into(),
        metro: "ams".into(),
    });
    let mut disk = 0;
    for s in 1..=servers {
        m.servers.push(Server {
            id: s,
            dc: 1,
            name: format!("s{s}"),
            sign_pubkey: String::new(),
            cluster_addr: format!("10.0.0.{s}:9001"),
            public_url: String::new(),
        });
        for _ in 0..12 {
            disk += 1;
            m.disks.push(Disk {
                id: disk,
                server: s,
                tag: format!("t{disk}"),
                capacity_gb: 16_000,
                state: DiskState::In,
                weight_milli: 1000,
            });
        }
    }
    m.meta_voters = vec![1];
    m
}

#[test]
fn the_metadata_group_lives_on_the_ssd_with_its_log_mirrored_on_the_first_data_disk() {
    let meta = MetaToml {
        dir: Some("/data/azlin-meta".into()),
        mirror: None,
    };
    let p = meta_paths(&meta, Path::new("/data/azlin-data0"));
    assert_eq!(p.dir, Path::new("/data/azlin-meta/meta"));
    assert_eq!(
        p.mirror.as_deref(),
        Some(Path::new("/data/azlin-data0/meta-mirror"))
    );
    assert_eq!(
        p.indexes.as_deref(),
        Some(Path::new("/data/azlin-meta/index")),
        "the disk indexes share the SSD"
    );
}

#[test]
fn without_an_ssd_the_metadata_stays_on_the_first_data_disk_as_before() {
    let p = meta_paths(&MetaToml::default(), Path::new("/data/azlin-data0"));
    assert_eq!(p.dir, Path::new("/data/azlin-data0/meta"));
    assert_eq!(p.mirror, None);
    assert_eq!(p.indexes, None);
}

#[test]
fn a_mirror_named_in_node_toml_wins() {
    let meta = MetaToml {
        dir: Some("/data/azlin-meta".into()),
        mirror: Some("/data/azlin-data5".into()),
    };
    let p = meta_paths(&meta, Path::new("/data/azlin-data0"));
    assert_eq!(
        p.mirror.as_deref(),
        Some(Path::new("/data/azlin-data5/meta-mirror"))
    );
}

#[test]
fn the_raft_voters_are_the_maps_meta_voters_at_their_cluster_addresses() {
    let mut m = map(3);
    m.meta_voters = vec![1, 3];
    let v = map_voters(&m).expect("voters");
    let got: Vec<(u64, String)> = v.iter().map(|(id, n)| (*id, n.addr.clone())).collect();
    assert_eq!(
        got,
        vec![
            (1, "10.0.0.1:9001".to_string()),
            (3, "10.0.0.3:9001".to_string())
        ]
    );
}

#[test]
fn a_map_without_voters_or_naming_an_unknown_one_gives_none() {
    let mut m = map(1);
    m.meta_voters.clear();
    assert!(map_voters(&m).is_none(), "the block's rows decide then");
    m.meta_voters = vec![1, 9];
    assert!(
        map_voters(&m).is_none(),
        "never a voter set without an address"
    );
}

fn loaded(m: &ClusterMap) -> (tempfile::TempDir, Arc<MapCache>) {
    let dir = tempfile::tempdir().unwrap();
    let key = MapKey::generate(0);
    let row: MapRow = key.sign(m).unwrap();
    let state = Arc::new(crate::s3d::map::MapState::load(
        "eu1",
        vec![key.pin(0)],
        false,
        Some(dir.path().to_path_buf()),
    ));
    assert_eq!(state.judge(&[key.root_row(T0)], &[row], T0).took, Some(1));
    (dir, Arc::new(MapCache::new(state, None)))
}

#[test]
fn the_shard_rpcs_see_the_maps_epoch_and_hash() {
    let m = map(1);
    let (_d, cache) = loaded(&m);
    let (epoch, hash) = cache.current().expect("a map");
    assert_eq!(epoch, 1);
    assert_eq!(
        azlin_proto::hex(&hash),
        azlin_proto::placement::sign::map_hash_hex(&m)
    );
}

#[test]
fn a_disk_may_take_its_positions_home_or_a_substitute_but_not_another_positions_home() {
    let m = map(1);
    let (_d, cache) = loaded(&m);
    let id = [3u8; 16];
    let pg = pg_of(&id);
    let p = Placer::new(&m).place(pg).unwrap();
    assert!(cache.may_hold(p.disks[0], pg, 0));
    assert!(
        !cache.may_hold(p.disks[1], pg, 0),
        "position 1's home never takes position 0"
    );
    let spare = m
        .disks
        .iter()
        .map(|d| d.id)
        .find(|d| !p.disks.contains(d))
        .unwrap();
    assert!(cache.may_hold(spare, pg, 0), "a substitute");
    assert!(!cache.may_hold(99, pg, 0), "not a disk of the map");
}

#[test]
fn a_placed_write_commits_with_its_proof_and_a_block_write_puts() {
    let placed = BodyWritten {
        chunks: vec![ChunkRef::placed([1; 16], 10, [2; 32], 4)],
        md5: "m".into(),
        sha256: "s".into(),
        size: 10,
        session: Some([7; 16]),
        receipts: Vec::new(),
    };
    let meta = ObjectMeta {
        chunks: placed.chunks.clone(),
        ..Default::default()
    };
    match placed.put_request("b".into(), "k".into(), meta.clone(), None, false) {
        RaftRequest::Commit { proof, .. } => {
            assert_eq!(proof.session, [7; 16]);
            assert!(!proof.checked, "the leader sets it after its check");
        }
        other => panic!("{other:?}"),
    }
    let block = BodyWritten {
        session: None,
        ..placed
    };
    assert!(matches!(
        block.put_request("b".into(), "k".into(), meta, None, false),
        RaftRequest::Put { .. }
    ));
    let part = PartMeta {
        number: 1,
        size: 10,
        etag: "e".into(),
        chunks: Vec::new(),
        at: 0,
    };
    assert!(matches!(
        block.part_request("b".into(), "u".into(), part),
        RaftRequest::PartPut { .. }
    ));
}

#[test]
fn a_process_mode_disk_is_tagged_by_its_directory() {
    let seed = azlin_proto::keys::Seed::generate();
    let dir = Path::new("/tmp/azlin-dev/n1/azlin-data3");
    assert_eq!(
        crate::s3d::inventory::data_disk_tag(&seed, dir, true),
        Some(azlin_proto::inventory::disk_tag(
            &seed,
            "/tmp/azlin-dev/n1/azlin-data3"
        ))
    );
}
