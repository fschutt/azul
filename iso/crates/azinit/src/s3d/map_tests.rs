//! The node keeps the newest map it took, refuses forged and older ones, and trusts a map key
//! only when node.toml anchors it (or, in a dev build, on first use).
use super::*;
use azlin_proto::placement::map::{Dc, Disk, DiskState, Rule, Server};
use azlin_proto::placement::sign::{MapKey, Refusal};

const T0: i64 = 1_760_000_000;

fn map(epoch_count: u64, key: &MapKey) -> Vec<(ClusterMap, MapRow)> {
    let mut m = ClusterMap::first("eu1", Rule::ONE_SERVER, T0);
    m.dcs.push(Dc {
        id: 1,
        name: "ams1".into(),
        metro: "ams".into(),
    });
    m.servers.push(Server {
        id: 1,
        dc: 1,
        name: "s1".into(),
        sign_pubkey: String::new(),
        state: Default::default(),
        cluster_addr: "10.0.0.1:9001".into(),
        public_url: String::new(),
    });
    for i in 1..=12 {
        m.disks.push(Disk {
            id: i,
            server: 1,
            tag: format!("t{i}"),
            capacity_gb: 16_000,
            state: DiskState::In,
            weight_milli: 1000,
        });
    }
    let mut out = Vec::new();
    for _ in 0..epoch_count {
        out.push((m.clone(), key.sign(&m).unwrap()));
        m = m.successor(T0);
    }
    out
}

#[test]
fn a_node_keeps_its_epoch_across_a_restart_when_turso_loses_the_newest_rows() {
    let dir = tempfile::tempdir().unwrap();
    let key = MapKey::generate(0);
    let maps = map(3, &key);
    let keys = vec![key.root_row(T0)];
    let rows: Vec<MapRow> = maps.iter().map(|(_, r)| r.clone()).collect();
    let s = MapState::load(
        "eu1",
        vec![key.pin(0)],
        false,
        Some(dir.path().to_path_buf()),
    );
    assert_eq!(s.judge(&keys, &rows, T0).took, Some(3));
    drop(s);
    // restarted; Turso lost epoch 3
    let s = MapState::load(
        "eu1",
        vec![key.pin(0)],
        false,
        Some(dir.path().to_path_buf()),
    );
    assert_eq!(
        s.current().map(|c| c.map.epoch),
        Some(3),
        "the cached map is in use"
    );
    let report = s.judge(&keys, &rows[..2], T0);
    assert_eq!(report.took, None);
    assert_eq!(report.refused[0].refusal, Refusal::Older { held: 3 });
    assert_eq!(s.current().map(|c| c.map.epoch), Some(3));
}

/// K5-6 (TESTREVIEW27 map_tests.rs:43, the write's half): a map this node cannot write down is
/// not taken. Before the fix the failed write was only logged and the map taken in memory, so a
/// restart forgot the epoch and took an older one Turso still lists. Here the map file's place
/// is a directory (which no rename replaces, root's included): the poll takes nothing and says
/// why; once the file can be written the next poll takes the map.
#[test]
fn a_map_that_cannot_be_written_down_is_not_taken() {
    let dir = tempfile::tempdir().unwrap();
    let key = MapKey::generate(0);
    let maps = map(3, &key);
    let keys = vec![key.root_row(T0)];
    let rows: Vec<MapRow> = maps.iter().map(|(_, r)| r.clone()).collect();
    let s = MapState::load(
        "eu1",
        vec![key.pin(0)],
        false,
        Some(dir.path().to_path_buf()),
    );
    std::fs::create_dir(dir.path().join(MAP_FILE)).unwrap();
    let report = s.judge(&keys, &rows, T0);
    assert!(
        report.error.is_some(),
        "setup: the map file could not be written (the fault fired)"
    );
    assert_eq!(
        report.took, None,
        "K5-6: a map taken that a restart forgets"
    );
    assert_eq!(s.current().map(|c| c.map.epoch), None);
    std::fs::remove_dir(dir.path().join(MAP_FILE)).unwrap();
    assert_eq!(
        s.judge(&keys, &rows, T0).took,
        Some(3),
        "a map that is written down is taken"
    );
    let reloaded = MapState::load(
        "eu1",
        vec![key.pin(0)],
        false,
        Some(dir.path().to_path_buf()),
    );
    assert_eq!(reloaded.current().map(|c| c.map.epoch), Some(3));
}

#[test]
fn a_forged_map_is_refused_and_the_node_keeps_the_one_it_has() {
    let dir = tempfile::tempdir().unwrap();
    let key = MapKey::generate(0);
    let maps = map(2, &key);
    let keys = vec![key.root_row(T0)];
    let s = MapState::load(
        "eu1",
        vec![key.pin(0)],
        false,
        Some(dir.path().to_path_buf()),
    );
    s.judge(&keys, &[maps[0].1.clone()], T0);
    let thief = MapKey::generate(0);
    let forged = thief.sign(&maps[1].0).unwrap();
    let report = s.judge(&keys, &[forged], T0);
    assert_eq!(report.took, None);
    assert!(report.refused[0].refusal.alerts());
    assert_eq!(s.current().map(|c| c.map.epoch), Some(1));
}

/// K10 (BuildKind, TESTREVIEW27): the map state `start` loads pins the first map key it meets
/// exactly in a dev build; a release image without an anchored key takes no map at all.
#[test]
fn k10_a_release_image_never_pins_a_map_key_on_first_use() {
    let key = MapKey::generate(0);
    let maps = map(1, &key);
    let dir = tempfile::tempdir().unwrap();
    let s = MapState::load_as_built("eu1", Vec::new(), Some(dir.path().to_path_buf()));
    let report = s.judge(&[key.root_row(T0)], &[maps[0].1.clone()], T0);
    let dev = cfg!(feature = "dev");
    assert_eq!(report.took == Some(1), dev, "{:?}", report.took);
    if !dev {
        assert_eq!(report.refused[0].refusal, Refusal::NoTrustedKey);
    }
}

#[test]
fn a_release_build_without_an_anchored_key_takes_no_map() {
    let key = MapKey::generate(0);
    let maps = map(1, &key);
    let s = MapState::load("eu1", Vec::new(), false, None);
    let report = s.judge(&[key.root_row(T0)], &[maps[0].1.clone()], T0);
    assert_eq!(report.took, None);
    assert_eq!(report.refused[0].refusal, Refusal::NoTrustedKey);
    // a dev build pins the first key it sees and keeps it
    let dir = tempfile::tempdir().unwrap();
    let s = MapState::load("eu1", Vec::new(), true, Some(dir.path().to_path_buf()));
    assert_eq!(
        s.judge(&[key.root_row(T0)], &[maps[0].1.clone()], T0).took,
        Some(1)
    );
    let other = MapKey::generate(0);
    let s = MapState::load("eu1", Vec::new(), true, Some(dir.path().to_path_buf()));
    let r = s.judge(
        &[other.root_row(T0)],
        &[other.sign(&maps[0].0).unwrap()],
        T0,
    );
    assert_eq!(
        r.took, None,
        "the pinned key is not replaced by another root"
    );
}

/// TESTREVIEW27 map_tests.rs:125: every refusal's event kind, one row per variant (the match
/// below has no wildcard, so a new variant does not compile until it has its row). Forks,
/// forged signatures, older epochs, broken chains, burn-ins of a disk with data and dropped
/// disks page
/// (`map_refused`, which the watcher pages on); a map signed by a retired key, one whose hash
/// or row does not match, an unsigned row, no anchor yet, a key not trusted yet and a body that
/// does not parse only warn (`map`) - the node keeps the map it has, and the next epoch from a
/// trusted key replaces it.
#[test]
fn an_alerting_refusal_is_its_own_event_kind_for_the_watcher() {
    use azlin_proto::events::{EventClass, EventKind};
    let disk = 3;
    let every = [
        Refusal::NoTrustedKey,
        Refusal::Unsigned,
        Refusal::UntrustedKey { key_gen: 4 },
        Refusal::BadSignature { key_gen: 0 },
        Refusal::RetiredKey { key_gen: 1 },
        Refusal::BadBody { why: "x".into() },
        Refusal::HashMismatch,
        Refusal::WrongRow { why: "x".into() },
        Refusal::Older { held: 3 },
        Refusal::Fork {
            held_hash: "a".into(),
            seen_hash: "b".into(),
        },
        Refusal::BrokenChain { prev_epoch: 2 },
        Refusal::BadTransition {
            disk,
            from: DiskState::In,
            to: DiskState::BurnIn,
        },
        Refusal::DroppedDisk {
            disk,
            was: DiskState::In,
        },
    ];
    for r in &every {
        let want = match r {
            Refusal::Fork { .. }
            | Refusal::BrokenChain { .. }
            | Refusal::BadSignature { .. }
            | Refusal::Older { .. }
            | Refusal::BadTransition { .. }
            | Refusal::DroppedDisk { .. } => EventKind::MapRefused,
            Refusal::NoTrustedKey
            | Refusal::Unsigned
            | Refusal::UntrustedKey { .. }
            | Refusal::RetiredKey { .. }
            | Refusal::BadBody { .. }
            | Refusal::HashMismatch
            | Refusal::WrongRow { .. } => EventKind::Map,
        };
        assert_eq!(event_kind(r), want, "{r:?}");
        assert_eq!(
            event_kind(r).class() == EventClass::Paged,
            r.alerts(),
            "{r:?}: the watcher pages exactly the refusals that alert"
        );
    }
    // every variant is in the list above: thirteen, one each
    let mut names: Vec<String> = every
        .iter()
        .map(|r| {
            format!("{r:?}")
                .split([' ', '{', '('])
                .next()
                .unwrap_or("")
                .to_string()
        })
        .collect();
    names.dedup();
    assert_eq!(names.len(), 13, "{names:?}");
}

/// X-DELTA-EDGE-10: a node whose clock is a year behind the end of a key generation does not take that
/// generation's next epoch. The map key rotated (generation 1 vouched by generation 0 and active since
/// T0 + 1 h; generation 0 is retired one overlap later) and the node took epoch 3, signed by generation 1.
/// The retirement was decided by the node's clock alone (`Trust::accepts`: now < end), so with the clock a
/// year behind that end a map signed by the retired key - epoch 4 beside the real history, from a leaked key
/// or a replay - was taken: the epoch chain refuses an older EPOCH, not a retired key's next one. Now the
/// generation that signed the held map decides, whatever the clock says (`accept_over`'s `held_gen`, which
/// the node's poll judgment passes). Entered through `MapState::judge`. Controls at the same clock: the
/// good epoch 4 from generation 1 is taken; and at the true clock the retired key's epoch is refused by
/// the time rule as before. RED by `held_gen` not passed: epoch 4 is taken, signed by generation 0.
#[test]
fn x_delta_edge_10_a_node_whose_clock_is_a_year_behind_does_not_take_a_retired_generations_next_epoch(
) {
    use azlin_proto::placement::sign::KEY_OVERLAP_SECS;
    const YEAR: i64 = 365 * 86_400;
    let activated = T0 + 3_600;
    let retired_at = activated + KEY_OVERLAP_SECS.to_i64();
    for (what, now) in [
        ("a clock a year behind", retired_at - YEAR),
        ("a clock two years behind", retired_at - 2 * YEAR),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (k0, k1) = (MapKey::generate(0), MapKey::generate(1));
        let keys = vec![k0.root_row(T0), k0.vouch(&k1, activated)];
        let maps = map(4, &k0);
        let rows: Vec<MapRow> = vec![
            maps[0].1.clone(),
            maps[1].1.clone(),
            k1.sign(&maps[2].0).unwrap(),
        ];
        let s = MapState::load(
            "eu1",
            vec![k0.pin(0)],
            false,
            Some(dir.path().to_path_buf()),
        );
        // epoch 3, signed by generation 1, is taken
        assert_eq!(s.judge(&keys, &rows, now).took, Some(3), "{what}");
        assert_eq!(s.current().map(|c| c.row.key_gen), Some(1), "{what}");
        // epoch 4 signed by the RETIRED generation 0, beside the real history
        let by_retired = k0.sign(&maps[3].0).unwrap();
        let mut listed = rows.clone();
        listed.push(by_retired.clone());
        let report = s.judge(&keys, &listed, now);
        assert_eq!(
            report.took, None,
            "{what}: the retired generation's next epoch was taken"
        );
        assert!(
            report
                .refused
                .iter()
                .any(|r| r.epoch == 4 && r.refusal == Refusal::RetiredKey { key_gen: 0 }),
            "{what}: {:?}",
            report.refused
        );
        assert_eq!(
            s.current().map(|c| c.map.epoch),
            Some(3),
            "{what}: the node kept its epoch"
        );
        // control: at the true clock the time rule refuses it too
        let report = s.judge(&keys, &listed, retired_at + 1);
        assert_eq!(report.took, None);
        // control: the good epoch 4, signed by generation 1, is taken at that clock
        let mut good = rows.clone();
        good.push(k1.sign(&maps[3].0).unwrap());
        assert_eq!(
            s.judge(&keys, &good, now).took,
            Some(4),
            "{what}: the node refuses a good map too"
        );
    }
}

/// X-DELTA-NODE5-11: the guard of X-DELTA-EDGE-10 is off when only the MEMORY of the held map survived. The
/// cached map file parses but its body no longer matches its hash ("the disk changed under us"): the node
/// keeps its memory - epoch and hash - and waits for the next poll, with no map in hand, so `held_gen`
/// (read from the held row) was none and the next poll took a retired generation's epoch above the held
/// one while the node's clock was behind the generation's end: the exact case EDGE-10 closed, in the one
/// state where the node had just lost evidence. The memory carries the generation that signed the map now
/// (written with the epoch, in the same file) and `accept_over` reads it. Through `MapState::load` of
/// the damaged file and `MapState::judge`: epoch 4 signed by the retired generation is refused with the
/// clock a year behind; the good epoch 4, signed by the generation that signs the chain, is taken. RED by
/// the memory written without its generation: epoch 4 is taken, signed by generation 0.
#[test]
fn x_delta_node5_11_a_node_that_holds_only_the_memory_of_its_map_still_refuses_a_retired_generations_next_epoch(
) {
    use azlin_proto::placement::sign::KEY_OVERLAP_SECS;
    const YEAR: i64 = 365 * 86_400;
    let activated = T0 + 3_600;
    let retired_at = activated + KEY_OVERLAP_SECS.to_i64();
    let now = retired_at - YEAR;
    let dir = tempfile::tempdir().unwrap();
    let (k0, k1) = (MapKey::generate(0), MapKey::generate(1));
    let keys = vec![k0.root_row(T0), k0.vouch(&k1, activated)];
    let maps = map(4, &k0);
    let rows: Vec<MapRow> = vec![
        maps[0].1.clone(),
        maps[1].1.clone(),
        k1.sign(&maps[2].0).unwrap(),
    ];
    let load = || {
        MapState::load(
            "eu1",
            vec![k0.pin(0)],
            false,
            Some(dir.path().to_path_buf()),
        )
    };
    // epoch 3, signed by generation 1, is taken and written down
    assert_eq!(load().judge(&keys, &rows, now).took, Some(3));
    // the disk changed under the node: the body of the cached row stops matching its hash
    let file = dir.path().join(MAP_FILE);
    let mut doc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    doc["row"]["body"] = serde_json::Value::String("{}".into());
    std::fs::write(&file, serde_json::to_vec(&doc).unwrap()).unwrap();
    let s = load();
    assert!(s.current().is_none(), "only the memory of epoch 3 is left");
    assert_eq!(
        s.memory().map(|m| (m.epoch, m.key_gen)),
        Some((3, Some(1))),
        "the memory carries the generation that signed epoch 3"
    );
    // epoch 4 signed by the RETIRED generation 0, beside the real history
    let mut listed = rows.clone();
    listed.push(k0.sign(&maps[3].0).unwrap());
    let report = s.judge(&keys, &listed, now);
    assert_eq!(
        report.took, None,
        "the retired generation's next epoch was taken with only the memory of the map held"
    );
    assert!(
        report
            .refused
            .iter()
            .any(|r| r.epoch == 4 && r.refusal == Refusal::RetiredKey { key_gen: 0 }),
        "{:?}",
        report.refused
    );
    assert_eq!(
        s.memory().map(|m| m.epoch),
        Some(3),
        "the node kept its epoch"
    );
    // control: the good epoch 4, signed by generation 1, is taken at that clock
    let mut good = rows.clone();
    good.push(k1.sign(&maps[3].0).unwrap());
    assert_eq!(s.judge(&keys, &good, now).took, Some(4));
    assert_eq!(
        s.memory().map(|m| (m.epoch, m.key_gen)),
        Some((4, Some(1))),
        "and the memory moves on with it"
    );
    // a file written before the field (no generation in the memory): the guard has nothing to go on and
    // the clock decides, as it did - the state of a node that upgrades with its map file already damaged
    let mut doc: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    doc["row"]["body"] = serde_json::Value::String("{}".into());
    doc["memory"].as_object_mut().unwrap().remove("key_gen");
    std::fs::write(&file, serde_json::to_vec(&doc).unwrap()).unwrap();
    let old = load();
    assert_eq!(old.memory().map(|m| (m.epoch, m.key_gen)), Some((4, None)));
}

/// TESTREVIEW27 (place_tests:298): a node refuses a properly signed successor map that sends a
/// disk holding shards back to burn-in (a burn-in writes the whole disk), with an alerting event,
/// and keeps the map it has; also when Turso lists only the successor (the node checks it
/// against the map it holds). A drain of the same disk is taken.
/// TESTREVIEW27 (sign_tests.rs:262), on the node's own judge: holding epoch 1, it sees only
/// epoch 3, whose epoch 2 dropped a disk with data and which lists it again in burn-in. The node
/// checks epoch 3 against the map it holds: refused with an alert, epoch 1 stays in use and the
/// disk keeps its shards. Before, the gap skipped the check and the disk counted as new.
#[test]
fn a_node_refuses_a_disk_dropped_and_readded_across_an_epoch_gap() {
    let dir = tempfile::tempdir().unwrap();
    let key = MapKey::generate(0);
    let maps = map(1, &key);
    let keys = vec![key.root_row(T0)];
    let s = MapState::load(
        "eu1",
        vec![key.pin(0)],
        false,
        Some(dir.path().to_path_buf()),
    );
    assert_eq!(s.judge(&keys, &[maps[0].1.clone()], T0).took, Some(1));
    let disk = maps[0].0.disks[2].clone();
    let mut dropped = maps[0].0.successor(T0);
    dropped.disks.retain(|k| k.id != disk.id);
    let mut back = dropped.successor(T0);
    let mut again = disk.clone();
    again.state = DiskState::BurnIn;
    back.disks.push(again);
    let report = s.judge(&keys, &[key.sign(&back).unwrap()], T0);
    assert_eq!(report.took, None, "{:?}", report.refused);
    assert_eq!(
        report
            .refused
            .iter()
            .map(|r| (r.epoch, r.refusal.clone()))
            .collect::<Vec<_>>(),
        vec![(
            3,
            Refusal::BadTransition {
                disk: disk.id,
                from: DiskState::In,
                to: DiskState::BurnIn,
            }
        )]
    );
    assert_eq!(
        event_kind(&report.refused[0].refusal),
        azlin_proto::events::EventKind::MapRefused
    );
    assert_eq!(s.current().map(|c| c.map.epoch), Some(1));
    // the drop itself, when its row is there, is refused at epoch 2
    let report = s.judge(&keys, &[key.sign(&dropped).unwrap()], T0);
    assert_eq!(report.took, None);
    assert_eq!(
        report.refused[0].refusal,
        Refusal::DroppedDisk {
            disk: disk.id,
            was: DiskState::In,
        }
    );
    assert_eq!(
        event_kind(&report.refused[0].refusal),
        azlin_proto::events::EventKind::MapRefused
    );
}

#[test]
fn a_node_refuses_a_successor_map_that_burns_in_a_disk_with_data() {
    let dir = tempfile::tempdir().unwrap();
    let key = MapKey::generate(0);
    let maps = map(1, &key);
    let keys = vec![key.root_row(T0)];
    let s = MapState::load(
        "eu1",
        vec![key.pin(0)],
        false,
        Some(dir.path().to_path_buf()),
    );
    assert_eq!(s.judge(&keys, &[maps[0].1.clone()], T0).took, Some(1));
    let mut burn = maps[0].0.successor(T0);
    let disk = burn.disks[2].id;
    burn.disks[2].state = DiskState::BurnIn;
    let burn_row = key.sign(&burn).unwrap();
    for rows in [
        vec![maps[0].1.clone(), burn_row.clone()],
        vec![burn_row.clone()],
    ] {
        let report = s.judge(&keys, &rows, T0);
        assert_eq!(report.took, None, "{} rows", rows.len());
        let want = Refusal::BadTransition {
            disk,
            from: DiskState::In,
            to: DiskState::BurnIn,
        };
        assert_eq!(report.refused.len(), 1, "{:?}", report.refused);
        assert_eq!(report.refused[0].refusal, want);
        assert_eq!(
            event_kind(&report.refused[0].refusal),
            azlin_proto::events::EventKind::MapRefused
        );
        assert_eq!(s.current().map(|c| c.map.epoch), Some(1));
        assert_eq!(
            s.current().map(|c| c.map.disks[2].state),
            Some(DiskState::In),
            "the disk keeps its shards"
        );
    }
    // the same disk draining is a move the table allows
    let mut drain = maps[0].0.successor(T0);
    drain.disks[2].state = DiskState::Draining;
    let report = s.judge(&keys, &[key.sign(&drain).unwrap()], T0);
    assert_eq!(report.took, Some(2), "{:?}", report.refused);
}

/// K5-6: a cached map file that exists but does not read is not "no map yet". Read as absent,
/// the node forgot the newest epoch it took and accepted an older map Turso still lists (a
/// restored database). The start stops on it instead.
#[test]
fn k5_6_a_map_file_that_does_not_read_is_listed_not_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let key = MapKey::generate(0);
    let maps = map(3, &key);
    let keys = vec![key.root_row(T0)];
    let rows: Vec<MapRow> = maps.iter().map(|(_, r)| r.clone()).collect();
    let s = MapState::load(
        "eu1",
        vec![key.pin(0)],
        false,
        Some(dir.path().to_path_buf()),
    );
    assert_eq!(s.judge(&keys, &rows, T0).took, Some(3), "setup");
    assert!(s.unreadable_state().is_empty(), "setup: everything reads");
    drop(s);
    // the file is damaged: a bad sector, a half-written copy
    std::fs::write(dir.path().join(MAP_FILE), b"{\"row\": tru").unwrap();
    let s = MapState::load(
        "eu1",
        vec![key.pin(0)],
        false,
        Some(dir.path().to_path_buf()),
    );
    let bad = s.unreadable_state();
    assert_eq!(
        bad.len(),
        1,
        "K5-6: an unreadable map file reads as no map: {bad:?}"
    );
    assert!(bad[0].contains(MAP_FILE), "{bad:?}");
    // the hazard the start stops on: with the memory gone an older epoch would be taken
    assert_eq!(s.memory(), None);
}

/// K5-6: map pins that exist but do not read are not "nothing pinned". Read as empty, a dev
/// build trusted the first root it saw again, so a Turso writer could pick the key that signs
/// the maps. Now no key is trusted until they read, and they are never written over.
#[test]
fn k5_6_map_pins_that_do_not_read_trust_no_new_root() {
    let dir = tempfile::tempdir().unwrap();
    let key = MapKey::generate(0);
    let maps = map(1, &key);
    let s = MapState::load("eu1", Vec::new(), true, Some(dir.path().to_path_buf()));
    assert_eq!(
        s.judge(&[key.root_row(T0)], &[maps[0].1.clone()], T0).took,
        Some(1),
        "setup: the first key is pinned"
    );
    drop(s);
    // only the pins remain, and they do not read
    std::fs::remove_file(dir.path().join(MAP_FILE)).unwrap();
    let _ = std::fs::remove_file(dir.path().join(MAP_KEYS_FILE));
    std::fs::write(dir.path().join(MAP_PINS_FILE), b"not json").unwrap();
    let s = MapState::load("eu1", Vec::new(), true, Some(dir.path().to_path_buf()));
    assert_eq!(
        s.unreadable_state().len(),
        1,
        "K5-6: unreadable pins are not listed"
    );
    let other = MapKey::generate(0);
    let r = s.judge(
        &[other.root_row(T0)],
        &[other.sign(&maps[0].0).unwrap()],
        T0,
    );
    assert_eq!(
        r.took, None,
        "K5-6: unreadable pins let another root be trusted on first use"
    );
    assert_eq!(
        std::fs::read(dir.path().join(MAP_PINS_FILE)).unwrap(),
        b"not json",
        "the unreadable pins were written over"
    );
}

/// ARCH27 K8 PATTERN (map POLL_ROWS 16 x MAX_BODY 1 MiB vs sqld's 10 MB): a poll read the newest
/// 16 rows whatever their size, up to 16 MiB of bodies, which sqld refuses (10 MB): every poll
/// failed and the node kept its old map for good. The poll's read stops at POLL_BUDGET of bodies,
/// newest first, the newest row always; a body over MAX_BODY arrives empty and counts nothing.
#[test]
fn k8_a_poll_of_big_maps_stays_under_sqld_s_answer_limit_and_reads_the_newest_first() {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch(
        "create table cluster_maps (cluster text not null, epoch integer not null, body text not \
         null, hash text not null, key_gen integer not null, sig text not null, created_at \
         integer not null, primary key (cluster, epoch));",
    )
    .unwrap();
    let big = MAX_BODY - 100;
    for epoch in 1..=20i64 {
        let len = if epoch == 18 { MAX_BODY + 1 } else { big };
        db.execute(
            "insert into cluster_maps values ('eu1', ?1, ?2, 'h', 0, 's', 0)",
            rusqlite::params![epoch, " ".repeat(len)],
        )
        .unwrap();
    }
    db.execute(
        "insert into cluster_maps values ('other', 99, ?1, 'h', 0, 's', 0)",
        rusqlite::params![" ".repeat(big)],
    )
    .unwrap();
    let read = |sql: &str, args: &[&dyn rusqlite::ToSql]| -> Vec<(i64, usize)> {
        let mut st = db.prepare(sql).unwrap();
        st.query_map(args, |r| {
            Ok((r.get::<_, i64>(1)?, r.get::<_, String>(2)?.len()))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    };
    let limit = MAX_BODY as i64;
    let budget = POLL_BUDGET.to_i64();
    let rows = read(&poll_maps_sql(), &[&limit, &"eu1", &budget]);
    let bodies: usize = rows.iter().map(|(_, n)| n).sum();
    assert!(
        bodies as u64 <= POLL_BUDGET.get(),
        "{bodies} bytes of bodies"
    );
    let epochs: Vec<i64> = rows.iter().map(|(e, _)| *e).collect();
    assert_eq!(epochs[0], 20, "the newest first: {epochs:?}");
    assert!(
        epochs.windows(2).all(|w| w[0] == w[1] + 1),
        "the newest in a row, none skipped: {epochs:?}"
    );
    assert!(
        epochs.contains(&18),
        "a body over MAX_BODY arrives (empty): {epochs:?}"
    );
    assert_eq!(
        rows.iter().find(|(e, _)| *e == 18).map(|(_, n)| *n),
        Some(0)
    );
    assert!(epochs.len() >= 6 && epochs.len() < POLL_ROWS, "{epochs:?}");
    // the old read: 16 rows, about 16 MiB of bodies, past sqld's answer limit
    let old = format!(
        "select cluster, epoch, case when length(body) <= ?1 then body else '' end as body from \
         cluster_maps where cluster = ?2 order by epoch desc limit {POLL_ROWS}"
    );
    let old_bodies: usize = read(&old, &[&limit, &"eu1"]).iter().map(|(_, n)| n).sum();
    assert!(
        old_bodies as u64 > azlin_proto::release::SQLD_MAX_RESPONSE_BYTES.get(),
        "{old_bodies}"
    );
    // small maps: all 16 newest, as before
    db.execute("update cluster_maps set body = '{}'", [])
        .unwrap();
    assert_eq!(
        read(&poll_maps_sql(), &[&limit, &"eu1", &budget]).len(),
        POLL_ROWS
    );
}

/// X-DELTA-EDGE T23 (E10a): a node whose clock is a year off (the chaos fault `clock_offset`, both
/// ways) holds epoch 3. The newest rows vanish from Turso, so that an older signed map is all a
/// poll lists, and a map signed by a key nobody vouched for comes in as epoch 4: the node
/// refuses the one as older and the other as forged and keeps epoch 3, whatever its clock says -
/// the decision is the chain's (epoch, hash, the pinned keys), not the time's. Control: a good
/// epoch 4, signed by the vouched key, is still taken at that clock, so the refusals are not a node
/// that refuses everything.
#[test]
fn x_delta_edge_a_node_whose_clock_is_a_year_off_keeps_its_epoch_and_refuses_an_older_and_a_forged_map(
) {
    const YEAR: i64 = 365 * 86_400;
    for offset in [-YEAR, 0, YEAR] {
        let now = T0 + offset;
        let dir = tempfile::tempdir().unwrap();
        let key = MapKey::generate(0);
        let maps = map(4, &key);
        let keys = vec![key.root_row(T0)];
        let rows: Vec<MapRow> = maps.iter().map(|(_, r)| r.clone()).collect();
        let s = MapState::load(
            "eu1",
            vec![key.pin(0)],
            false,
            Some(dir.path().to_path_buf()),
        );
        // epoch 3 was taken on a good day, then the clock jumped
        assert_eq!(s.judge(&keys, &rows[..3], T0).took, Some(3));
        // replayed: Turso lists only the older epochs
        let report = s.judge(&keys, &rows[..2], now);
        assert_eq!(
            report.took, None,
            "clock {offset:+}: an older map was taken"
        );
        assert_eq!(
            report.refused.first().map(|r| r.refusal.clone()),
            Some(Refusal::Older { held: 3 }),
            "clock {offset:+}: refused as older"
        );
        // forged: epoch 4 signed by a key nobody vouched for, beside the real history
        let thief = MapKey::generate(0);
        let forged = thief.sign(&maps[3].0).unwrap();
        let mut listed = rows[..3].to_vec();
        listed.push(forged);
        let report = s.judge(&keys, &listed, now);
        assert_eq!(
            report.took, None,
            "clock {offset:+}: a forged map was taken"
        );
        assert!(
            report.refused.iter().any(|r| r.refusal.alerts()),
            "clock {offset:+}: refused as forged: {:?}",
            report.refused
        );
        assert_eq!(
            s.current().map(|c| c.map.epoch),
            Some(3),
            "clock {offset:+}: the node kept its epoch"
        );
        // control: the good epoch 4 is taken at that clock
        assert_eq!(
            s.judge(&keys, &rows, now).took,
            Some(4),
            "clock {offset:+}: the node refuses a good map too"
        );
    }
}
