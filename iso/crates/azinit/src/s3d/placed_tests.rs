//! Placed storage on the node: where the metadata group keeps its files, who votes in it, what
//! the shard RPCs accept, and how a written body becomes its commit.

use std::path::{Path, PathBuf};

use azlin_proto::node_toml::MetaToml;
use azlin_proto::placement::fixture::{self, map_key, root, vouched};
use azlin_proto::placement::map::{
    ClusterMap, Dc, Disk, DiskState, Rule, Server, ServerState, VoterCount,
};
use azlin_proto::placement::names::RootId;
use azlin_proto::placement::sign::map_hash;
use azlin_proto::placement::{pg_of, Placer};
use azlin_proto::raft::{ChunkRef, ObjectMeta, PartMeta, QuotaCheck, RaftRequest};

use super::*;
use crate::s3d::cluster::shards::MapView;
use crate::s3d::map::{Current, MapState};
use crate::s3d::BuildKind;

const T0: i64 = 1_760_000_000;

fn map(servers: u32) -> ClusterMap {
    let mut m = fixture::first("eu1", Rule::ONE_SERVER, T0);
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
            cluster_addr: format!("10.0.0.{s}:9001"),
            ..fixture::server(s, 1)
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
    m.meta_eligible = vec![1];
    m
}

#[test]
fn the_metadata_group_lives_on_the_ssd_with_its_log_mirrored_on_the_first_data_disk() {
    let meta = MetaToml {
        dir: Some("/data/azlin-meta".into()),
        mirror: None,
    };
    let p = meta_paths(&meta, &[PathBuf::from("/data/azlin-data0")]).unwrap();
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
fn without_an_ssd_the_metadata_goes_on_the_first_data_disk_mirrored_on_the_second() {
    let p = meta_paths(&MetaToml::default(), &[PathBuf::from("/data/azlin-data0")]).unwrap();
    assert_eq!(p.dir, Path::new("/data/azlin-data0/meta"));
    assert_eq!(p.mirror, None, "one disk: nowhere to mirror");
    assert_eq!(p.indexes, None);
    let two = [
        PathBuf::from("/data/azlin-data0"),
        PathBuf::from("/data/azlin-data1"),
    ];
    let p = meta_paths(&MetaToml::default(), &two).unwrap();
    assert_eq!(p.dir, Path::new("/data/azlin-data0/meta"));
    assert_eq!(
        p.mirror.as_deref(),
        Some(Path::new("/data/azlin-data1/meta-mirror"))
    );
}

/// R01: the files stay on the disks that hold them, whichever mounted first. A boot without the
/// disk that held `meta/` took the next disk's empty `meta/`, and the node formed a new, empty
/// group; now the mirror is opened and the log comes back from it.
#[test]
fn the_metadata_stays_on_the_disks_that_hold_it_whichever_mounted_first() {
    let dir = tempfile::tempdir().unwrap();
    let disk = |i: u32| dir.path().join(format!("azlin-data{i}"));
    for (i, sub) in [(0, "meta"), (1, "meta-mirror")] {
        std::fs::create_dir_all(disk(i).join(sub)).unwrap();
        std::fs::write(disk(i).join(sub).join("raft.db"), b"log").unwrap();
    }
    std::fs::create_dir_all(disk(2)).unwrap();
    let all = [disk(0), disk(1), disk(2)];
    let p = meta_paths(&MetaToml::default(), &all).unwrap();
    assert_eq!(p.dir, disk(0).join("meta"));
    assert_eq!(p.mirror, Some(disk(1).join("meta-mirror")));
    // data0 did not mount: the mirror on data1 is opened, the log is rebuilt next to it
    let p = meta_paths(&MetaToml::default(), &[disk(1), disk(2)]).unwrap();
    assert_eq!(p.mirror, Some(disk(1).join("meta-mirror")));
    assert_eq!(p.dir, disk(2).join("meta"));
    // data1 did not mount: data0's log, a new mirror on data2 (rebuilt from it)
    let p = meta_paths(&MetaToml::default(), &[disk(0), disk(2)]).unwrap();
    assert_eq!(p.dir, disk(0).join("meta"));
    assert_eq!(p.mirror, Some(disk(2).join("meta-mirror")));
    // with an SSD, its mirror stays on the data disk that holds it
    let ssd = MetaToml {
        dir: Some("/data/azlin-meta".into()),
        mirror: None,
    };
    let p = meta_paths(&ssd, &[disk(0), disk(1)]).unwrap();
    assert_eq!(p.mirror, Some(disk(1).join("meta-mirror")));
}

/// X-DELTA-INTEGRITY3-12: a disk whose group files cannot be looked at (the stat of `meta/raft.db` fails)
/// is no disk without them. `exists()` read the failure as "none here": without an SSD the group was put
/// on the first data disk that is not the mirror - an empty disk - and the node started an empty group
/// there (R01, the case the function's own doc forbids; the commit of e2a5e6ea3 swept `placed.rs` for
/// `.exists()` and called the other uses tests). Now the start gets an error naming the disk, and with the
/// disks readable the group stays where it is. With an SSD the mirror's root moves the same way. RED by
/// `exists()` for `present()` in `first_holding` (the mutant): the planted failure is never made and the
/// group is put on data0.
#[test]
fn x_delta_integrity3_12_a_disk_whose_group_files_cannot_be_looked_at_is_not_a_disk_without_them() {
    use crate::util::present::fault;
    let dir = tempfile::tempdir().unwrap();
    let disk = |i: u32| dir.path().join(format!("azlin-data{i}"));
    std::fs::create_dir_all(disk(0)).unwrap();
    std::fs::create_dir_all(disk(1).join("meta")).unwrap();
    std::fs::write(disk(1).join("meta").join("raft.db"), b"log").unwrap();
    std::fs::create_dir_all(disk(1).join("meta-mirror")).unwrap();
    std::fs::write(disk(1).join("meta-mirror").join("raft.db"), b"log").unwrap();
    let all = [disk(0), disk(1)];
    // the control: both disks look fine, the group stays on the disk that holds it
    let ok = meta_paths(&MetaToml::default(), &all).unwrap();
    assert_eq!(ok.dir, disk(1).join("meta"));
    // data1's log cannot be looked at: no group is put on the empty data0
    let planted = fault::plant(&disk(1).join("meta").join("raft.db"));
    let err = meta_paths(&MetaToml::default(), &all)
        .expect_err("the group was put on the next disk for a disk that could not be looked at");
    assert!(err.to_string().contains("azlin-data1"), "{err}");
    assert!(err.to_string().contains("not known"), "{err}");
    assert_eq!(planted.fired(), 1);
    drop(planted);
    // with an SSD, the mirror's root: data1's mirror log cannot be looked at
    let ssd = MetaToml {
        dir: Some("/data/azlin-meta".into()),
        mirror: None,
    };
    let planted = fault::plant(&disk(1).join("meta-mirror").join("raft.db"));
    assert!(
        meta_paths(&ssd, &all).is_err(),
        "the mirror moved to the first disk"
    );
    assert_eq!(planted.fired(), 1);
    drop(planted);
    assert_eq!(
        meta_paths(&ssd, &all).unwrap().mirror,
        Some(disk(1).join("meta-mirror"))
    );
}

#[test]
fn a_mirror_named_in_node_toml_wins() {
    let meta = MetaToml {
        dir: Some("/data/azlin-meta".into()),
        mirror: Some("/data/azlin-data5".into()),
    };
    let p = meta_paths(&meta, &[PathBuf::from("/data/azlin-data0")]).unwrap();
    assert_eq!(
        p.mirror.as_deref(),
        Some(Path::new("/data/azlin-data5/meta-mirror"))
    );
}

/// Two servers may vote and three shall: only the two do, at their cluster addresses.
#[test]
fn the_raft_voters_are_the_servers_that_may_vote_at_their_cluster_addresses() {
    let mut m = map(3);
    m.meta_eligible = vec![1, 3];
    m.voters = VoterCount::Three;
    let v = map_group(&m).expect("voters");
    let voting = v.voting();
    let got: Vec<(u64, String)> = voting.iter().map(|(id, n)| (*id, n.addr.clone())).collect();
    assert_eq!(
        got,
        vec![
            (1, "10.0.0.1:9001".to_string()),
            (3, "10.0.0.3:9001".to_string())
        ]
    );
    let all: Vec<u64> = v.servers().keys().copied().collect();
    assert_eq!(all, [1, 2, 3], "server 2 has no vote and is in the group");
}

/// The voters of a map that names nobody: as many of its servers as it says. A server registered after
/// the first map (its own one-node block, as `server add` makes it) waits for the group's
/// leader to add it, instead of forming a metadata group of its own from its block's rows: a
/// second group would split the cluster's metadata. A map without a server leaves it to the block's rows.
#[test]
fn a_map_that_names_no_voters_takes_as_many_servers_as_it_says() {
    let voters = |servers: u32, count: VoterCount| {
        let mut m = map(servers);
        m.meta_eligible.clear();
        m.voters = count;
        map_group(&m).map(|v| v.voters().iter().copied().collect::<Vec<_>>())
    };
    assert_eq!(voters(4, VoterCount::Three), Some(vec![1, 2, 3]));
    assert_eq!(voters(3, VoterCount::One), Some(vec![1]));
    assert_eq!(voters(0, VoterCount::One), None);
}

fn loaded(m: &ClusterMap) -> (tempfile::TempDir, Arc<MapCache>) {
    let dir = tempfile::tempdir().unwrap();
    let state = judged_state(m, dir.path());
    (dir, Arc::new(MapCache::new(Arc::new(state), None)))
}

#[test]
fn the_shard_rpcs_see_the_maps_epoch_and_hash() {
    let m = map(1);
    let (_d, cache) = loaded(&m);
    let (epoch, hash) = cache.current().expect("a map");
    assert_eq!((epoch, hash), (1, map_hash(&m)));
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
        size: azlin_proto::units::ByteSize::new(10),
        session: Some([7; 16]),
        receipts: Vec::new(),
        quota: QuotaCheck::Enforce(azlin_proto::raft::StoredBytes(100)),
    };
    let meta = ObjectMeta {
        chunks: placed.chunks.clone(),
        ..Default::default()
    };
    match placed.put_request("b".into(), "k".into(), meta.clone(), None, false) {
        RaftRequest::Commit { proof, quota, .. } => {
            assert_eq!(proof.session, [7; 16]);
            assert!(!proof.checked, "the leader sets it after its check");
            assert_eq!(
                quota, placed.quota,
                "the commit carries the session's check"
            );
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
        size: azlin_proto::units::ByteSize::new(10),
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

#[test]
fn a_server_the_block_rows_do_not_know_is_dialed_at_its_map_address() {
    let m = map(3);
    assert_eq!(map_dial(&m, 3).as_deref(), Some("10.0.0.3:9001"));
    assert_eq!(map_dial(&m, 99), None);
}

#[test]
fn each_map_server_is_trusted_with_its_own_keys() {
    let mut m = map(2);
    let k = ed25519_dalek::SigningKey::from_bytes(&[4; 32]);
    m.servers[0].sign_pubkey = azlin_proto::b64(k.verifying_key().as_bytes());
    m.servers[1].sign_pubkey = "not a key".into();
    assert_eq!(
        map_keys(&m),
        vec![(1, k.verifying_key().to_bytes())],
        "a server without a usable key is not trusted"
    );
}

#[test]
fn a_disk_in_maintenance_takes_no_new_shard_and_stays_in_the_placement() {
    use azlin_proto::placement::liveness::{Liveness, Subject};
    let m = map(1);
    let (_d, cache) = loaded(&m);
    let pg = pg_of(&[3u8; 16]);
    let home = Placer::new(&m).place(pg).unwrap().disks[0];
    cache.set_overlay(
        ClusterView::committed(
            vec![(
                Subject::Disk(home),
                Liveness::Maintenance { until: i64::MAX },
            )],
            AwayMark::NEVER,
        ),
        &[],
    );
    assert!(!cache.may_hold(home, pg, 0), "no put while in maintenance");
    let v = cache.view().unwrap();
    assert!(v.skip().disks.contains(&home), "writers go around it");
    assert_eq!(
        v.check.placer().place(pg).unwrap().disks[0],
        home,
        "maintenance never moves data"
    );
}

#[test]
fn a_disk_down_with_io_errors_leaves_the_placement_at_once() {
    use azlin_proto::placement::liveness::{Liveness, Subject};
    let m = map(1);
    let (_d, cache) = loaded(&m);
    let pg = pg_of(&[3u8; 16]);
    let home = Placer::new(&m).place(pg).unwrap().disks[0];
    cache.set_overlay(
        ClusterView::committed(
            vec![(
                Subject::Disk(home),
                Liveness::Down {
                    since: crate::util::now(),
                    io_errors: true,
                },
            )],
            AwayMark::NEVER,
        ),
        &[],
    );
    let v = cache.view().unwrap();
    assert_ne!(v.check.placer().place(pg).unwrap().disks[0], home);
}

#[test]
fn the_liveness_a_server_reports_is_its_own_disks_and_the_leader_judges_the_servers() {
    use azlin_proto::placement::liveness::{Liveness, Subject};
    let m = map(3);
    // server 2 reports its disks; the leader (1) judges server 3 down for an hour
    let mine = vec![(Subject::Disk(13), Liveness::Up)];
    assert!(own_report_ok(&m, 2, &mine));
    let foreign = vec![(Subject::Disk(1), Liveness::Up)];
    assert!(
        !own_report_ok(&m, 2, &foreign),
        "a server reports only its own disks"
    );
    let judged = judge_servers(
        &m,
        1,
        &[(2, true), (3, false)],
        &BTreeMap::new(),
        &BTreeMap::new(),
        1000,
    );
    assert!(judged.contains(&(Subject::Server(2), Liveness::Up)));
    assert!(judged.contains(&(
        Subject::Server(3),
        Liveness::Down {
            since: 1000,
            io_errors: false
        }
    )));
    assert!(
        !judged.iter().any(|(s, _)| *s == Subject::Server(1)),
        "the leader does not judge itself"
    );
}

/// A server the operator removed (`server remove`, `server add --replace`) is no server of the map any
/// more, so a lost server that comes back cannot dial its peers. One whose disks are not confirmed yet
/// (none in the map) is, and so is one whose disks are all out (its only one is being replaced).
#[test]
fn a_removed_map_server_is_not_trusted_any_more() {
    let mut m = map(2);
    let key = |n: u8| {
        let k = ed25519_dalek::SigningKey::from_bytes(&[n; 32]);
        (
            azlin_proto::b64(k.verifying_key().as_bytes()),
            k.verifying_key().to_bytes(),
        )
    };
    let (k1, b1) = key(1);
    let (k2, _) = key(2);
    let (k3, b3) = key(3);
    m.servers[0].sign_pubkey = k1;
    m.servers[1].sign_pubkey = k2;
    m.servers.push(Server {
        id: 3,
        dc: 1,
        name: "s3".into(),
        sign_pubkey: k3,
        cluster_addr: "10.0.0.3:9001".into(),
        ..fixture::server(3, 1)
    });
    for d in m.disks.iter_mut().filter(|d| d.server != 3) {
        d.state = DiskState::Out;
    }
    m.servers[1].state = ServerState::Removed;
    assert_eq!(map_keys(&m), vec![(1, b1), (3, b3)]);
    let removed: Vec<u64> = (0..5).filter(|node| map_removed(&m, *node)).collect();
    assert_eq!(
        removed,
        vec![2],
        "and one that the map does not list was not removed"
    );
    m.meta_eligible.clear();
    m.voters = VoterCount::Three;
    let group = map_group(&m).unwrap();
    assert_eq!(*group.voters(), [1, 3].into(), "nobody waits for its vote");
    let all: Vec<u64> = group.servers().keys().copied().collect();
    assert_eq!(all, [1, 3], "and it is in the group no more");
    let judged = judge_servers(&m, 1, &[(3, true)], &BTreeMap::new(), &BTreeMap::new(), T0);
    assert!(
        judged.iter().all(|(who, _)| *who != Subject::Server(2)),
        "nor calls it down for ever: {judged:?}"
    );
}

/// A server without a log has nothing to hold against the old log of a removed one, whatever its disks say of an earlier group.
#[test]
fn a_node_that_knows_no_voters_gives_a_removed_server_no_vote() {
    let mut m = map(3);
    m.servers[0].state = ServerState::Removed;
    assert!(!may_vote_for(Some(&m), false, 1), "it was removed");
    assert!(may_vote_for(Some(&m), true, 1), "its log decides");
    assert!(may_vote_for(Some(&m), false, 2), "a member");
    assert!(may_vote_for(Some(&m), false, 9), "the rows speak for it");
    assert!(may_vote_for(None, false, 1), "a block store has no map");
}

/// The map gives a server disks after its placed storage opened (the free bays filled, a
/// replacement): they are opened then, matched to the local data disks by their tag, so they
/// take shards. Before, the store opened its disks once and a new disk stayed out until a
/// restart, so filling the bays moved nothing. Disks open already or taken out on purpose (a
/// compaction, a returning disk being opened) and disks the map does not place (in burn-in,
/// out) are left alone; a placed disk not mounted here is named.
#[test]
fn disks_the_map_adds_later_are_opened_and_the_rest_left_alone() {
    let mut m = map(1);
    for d in m.disks.iter_mut() {
        d.state = match d.id {
            11 => DiskState::Draining,
            12 => DiskState::BurnIn,
            _ => DiskState::In,
        };
    }
    m.disks.push(Disk {
        id: 13,
        server: 1,
        tag: "t13".into(),
        capacity_gb: 16_000,
        state: DiskState::In,
        weight_milli: 1000,
    });
    m.disks.push(Disk {
        id: 14,
        server: 1,
        tag: "t14".into(),
        capacity_gb: 16_000,
        state: DiskState::Out,
        weight_milli: 1000,
    });
    let local: Vec<(String, PathBuf)> = [1, 2, 9, 10, 11, 12, 14]
        .iter()
        .map(|i| {
            (
                format!("t{i}"),
                PathBuf::from(format!("/data/azlin-data{i}")),
            )
        })
        .collect();
    let known = |id: DiskId| id <= 9;
    let (open, unmatched) = new_disks(&m, 1, &local, &known);
    let ids: Vec<DiskId> = open.iter().map(|(id, _, _)| *id).collect();
    assert_eq!(ids, vec![10, 11]);
    assert_eq!(open[0].1, PathBuf::from("/data/azlin-data10"));
    assert_eq!(open[0].2, "t10");
    assert_eq!(unmatched, vec![13]);
}

/// A server going down for its upgrade sets its maintenance flag first (the v1 gate, from two
/// servers on), so the others count it in maintenance, not down: writes go to substitutes, no
/// rebuild starts. The leader keeps the flag while it holds, answering or not, and judges the
/// server down once it ended; the server's own report carries the flag while it holds and,
/// after its restart, no longer, which clears it.
#[test]
fn a_server_in_maintenance_is_judged_in_maintenance_until_its_flag_ends() {
    let m = map(3);
    let until = 1000 + 1800;
    let flags = BTreeMap::from([(3u32, until)]);
    let judged = judge_servers(
        &m,
        1,
        &[(2, true), (3, false)],
        &BTreeMap::from([(3u32, 1000)]),
        &flags,
        1100,
    );
    assert!(
        judged.contains(&(Subject::Server(3), Liveness::Maintenance { until })),
        "{judged:?}"
    );
    let still_up = judge_servers(
        &m,
        1,
        &[(2, true), (3, true)],
        &BTreeMap::new(),
        &flags,
        1100,
    );
    assert!(still_up.contains(&(Subject::Server(3), Liveness::Maintenance { until })));
    let ended = judge_servers(
        &m,
        1,
        &[(2, true), (3, false)],
        &BTreeMap::from([(3u32, 1000)]),
        &flags,
        until + 1,
    );
    assert!(ended.contains(&(
        Subject::Server(3),
        Liveness::Down {
            since: 1000,
            io_errors: false
        }
    )));
    assert_eq!(
        own_server(3, until, 1100),
        Some((Subject::Server(3), Liveness::Maintenance { until }))
    );
    assert_eq!(own_server(3, until, until + 1), None, "it ends by itself");
    assert_eq!(own_server(3, 0, 1100), None, "after the restart: no flag");
}

/// K4-3: the old leader (1) judged server 3 down since T0 - 4000 and the group committed it. A
/// new leader (2) used to count it down from its own first ping, so SERVER_OUT_SECS started over
/// at every leader change and the rebuild never came during a rolling upgrade. It now keeps
/// counting from the table's time, and the server is out at once.
#[test]
fn k4_3_a_new_leader_counts_a_dead_server_down_from_the_tables_time() {
    use azlin_proto::placement::liveness::{is_out, Liveness, Subject, SERVER_OUT_SECS};
    let m = map(3);
    let went = T0 - 4000;
    let committed = vec![
        (Subject::Server(1), Liveness::Up),
        (
            Subject::Server(3),
            Liveness::Down {
                since: went,
                io_errors: false,
            },
        ),
    ];
    let reach = [(1u32, true), (3u32, false)];
    // the new leader's first look: its own map is empty
    let mut down_since = BTreeMap::new();
    track_down(&mut down_since, &reach, &committed, T0);
    assert_eq!(down_since.get(&3), Some(&went), "the clock started over");
    let judged = judge_servers(&m, 2, &reach, &down_since, &BTreeMap::new(), T0);
    let three = judged
        .iter()
        .find(|(s, _)| *s == Subject::Server(3))
        .map(|(_, l)| *l)
        .expect("server 3 is judged");
    assert_eq!(
        three,
        Liveness::Down {
            since: went,
            io_errors: false
        }
    );
    assert!(T0 - went > SERVER_OUT_SECS.to_i64());
    assert!(
        is_out(Subject::Server(3), three, T0),
        "the rebuild waits again"
    );
    // a server the table holds up, or one that answers, starts from now / leaves the map
    let mut fresh = BTreeMap::new();
    track_down(&mut fresh, &[(1, false)], &committed, T0);
    assert_eq!(fresh.get(&1), Some(&T0));
    track_down(&mut fresh, &[(1, true)], &committed, T0 + 10);
    assert!(fresh.is_empty());
    // a table time ahead of this leader's clock counts from now
    let ahead = vec![(
        Subject::Server(3),
        Liveness::Down {
            since: T0 + 500,
            io_errors: false,
        },
    )];
    let mut skewed = BTreeMap::new();
    track_down(&mut skewed, &[(3, false)], &ahead, T0);
    assert_eq!(skewed.get(&3), Some(&T0));
}

fn load(root: Option<RootId>, dir: Option<&Path>) -> MapState {
    MapState::load("eu1", root, BuildKind::Release, dir.map(Path::to_path_buf))
}

/// A map state that took `m` (signed and judged), kept in `dir`.
fn judged_state(m: &ClusterMap, dir: &Path) -> MapState {
    let key = map_key(0);
    let state = load(Some(root().id()), Some(dir));
    let report = state.judge(&[vouched(&key, T0)], &[key.sign(m).unwrap()], T0);
    assert_eq!(report.took, Some(1), "{:?}", report.refused);
    state
}

/// K4-7: until the placed storage was open (up to a minute after start), every PUT was written
/// in the v1 block layout outside the PG placement, unseen by the PG check. A server takes the
/// block path only when the start decided it has no placed storage: the map names none of its
/// disks, or it never had a map.
#[test]
fn k4_7_the_block_path_is_decided_only_without_shard_disks_of_this_server() {
    let dir = tempfile::tempdir().unwrap();
    let m = map(3);
    let state = judged_state(&m, dir.path());
    assert!(
        !block_path_is_mine(Some(&state), 2),
        "the map names server 2's disks: its writes wait for the shard store"
    );
    assert!(block_path_is_mine(Some(&state), 9), "no disk of server 9");
    // a block cluster: no map at all
    let none = load(Some(root().id()), None);
    assert!(block_path_is_mine(Some(&none), 2));
    assert!(block_path_is_mine(None, 2));
    // a map whose cached copy no longer checks out: only its memory is left, nothing is decided
    let cached = dir.path().join(crate::s3d::map::MAP_FILE);
    let mut f: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&cached).unwrap()).unwrap();
    f["row"]["body"] = serde_json::Value::String("{}".into());
    std::fs::write(&cached, serde_json::to_vec(&f).unwrap()).unwrap();
    let damaged = load(Some(root().id()), Some(dir.path()));
    assert!(damaged.current().is_none() && damaged.memory().is_some());
    assert!(!block_path_is_mine(Some(&damaged), 2));
}

/// Test review 3 (P1): the map state is handed the state home's directory and names its files
/// itself; taking a map leaves only registry files there.
#[test]
fn k1_2_the_map_state_writes_only_registry_files_in_the_state_home() {
    let home = tempfile::tempdir().unwrap();
    let _state = judged_state(&map(3), home.path());
    let left = crate::s3d::state::unregistered_files(home.path());
    assert!(
        left.is_empty(),
        "files the registry does not carry: {left:?}"
    );
    assert!(
        home.path().join(crate::s3d::map::MAP_FILE).exists(),
        "the map was not written: the check saw nothing"
    );
}

/// K5-4: the leader judges the other servers with the maintenance flags of the committed liveness
/// table. When the table does not read it judges nobody that round: read as empty, the server
/// in maintenance below would be judged down (a rebuild for a reboot) and its flag overwritten.
/// The first half proves the fault fires on a real meta.db; the second drives the turn the node
/// runs (REVIEW28 B3-TS6: the old last assertion only restated what `judge_servers` does with no
/// flags, and passed whatever the turn did).
#[tokio::test]
async fn k5_4_an_unread_liveness_table_gives_the_leader_no_flags_to_judge_with() {
    use crate::s3d::meta::db::MetaDb;
    let until = 1000 + 1800;
    let mut db = MetaDb::open_memory().unwrap();
    let report = RaftRequest::Liveness {
        reporter: 3,
        at: 1000,
        entries: vec![LiveFact::from((
            Subject::Server(3),
            Liveness::Maintenance { until },
        ))],
    };
    assert_eq!(db.apply_for_test(1, &report), RaftResponse::Ok);
    let (_, flags) = leader_view(db.liveness()).expect("setup: the table reads");
    assert_eq!(
        flags,
        BTreeMap::from([(3u32, until)]),
        "setup: the flag is committed"
    );
    db.break_table_for_test("liveness");
    let read = db.liveness();
    assert!(
        read.is_failed(),
        "setup: the broken table fails (the fault fired)"
    );
    assert!(
        leader_view(read).is_err(),
        "K5-4: an unread liveness table reads as no maintenance flags"
    );
    // the turn the node runs, on a leader whose table does not read: it judges nobody, proposes
    // nothing and does not say the overlay is in
    let m = map(3);
    let mut side = FakeLiveness::new(&m, false);
    side.leader = true;
    side.unreadable = true;
    let mut turns = LivenessTurns::default();
    liveness_turn(&side, &mut turns, T0).await;
    assert!(
        side.reported.lock().unwrap().is_empty(),
        "K5-4: the leader made a report from a table it could not read"
    );
    assert!(
        side.log.lock().unwrap().is_empty(),
        "no overlay, no start-up mark and no proposal: {:?}",
        side.log.lock().unwrap()
    );
    // the same turn, once the table reads, judges the other servers and reports
    side.unreadable = false;
    liveness_turn(&side, &mut turns, T0 + 10).await;
    assert_eq!(side.reported.lock().unwrap().len(), 1);
}

/// REVIEW28 B3-5: the leader read the liveness table, then pinged every other server (up to the
/// ping timeout for one that is down), then proposed its report. A maintenance flag committed in
/// between - a server entering maintenance for its upgrade while the leader waited for a third
/// server's timeout - was not in the table the leader judged with, so the report said `Up` for it
/// and replaced the flag; the server then set `draining` and never said it again. The table is read
/// after the pings now.
#[tokio::test]
async fn b3_5_a_maintenance_flag_committed_during_the_ping_fan_out_is_kept() {
    let m = map(3);
    let mut side = FakeLiveness::new(&m, false);
    side.leader = true;
    *side.committed.lock().unwrap() = vec![
        (Subject::Server(1), Liveness::Up),
        (Subject::Server(2), Liveness::Up),
    ];
    let flag = (
        Subject::Server(2),
        Liveness::Maintenance { until: T0 + 600 },
    );
    *side.committed_meanwhile.lock().unwrap() = vec![flag];
    let mut turns = LivenessTurns::default();
    liveness_turn(&side, &mut turns, T0).await;
    let reported = side.reported.lock().unwrap().clone();
    assert_eq!(reported.len(), 1, "one report: {reported:?}");
    assert!(
        reported[0].contains(&LiveFact::from(flag)),
        "B3-5: server 2's flag, committed while the leader pinged, is kept: {:?}",
        reported[0]
    );
    assert!(
        !reported[0].contains(&LiveFact::from((Subject::Server(2), Liveness::Up))),
        "and it is not reported up: {:?}",
        reported[0]
    );
}

/// REVIEW28 B3-6: `install_overlay` returned nothing and skipped the install when the table did not
/// read, and the turn then said the overlay was in all the same: the start-up stage "liveness
/// observed" was reached with an empty overlay, the node was ready and the first placement pass took
/// every other server as up. The mark is made only for an overlay that was installed.
#[tokio::test]
async fn b3_6_the_start_up_is_told_the_overlay_is_in_only_when_it_is() {
    let m = map(3);
    let mut side = FakeLiveness::new(&m, false);
    side.unreadable = true;
    let mut turns = LivenessTurns::default();
    liveness_turn(&side, &mut turns, T0).await;
    assert!(
        !side.log.lock().unwrap().contains(&"seen"),
        "B3-6: the overlay was not installed, and the start-up was told it was: {:?}",
        side.log.lock().unwrap()
    );
    // the table reads on the next look: the overlay is in, and then the start-up is told
    side.unreadable = false;
    liveness_turn(&side, &mut turns, T0 + 10).await;
    let log = side.log.lock().unwrap().clone();
    let at = |what: &str| log.iter().position(|e| *e == what);
    assert!(
        at("overlay").is_some() && at("seen") > at("overlay"),
        "{log:?}"
    );
}

/// K2-1 (TESTREVIEW27 report 2, P4): the loop that ends an open which answered with an error
/// ([`end_session`], what `end_unknown_open` runs), over a meta.db. Under protocol 6 the first
/// abort's answer is lost and the second ends the session before its open applied: the open,
/// applying late, holds nothing. Below protocol 6 an abort that finds no session is tried again
/// and ends the late open once it applied. An abort never answered gives up after its tries.
#[tokio::test(start_paused = true)]
async fn a_failed_open_is_ended_and_its_late_apply_holds_nothing() {
    use crate::s3d::meta::db::MetaDb;
    use azlin_proto::raft::{RaftResponse, StoredBytes};
    use std::cell::{Cell, RefCell};
    let apply = |db: &RefCell<MetaDb>, index: u64, req: &RaftRequest| {
        let mut db = db.borrow_mut();
        let db: &mut MetaDb = &mut db;
        let tx = db.conn.transaction().unwrap();
        let r = MetaDb::apply_logged(&tx, index, Some(1), req, &db.checker).unwrap();
        tx.commit().unwrap();
        r
    };
    let open = RaftRequest::SessionOpen {
        bucket: "b".into(),
        session: [5; 16],
        nonce: [5; 32],
        reserved: 1_000_000,
        chunk_limit: 1,
        ttl_secs: 3600,
        at: 10,
        quota: QuotaCheck::Enforce(StoredBytes(u64::MAX)),
        replaces: None,
    };
    let under = |id: u8, inner: RaftRequest| RaftRequest::Proposed {
        id: [id; 16],
        from: 3,
        at: 10,
        inner: Box::new(inner),
    };
    // protocol 6: the first answer is lost, the second ends the session
    let db = RefCell::new(MetaDb::open_memory().unwrap());
    let calls = Cell::new(0u32);
    let propose = |req: RaftRequest| {
        calls.set(calls.get() + 1);
        let r = if calls.get() == 1 {
            Err(NodeError::Unavailable("the leader's wait ran out".into()))
        } else {
            Ok(apply(
                &db,
                10 + u64::from(calls.get()),
                &under(calls.get() as u8, req),
            ))
        };
        std::future::ready(r)
    };
    let ended = end_session([5; 16], propose, || std::future::ready(true), 6).await;
    assert!(ended, "K2-1: the session was not ended");
    assert_eq!(calls.get(), 2);
    let late = apply(&db, 20, &under(9, open.clone()));
    assert!(matches!(late, RaftResponse::Error(_)), "{late:?}");
    assert_eq!(
        db.borrow().reserved("b").unwrap(),
        0,
        "K2-1: the late open holds the drive's quota"
    );
    // below protocol 6: no session yet, then the late open applies, then the abort ends it
    let db = RefCell::new(MetaDb::open_memory().unwrap());
    let calls = Cell::new(0u32);
    let propose = |req: RaftRequest| {
        calls.set(calls.get() + 1);
        if calls.get() == 2 {
            apply(&db, 30, &open);
        }
        std::future::ready(Ok(apply(&db, 40 + u64::from(calls.get()), &req)))
    };
    let ended = end_session([5; 16], propose, || std::future::ready(false), 6).await;
    assert!(ended);
    assert_eq!(calls.get(), 2, "the second abort found the late open");
    assert_eq!(db.borrow().reserved("b").unwrap(), 0);
    // an abort never answered gives up after its tries
    let tries = Cell::new(0u32);
    let lost = |_: RaftRequest| {
        tries.set(tries.get() + 1);
        std::future::ready(Err(NodeError::Unavailable("no leader".into())))
    };
    assert!(!end_session([5; 16], lost, || std::future::ready(true), 6).await);
    assert_eq!(tries.get(), 6);
}

/// REVIEW28 B3-8: `write_body` ended the session after ANY error of its open, including "no majority:
/// no leader" and the leader's refusals, where nothing was logged: every refusal during an election
/// spawned a task of up to six retries for a session that never opened, and each landed an abort, an
/// orphan row and a request row once a leader was back. Only an open whose answer was lost
/// (MaybeApplied) is ended; through the function `write_body` calls, with a proposer that fails.
#[tokio::test]
async fn b3_8_a_refused_open_ends_no_session() {
    use std::cell::RefCell;
    let ended: RefCell<Vec<[u8; 16]>> = RefCell::new(Vec::new());
    for (error, ends) in [
        (
            NodeError::Unavailable("no majority: no leader".into()),
            false,
        ),
        (
            NodeError::Unavailable("an entry over its limit".into()),
            false,
        ),
        (NodeError::Internal("a full metadata disk".into()), false),
        (NodeError::TooLarge, false),
        (NodeError::QuotaExceeded, false),
        (
            NodeError::MaybeApplied("the leader did not answer".into()),
            true,
        ),
    ] {
        ended.borrow_mut().clear();
        let text = error.to_string();
        let r = open_session(std::future::ready(Err(error)), [7; 16], |s| {
            ended.borrow_mut().push(s)
        })
        .await;
        assert!(r.is_err(), "{text}");
        assert_eq!(
            ended.borrow().len(),
            usize::from(ends),
            "{text}: a refused open ended a session that never opened"
        );
    }
    // an open that went through ends nothing, and a quota refusal is the quota's answer
    ended.borrow_mut().clear();
    let ok = open_session(std::future::ready(Ok(RaftResponse::Ok)), [7; 16], |s| {
        ended.borrow_mut().push(s)
    })
    .await;
    assert!(ok.is_ok() && ended.borrow().is_empty());
    let full = open_session(
        std::future::ready(Ok(RaftResponse::QuotaExceeded)),
        [7; 16],
        |_| panic!("a refused quota ends nothing"),
    )
    .await;
    assert!(matches!(full, Err(NodeError::QuotaExceeded)));
}

/// REVIEW28 B3-8: the background endings are bounded: the 65th waits for none, it is left to expire
/// with its session; one that finished frees its place.
#[test]
fn b3_8_open_ends_are_bounded() {
    let ends = OpenEnds::new(OPEN_ENDS_MAX);
    let held: Vec<_> = (0..OPEN_ENDS_MAX)
        .map(|n| {
            ends.try_start()
                .unwrap_or_else(|| panic!("ending {n} has a place"))
        })
        .collect();
    assert!(ends.try_start().is_none(), "the {}th", OPEN_ENDS_MAX + 1);
    drop(held);
    assert!(
        ends.try_start().is_some(),
        "a finished ending frees its place"
    );
}

/// K4-7 through write_body's own first step (test review 4): before the start decided the placed
/// storage, a write is refused with 503 (`Unavailable`) and goes nowhere; once decided without
/// placed storage it takes the block path.
#[test]
fn k4_7_a_write_before_the_placed_decision_is_refused_and_writes_nothing() {
    let start = crate::s3d::startup::Startup::default();
    let refused = write_route(&start, None);
    assert!(
        matches!(refused, Err(NodeError::Unavailable(_))),
        "a write before the decision went somewhere"
    );
    start.placed_decided();
    assert!(
        matches!(write_route(&start, None), Ok(None)),
        "the block path once decided"
    );
}

/// DURABLE27 round 2: a server whose map names its data disks while none of them mounts serves no
/// shard and refuses every write; it said so once as a `shard_disk` line, which pages nobody.
/// Through the placed loop's own report: the `disks_missing` event (the watcher pages it, a day per
/// report) names the tags and the outage, is said again every 12 hours while it lasts (and at
/// once when it comes back after another problem), never more often; any other failure stays a
/// `shard_disk` error.
#[test]
fn round2_a_map_whose_disks_none_mount_here_is_the_paged_disks_missing_event() {
    let none = NotOpened::NoneMounted(vec!["t1".into(), "t2".into()]);
    let mut said = Said::default();
    crate::util::logging::tap();
    said.report(&none, 1_000);
    said.report(&none, 1_000 + 3_600);
    said.report(
        &NotOpened::Failed("the open's thread: gone".into()),
        1_000 + 3_700,
    );
    said.report(&none, 1_000 + 3_800);
    said.report(&none, 1_000 + 3_800 + NONE_MOUNTED_AGAIN_SECS - 1);
    said.report(&none, 1_000 + 3_800 + NONE_MOUNTED_AGAIN_SECS);
    let ev = crate::util::logging::tapped();
    let kinds: Vec<&str> = ev.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "disks_missing",
            "shard_disk",
            "disks_missing",
            "disks_missing"
        ],
        "{ev:?}"
    );
    assert_eq!(ev[0].level, log::Level::Error);
    for words in ["none of them is mounted", "t1, t2", "refuses writes"] {
        assert!(ev[0].message.contains(words), "{words}: {}", ev[0].message);
    }
}

/// A [`LivenessSide`] that records what the turn does; its proposal waits for a leader forever
/// while `hang`.
struct FakeLiveness {
    cur: Arc<Current>,
    own: Vec<(Subject, Liveness)>,
    /// The group's committed table.
    committed: Mutex<Vec<(Subject, Liveness)>>,
    /// What the ping fan-out commits to the table while it waits (another server's flag).
    committed_meanwhile: Mutex<Vec<(Subject, Liveness)>>,
    /// Whether this server is the metadata group's leader.
    leader: bool,
    /// The table does not read.
    unreadable: bool,
    hang: bool,
    log: Mutex<Vec<&'static str>>,
    overlay: Mutex<Vec<(Subject, Liveness)>>,
    /// The entries of each liveness report proposed.
    reported: Mutex<Vec<Vec<LiveFact>>>,
}

impl FakeLiveness {
    fn new(m: &ClusterMap, hang: bool) -> FakeLiveness {
        let key = map_key(0);
        let cur = Current::of(key.sign(m).unwrap(), m.clone(), vouched(&key, T0));
        FakeLiveness {
            cur: Arc::new(cur.unwrap()),
            own: vec![(
                Subject::Server(1),
                Liveness::Maintenance { until: T0 + 600 },
            )],
            committed: Mutex::new(vec![
                (Subject::Server(1), Liveness::Up),
                (
                    Subject::Server(2),
                    Liveness::Down {
                        since: T0 - 50,
                        io_errors: false,
                    },
                ),
            ]),
            committed_meanwhile: Mutex::new(Vec::new()),
            leader: false,
            unreadable: false,
            hang,
            log: Mutex::new(Vec::new()),
            overlay: Mutex::new(Vec::new()),
            reported: Mutex::new(Vec::new()),
        }
    }
}

impl LivenessSide for FakeLiveness {
    fn draining(&self) -> bool {
        false
    }
    fn current(&self) -> Option<Arc<Current>> {
        Some(self.cur.clone())
    }
    fn me(&self) -> Option<u32> {
        Some(1)
    }
    fn own(&self, _map: &ClusterMap, _me: u32, _t: i64) -> Vec<(Subject, Liveness)> {
        self.own.clone()
    }
    fn committed(&self) -> futures::future::BoxFuture<'_, Read<ClusterView>> {
        let r: Read<ClusterView> = if self.unreadable {
            Read::Failed("database disk image is malformed".into())
        } else {
            let table = self.committed.lock().unwrap().clone();
            Read::Found(ClusterView::committed(table, AwayMark::NEVER))
        };
        Box::pin(std::future::ready(r))
    }
    fn set_overlay(&self, view: ClusterView, own: &[(Subject, Liveness)]) {
        self.log.lock().unwrap().push("overlay");
        *self.overlay.lock().unwrap() = view.with_own(own);
    }
    fn overlay_seen(&self) {
        self.log.lock().unwrap().push("seen");
    }
    fn is_leader(&self) -> futures::future::BoxFuture<'_, bool> {
        let leader = self.leader;
        Box::pin(async move { leader })
    }
    fn reaches(&self, servers: Vec<u32>) -> futures::future::BoxFuture<'_, Vec<(u32, bool)>> {
        Box::pin(async move {
            // the fan-out takes its time: what another server commits meanwhile is in the table
            // when it is over
            let late = std::mem::take(&mut *self.committed_meanwhile.lock().unwrap());
            self.committed.lock().unwrap().extend(late);
            servers.into_iter().map(|s| (s, true)).collect()
        })
    }
    fn propose(&self, req: RaftRequest) -> futures::future::BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            self.log.lock().unwrap().push("propose");
            if let RaftRequest::Liveness { entries, .. } = &req {
                self.reported.lock().unwrap().push(entries.clone());
            }
            if self.hang {
                futures::future::pending::<()>().await;
            }
            Ok(())
        })
    }
}

/// TESTREVIEW27 (placed.rs, 08fd07d2): a node whose liveness report waits for a leader (minutes,
/// while the group elects one) did not serve: its overlay and the start-up's mark came after the
/// proposal. Both come first now, from the group's table with this server's own facts over it.
#[tokio::test]
async fn the_first_overlay_is_in_before_the_report_is_proposed() {
    let m = map(3);
    let side = FakeLiveness::new(&m, true);
    let mut turns = LivenessTurns::default();
    let r = tokio::time::timeout(
        Duration::from_millis(200),
        liveness_turn(&side, &mut turns, T0),
    )
    .await;
    assert!(r.is_err(), "the proposal was to wait for a leader");
    assert_eq!(*side.log.lock().unwrap(), ["overlay", "seen", "propose"]);
    let overlay = side.overlay.lock().unwrap().clone();
    assert_eq!(
        overlay,
        vec![
            (
                Subject::Server(1),
                Liveness::Maintenance { until: T0 + 600 }
            ),
            (
                Subject::Server(2),
                Liveness::Down {
                    since: T0 - 50,
                    io_errors: false,
                },
            ),
        ],
        "this server's own facts, then the committed table for the rest"
    );
    // a report that went through is not proposed again while it stands
    let side = FakeLiveness::new(&m, false);
    let mut turns = LivenessTurns::default();
    liveness_turn(&side, &mut turns, T0).await;
    liveness_turn(&side, &mut turns, T0 + 10).await;
    let log = side.log.lock().unwrap().clone();
    assert_eq!(
        log.iter().filter(|e| **e == "propose").count(),
        1,
        "{log:?}"
    );
    assert_eq!(
        log.last(),
        Some(&"overlay"),
        "installed again after the report"
    );
}

/// Stage 1': three servers, each in a datacenter of its own.
fn three_datacenters() -> ClusterMap {
    let mut m = map(3);
    m.set_rule(Rule::THREE_DCS_ONE_SERVER);
    for (i, s) in m.servers.iter_mut().enumerate() {
        s.dc = u32::try_from(i).unwrap() + 1;
    }
    for dc in 2..=3 {
        m.dcs.push(Dc {
            id: dc,
            name: format!("dc{dc}"),
            metro: format!("m{dc}"),
        });
    }
    m
}

/// TESTROUND29 T14 (dc-down-substitutes): the node counts a datacenter down at once, the page waits for
/// the writes to go around it (`dc_away_since`, 5 minutes later), and the cover outlasts the outage.
/// The node reports a span from a monotonic stamp (REVIEW28 P2-7), so a step of its wall clock moves
/// nothing.
#[test]
fn testround29_a_datacenter_is_counted_down_before_its_writes_go_around_it() {
    use azlin_proto::placement::liveness::{Liveness, Subject};
    let m = three_datacenters();
    let down = |since: i64| Liveness::Down {
        since,
        io_errors: false,
    };
    assert_eq!(dc_down_since(&m, &[]), None, "every datacenter answers");
    let overlay = vec![(Subject::Server(3), down(T0)), (Subject::Dc(3), down(T0))];
    assert_eq!(dc_down_since(&m, &overlay), Some(T0));
    assert_eq!(
        dc_away_since(&m, &overlay, T0 + 10),
        None,
        "its writes still wait"
    );
    assert_eq!(
        dc_away_since(&m, &overlay, T0 + 400),
        Some(T0),
        "past the 5 minutes"
    );
    // the lone server of a datacenter is that datacenter, with or without the leader's Dc entry
    assert_eq!(
        dc_down_since(&m, &[(Subject::Server(3), down(T0))]),
        Some(T0)
    );
    let planned = [(
        Subject::Server(3),
        Liveness::Maintenance { until: T0 + 1800 },
    )];
    assert_eq!(
        dc_down_since(&m, &planned),
        None,
        "planned work is no outage"
    );
    // a server of a datacenter with others is not the datacenter
    let mut crowded = map(3);
    assert_eq!(
        dc_down_since(&crowded, &[(Subject::Server(3), down(T0))]),
        None
    );
    // the others were removed, and the map goes on listing them
    for gone in &mut crowded.servers[..2] {
        gone.state = ServerState::Removed;
    }
    assert_eq!(
        dc_down_since(&crowded, &[(Subject::Server(3), down(T0))]),
        Some(T0)
    );
}

/// The cover is a span the node holds against the customer-facing S3 alerts: none before a datacenter
/// was ever counted down, the elapsed time while it is held, none once the cover is over.
#[test]
fn testround29_the_dc_cover_is_a_span_that_ends() {
    use std::time::Duration;
    let cover = azlin_proto::alerts::DC_COVER_SECS;
    let secs = |s: u64| Some(azlin_proto::units::Secs::new(s));
    assert_eq!(dc_cover_ago(None), None, "never counted down");
    assert_eq!(dc_cover_ago(Some(Duration::ZERO)), secs(0), "down now");
    assert_eq!(
        dc_cover_ago(Some(Duration::from_secs(cover.get() - 1))),
        secs(cover.get() - 1),
        "the window still holds its errors"
    );
    assert_eq!(
        dc_cover_ago(Some(Duration::from_secs(cover.get()))),
        None,
        "gone after the cover"
    );
}

/// An overlay that shows a datacenter down starts the span; one that does not leaves it running, and
/// an overlay that never showed one reports none.
#[test]
fn testround29_a_node_remembers_the_last_overlay_that_showed_a_datacenter_down() {
    use azlin_proto::placement::liveness::{Liveness, Subject};
    let (_d, cache) = loaded(&three_datacenters());
    assert_eq!(cache.dc_down_ago(), None);
    cache.set_overlay(
        ClusterView::committed(vec![(Subject::Server(2), Liveness::Up)], AwayMark::NEVER),
        &[],
    );
    assert_eq!(cache.dc_down_ago(), None, "every datacenter answers");
    cache.set_overlay(
        ClusterView::committed(
            vec![(
                Subject::Server(3),
                Liveness::Down {
                    since: T0,
                    io_errors: false,
                },
            )],
            AwayMark::NEVER,
        ),
        &[],
    );
    let ago = cache.dc_down_ago().expect("counted down");
    assert!(ago.get() <= 1, "{ago:?}");
    cache.set_overlay(
        ClusterView::committed(vec![(Subject::Server(3), Liveness::Up)], AwayMark::NEVER),
        &[],
    );
    assert!(
        cache.dc_down_ago().is_some(),
        "answers again: the cover goes on"
    );
}

/// The writers go by the newest table and by this server's own disks. RED when the time goes on although somebody went away
/// or came back meanwhile: a look from before that would count.
#[tokio::test(start_paused = true)]
async fn the_time_a_change_is_known_begins_anew_with_every_change() {
    let (_dir, maps) = loaded(&map(1));
    let known = |maps: &MapCache| {
        maps.away_known()
            .map(|(mark, since)| (mark.get(), since.elapsed().as_secs()))
    };
    let down = Liveness::Down {
        since: 5,
        io_errors: true,
    };
    let own = |state: Liveness| [(Subject::Disk(1), state)];
    let table = |mark: u64| ClusterView::committed(Vec::new(), AwayMark::at(mark));
    assert_eq!(known(&maps), None);
    maps.set_overlay(table(3), &own(Liveness::Up));
    tokio::time::advance(Duration::from_secs(50)).await;
    maps.set_overlay(table(3), &own(Liveness::Up));
    assert_eq!(known(&maps), Some((3, 50)));
    maps.set_overlay(table(4), &own(Liveness::Up));
    assert_eq!(known(&maps), Some((4, 0)));
    tokio::time::advance(Duration::from_secs(7)).await;
    // a disk of this server fails, and the group has not heard of it
    maps.set_overlay(table(4), &own(down));
    assert_eq!(known(&maps), Some((4, 0)));
    tokio::time::advance(Duration::from_secs(7)).await;
    maps.set_overlay(table(4), &own(down));
    assert_eq!(known(&maps), Some((4, 7)));
}

/// X-DELTA-NODE2-6: `forget_stale_index` removed a disk's index on the SSD when `Path::exists()` said
/// the disk's id file was not there - and `exists()` is false for EIO, EACCES and ENOTDIR as well as
/// ENOENT. A controller that hiccuped at the first open took the index of every disk of the server at
/// once, and each disk rebuilt it from its volumes (about a day for 16 TB), serving nothing. Only a
/// look that says "not found" is a disk that was wiped: here the shard directory is a file, so the
/// look at the id file fails with ENOTDIR - not NotFound - and the index stays. The controls: a disk
/// with no shard directory at all (wiped or new) loses its old index, and one with its id file keeps
/// it. RED by the fix reverted: the index of the disk whose id file could not be looked at is gone.
#[test]
fn x_delta_node2_6_an_id_file_that_cannot_be_looked_at_is_not_a_wiped_disk() {
    let root = tempfile::tempdir().unwrap();
    let ssd = tempfile::tempdir().unwrap();
    let index_of = |n: u32| {
        let ix = ssd.path().join(format!("disk-{n}.db"));
        std::fs::write(&ix, b"an index").unwrap();
        ix
    };
    // 1: the look at the id file fails (the shard directory is a file: ENOTDIR)
    let (dir1, ix1) = (root.path().join("azlin-data1"), index_of(1));
    std::fs::create_dir_all(&dir1).unwrap();
    std::fs::write(
        crate::s3d::store::shard::volume::shard_dir(&dir1),
        b"not a directory",
    )
    .unwrap();
    forget_stale_index(&dir1, &ix1);
    assert!(
        ix1.exists(),
        "an index was removed because the disk's id file could not be looked at"
    );
    // 2: the disk has no shard directory: wiped (or new): its old index goes
    let (dir2, ix2) = (root.path().join("azlin-data2"), index_of(2));
    std::fs::create_dir_all(&dir2).unwrap();
    forget_stale_index(&dir2, &ix2);
    assert!(!ix2.exists(), "a wiped disk kept the index of what it held");
    // 3: the disk has its id: the index is its own
    let (dir3, ix3) = (root.path().join("azlin-data3"), index_of(3));
    let shards = crate::s3d::store::shard::volume::shard_dir(&dir3);
    std::fs::create_dir_all(&shards).unwrap();
    std::fs::write(shards.join(crate::s3d::store::shard::DISK_ID_FILE), b"3").unwrap();
    forget_stale_index(&dir3, &ix3);
    assert!(ix3.exists(), "an index of a disk with its id was removed");
}

// ---- a placed write against a stage-0 store and an in-memory meta.db (X-DELTA-EDGE T25, EDGE-7) ----
//
// `write_session` is what `write_body` runs once the node has been asked for its shards and its
// proposals: here the shards are the twelve disks of stage 0 and each proposal is applied to a real
// meta.db, so a hold and an orphan row are the apply's own.

use std::sync::atomic::AtomicU64;

use azlin_proto::raft::StoredBytes;

use crate::s3d::gc;
use crate::s3d::ingest::tests::{body, stage0, Stage0, BUCKET};
use crate::s3d::meta::db::MetaDb;

/// A quota no test write comes near.
pub(crate) const ROOMY: QuotaCheck = QuotaCheck::Enforce(StoredBytes(u64::MAX));

/// The metadata group, in memory: every proposal is logged with the bytes the bucket's open
/// sessions held just before it applied, then applied to a meta.db as the leader's log would.
pub(crate) struct MemMeta {
    db: Mutex<MetaDb>,
    applied: AtomicU64,
    log: Mutex<Vec<(&'static str, u64)>>,
    /// Proposals of this kind get no answer: the leader is not reached.
    lost: Mutex<Option<&'static str>>,
}

impl MemMeta {
    pub(crate) fn new() -> Arc<MemMeta> {
        Arc::new(MemMeta {
            db: Mutex::new(MetaDb::open_memory().unwrap()),
            applied: AtomicU64::new(0),
            log: Mutex::new(Vec::new()),
            lost: Mutex::new(None),
        })
    }

    /// The number of the last entry.
    pub(crate) fn applied(&self) -> u64 {
        self.applied.load(Ordering::Relaxed)
    }

    /// A proposal as the node makes it: logged, then applied, or lost when its kind is.
    pub(crate) fn propose(&self, req: RaftRequest) -> Result<RaftResponse, NodeError> {
        let kind = req.kind();
        let held = self.reserved();
        self.log.lock().unwrap().push((kind, held));
        if *self.lost.lock().unwrap() == Some(kind) {
            return Err(NodeError::Unavailable("no leader answers (test)".into()));
        }
        Ok(self.apply(&req))
    }

    /// An entry of the test's own (a retention tick), applied and not counted as a proposal.
    pub(crate) fn apply(&self, req: &RaftRequest) -> RaftResponse {
        let mut db = self.db.lock().unwrap();
        let index = self.applied.fetch_add(1, Ordering::Relaxed) + 1;
        let tx = db.conn.transaction().unwrap();
        let r = MetaDb::apply(&tx, index, req).unwrap();
        tx.commit().unwrap();
        r
    }

    /// From now on proposals of `kind` never reach the group.
    pub(crate) fn lose(&self, kind: &'static str) {
        *self.lost.lock().unwrap() = Some(kind);
    }

    /// The kinds of the proposals made, in order.
    pub(crate) fn kinds(&self) -> Vec<&'static str> {
        self.log.lock().unwrap().iter().map(|(k, _)| *k).collect()
    }

    /// What the bucket's open sessions held when the first proposal of `kind` was made.
    pub(crate) fn held_before(&self, kind: &str) -> Option<u64> {
        let log = self.log.lock().unwrap();
        log.iter().find(|(k, _)| *k == kind).map(|(_, held)| *held)
    }

    /// What the bucket's open sessions hold now.
    pub(crate) fn reserved(&self) -> u64 {
        self.db.lock().unwrap().reserved(BUCKET).unwrap()
    }

    pub(crate) fn with_db<T>(&self, f: impl FnOnce(&MetaDb) -> T) -> T {
        f(&self.db.lock().unwrap())
    }
}

/// Stage 0 and an in-memory meta.db: what a placed write needs of a node.
pub(crate) struct Rig {
    pub(crate) stage: Stage0,
    pub(crate) meta: Arc<MemMeta>,
}

impl Rig {
    pub(crate) fn new() -> Rig {
        Rig {
            stage: stage0(),
            meta: MemMeta::new(),
        }
    }

    /// `write_session`, with this rig's shards and meta.
    pub(crate) async fn write<S>(
        &self,
        declared: Option<u64>,
        quota: QuotaCheck,
        max_size: ByteSize,
        body: S,
    ) -> Result<BodyWritten, NodeError>
    where
        S: futures::Stream<Item = Result<Bytes, NodeError>> + Unpin,
    {
        let meta = self.meta.clone();
        write_session(
            self.stage.shards.clone(),
            self.stage.view.clone(),
            move |req| {
                let meta = meta.clone();
                async move { meta.propose(req) }
            },
            |_| {},
            BUCKET,
            None,
            declared,
            quota,
            body,
            max_size,
            None,
        )
        .await
    }

    /// The live shards on the twelve disks, by their indexes.
    pub(crate) async fn live_shards(&self) -> usize {
        let mut n = 0;
        for disk in 1..=12u32 {
            let dump = self.stage.shards.store.index_dump(disk).await.unwrap();
            n += String::from_utf8_lossy(&dump)
                .lines()
                .filter(|l| l.starts_with("shard ") && l.ends_with(" 0"))
                .count();
        }
        n
    }

    /// One pass of the garbage collection's work: the shards of every chunk id the queues name are
    /// dropped. How many shards it dropped.
    pub(crate) async fn gc_pass(&self) -> u64 {
        let chunks = self.meta.with_db(|db| gc::queued(db).unwrap().chunks);
        gc::drop_chunks(&self.stage.shards.store, &chunks).await.0
    }
}

/// A request body of `len` bytes in uneven pieces that then breaks off, as a client does that dies
/// in the middle of an upload.
fn breaking_off(len: usize) -> impl futures::Stream<Item = Result<Bytes, NodeError>> + Unpin {
    let mut pieces: Vec<Result<Bytes, NodeError>> = body(len)
        .chunks(700_001)
        .map(|c| Ok(Bytes::copy_from_slice(c)))
        .collect();
    pieces.push(Err(NodeError::Body("the client broke off (test)".into())));
    futures::stream::iter(pieces)
}

/// X-DELTA-EDGE T25 (E13): a client dies 3.9 MiB into a body of 16 MiB, before its first chunk is
/// whole. The write answers the body's error; the proposals are the SessionOpen and one
/// SessionAbort and nothing else; the upload held its 16 MiB while the body was in and the abort
/// ended the hold; an orphan row names the session's chunk ids for the garbage collection; and no
/// shard is on any of the twelve disks. RED when a failed body's abort is not proposed: the session
/// stays open with its hold for seven days.
#[tokio::test]
async fn a_body_that_breaks_off_aborts_its_session_and_nothing_stays() {
    let rig = Rig::new();
    let declared = 16u64 << 20;
    let cut = rig
        .write(
            Some(declared),
            ROOMY,
            ByteSize::new(declared),
            breaking_off(3_900_000),
        )
        .await;
    assert!(matches!(cut, Err(NodeError::Body(_))), "{cut:?}");
    assert_eq!(
        rig.meta.kinds(),
        ["SessionOpen", "SessionAbort"],
        "the proposals the write made, in order"
    );
    assert_eq!(
        rig.meta.held_before("SessionAbort"),
        Some(declared),
        "the upload held its bytes while the body was in"
    );
    assert_eq!(rig.meta.reserved(), 0, "the abort ended the hold");
    let orphans = rig.meta.with_db(|db| db.orphans(10).unwrap());
    assert_eq!(orphans.len(), 1, "one orphan row: {orphans:?}");
    assert_eq!(orphans[0].chunk_limit, 4, "ids for the 16 MiB it declared");
    assert_eq!(
        rig.live_shards().await,
        0,
        "a body cut before its first chunk was whole wrote no shard"
    );
}

/// X-DELTA-EDGE T25: the same after two whole chunks went up (9.9 MB of 16 MiB): twelve live
/// shards stay until one pass of the garbage collection, which drops them and leaves none.
#[tokio::test]
async fn a_body_cut_after_two_chunks_leaves_twelve_shards_until_one_collection_pass_drops_them() {
    let rig = Rig::new();
    let declared = 16u64 << 20;
    let cut = rig
        .write(
            Some(declared),
            ROOMY,
            ByteSize::new(declared),
            breaking_off(9_900_000),
        )
        .await;
    assert!(matches!(cut, Err(NodeError::Body(_))), "{cut:?}");
    assert_eq!(rig.meta.kinds(), ["SessionOpen", "SessionAbort"]);
    assert_eq!(rig.meta.reserved(), 0);
    assert_eq!(
        rig.live_shards().await,
        12,
        "two whole chunks of six shards were written"
    );
    assert_eq!(rig.gc_pass().await, 12, "the pass drops all twelve");
    assert_eq!(rig.live_shards().await, 0, "and leaves none");
}

/// X-DELTA-EDGE T25: the abort is proposed and never answered (no leader reached). The write
/// still answers the body's error; the session stays open with its hold and its shards - the
/// collection takes nothing of an open session - until a retention tick past its seven days ends
/// it: then the hold is gone, the orphan row is there and one pass drops the twelve shards.
#[tokio::test]
async fn a_body_cut_when_the_abort_is_lost_keeps_its_hold_until_the_session_expires() {
    let rig = Rig::new();
    rig.meta.lose("SessionAbort");
    let declared = 16u64 << 20;
    let cut = rig
        .write(
            Some(declared),
            ROOMY,
            ByteSize::new(declared),
            breaking_off(9_900_000),
        )
        .await;
    assert!(
        matches!(cut, Err(NodeError::Body(_))),
        "the body's error is the answer whether or not the abort got through: {cut:?}"
    );
    assert_eq!(rig.meta.kinds(), ["SessionOpen", "SessionAbort"]);
    assert_eq!(rig.meta.reserved(), declared, "the session is still open");
    assert!(rig.meta.with_db(|db| db.orphans(10).unwrap().is_empty()));
    assert_eq!(
        rig.gc_pass().await,
        0,
        "nothing of an open session is dropped"
    );
    assert_eq!(rig.live_shards().await, 12);
    // the retention tick of the leader; the session opened at 0 and lives SESSION_SECS
    let tick = |at: i64| RaftRequest::Retention {
        at,
        uploads_before: 0,
        cold_before: 0,
        purge: vec![],
    };
    let end = SESSION_SECS.to_i64();
    rig.meta.apply(&tick(end));
    assert_eq!(
        rig.meta.reserved(),
        declared,
        "at its very end it still holds"
    );
    rig.meta.apply(&tick(end + 1));
    assert_eq!(rig.meta.reserved(), 0, "a tick past its end freed the hold");
    assert_eq!(
        rig.meta.with_db(|db| db.orphans(10).unwrap()).len(),
        1,
        "and left the orphan row"
    );
    assert_eq!(rig.gc_pass().await, 12);
    assert_eq!(rig.live_shards().await, 0);
}

/// X-DELTA-EDGE-7 (E13): a body of unknown length (no Content-Length) cut after three chunks. Its
/// session held 0 while its chunk ids were sized for `max_size`, so the shards it left were
/// counted by nothing until the abort and the collection; now it holds all it may grow to while
/// the body is in, the number its ids are sized for. RED on the old code: nothing was held when
/// the abort was proposed.
#[tokio::test]
async fn x_delta_edge_7_a_body_of_unknown_length_holds_all_it_may_grow_to_while_it_is_in() {
    let rig = Rig::new();
    let max = 16u64 << 20;
    let cut = rig
        .write(None, ROOMY, ByteSize::new(max), breaking_off(13 << 20))
        .await;
    assert!(matches!(cut, Err(NodeError::Body(_))), "{cut:?}");
    assert_eq!(
        rig.meta.held_before("SessionAbort"),
        Some(max),
        "the upload held what its body may grow to while three chunks went up"
    );
    assert_eq!(rig.meta.reserved(), 0, "the abort ended the hold");
    let orphans = rig.meta.with_db(|db| db.orphans(10).unwrap());
    assert_eq!(
        orphans.first().map(|o| o.chunk_limit),
        Some(4),
        "its ids are sized for the same bound: {orphans:?}"
    );
    assert_eq!(rig.live_shards().await, 18, "three whole chunks of six");
    assert_eq!(rig.gc_pass().await, 18);
    assert_eq!(rig.live_shards().await, 0);
}

/// X-DELTA-EDGE-7: what a session holds is decided in one place, [`session_reserve`]: the declared
/// length, `max_size` for an unknown one, nothing for a body known to be empty - so an empty
/// object still fits a full bucket, and a body that may be anything does not fit a bucket that
/// cannot hold all it may grow to (refused at the open: no session, no shard, the body unread).
#[tokio::test]
async fn x_delta_edge_7_an_unknown_length_needs_room_for_the_most_and_an_empty_body_needs_none() {
    let max = ByteSize::new(16 << 20);
    assert_eq!(
        session_reserve(Some(10 << 20), max),
        ByteSize::new(10 << 20)
    );
    assert_eq!(session_reserve(None, max), ByteSize::new(16 << 20));
    assert_eq!(session_reserve(Some(0), max), ByteSize::ZERO);
    let rig = Rig::new();
    let tight = QuotaCheck::Enforce(StoredBytes(8 << 20));
    let refused = rig.write(None, tight, max, breaking_off(5 << 20)).await;
    assert!(
        matches!(refused, Err(NodeError::QuotaExceeded)),
        "{refused:?}"
    );
    assert_eq!(
        rig.meta.kinds(),
        ["SessionOpen"],
        "the open was refused: no session, so none is aborted"
    );
    assert_eq!(rig.live_shards().await, 0, "the body was never read");
    // a declared length within the quota is taken
    let taken = rig
        .write(
            Some(1 << 20),
            tight,
            max,
            futures::stream::empty::<Result<Bytes, NodeError>>(),
        )
        .await;
    assert!(taken.is_ok(), "{taken:?}");
    // a bucket with no room at all still takes an empty body
    let none = QuotaCheck::Enforce(StoredBytes(0));
    let empty = Rig::new();
    let taken = empty
        .write(
            Some(0),
            none,
            max,
            futures::stream::empty::<Result<Bytes, NodeError>>(),
        )
        .await;
    assert!(taken.is_ok(), "{taken:?}");
    assert_eq!(empty.meta.reserved(), 0);
}

/// The leader during a dispute: an upload is not confirmed, and a delete goes through. RED when the leader says "saved" for
/// shards whose place nobody knows, and RED when it stops the changes that bring no shards.
#[test]
fn during_a_dispute_the_leader_confirms_no_shards_and_lets_a_delete_through() {
    let (_d, cache) = loaded(&map(1));
    let written = BodyWritten {
        chunks: Vec::new(),
        md5: "m".into(),
        sha256: "s".into(),
        size: azlin_proto::units::ByteSize::new(0),
        session: Some([7; 16]),
        receipts: Vec::new(),
        quota: QuotaCheck::Enforce(azlin_proto::raft::StoredBytes(100)),
    };
    let meta = ObjectMeta::default();
    let commit = written.put_request("b".into(), "k".into(), meta, None, false);
    let delete = RaftRequest::Delete {
        bucket: "b".into(),
        key: "k".into(),
        at: 1,
        if_match: None,
    };
    cache
        .state
        .set_dispute(Some(crate::s3d::store::shard::a_dispute()));
    match check_proof(&cache, &mut commit.clone()) {
        Err(ProposeError::NotProposed(why)) => assert!(why.contains("try again later"), "{why}"),
        other => panic!("{other:?}"),
    }
    let mut req = delete.clone();
    check_proof(&cache, &mut req).unwrap();
    assert_eq!(req, delete);
    assert!(cache.view().is_some(), "reads go on by the map it has");
    cache.state.set_dispute(None);
    check_proof(&cache, &mut commit.clone()).unwrap();
}
