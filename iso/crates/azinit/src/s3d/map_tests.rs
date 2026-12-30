//! The node keeps the newest map it took, refuses forged and older ones, and trusts a map key
//! only when the root in node.toml vouches for it (or, in a dev build, the first root it saw).
use super::*;
use azlin_proto::placement::fixture::{
    dc, disk, first, map_key, map_key_of, root, root_of, server, vouched, vouched_by,
};
use azlin_proto::placement::map::{DiskState, GroupNumbers, LaterRelease, Rule, ServerState};
use azlin_proto::placement::names::MapHash;
use azlin_proto::placement::open::{open, open_seeds, Anchors, Seen};
use azlin_proto::placement::rows;
use azlin_proto::placement::sign::{Dispute, MapKey, Refusal, KEY_OVERLAP_SECS};

const T0: i64 = 1_760_000_000;

/// The first map: server 1 with 12 disks, and it is the seed.
fn founding() -> ClusterMap {
    let mut m = first("eu1", Rule::ONE_SERVER, T0);
    m.dcs.push(dc(1));
    m.servers.push(server(1, 1));
    m.disks.extend((1..=12).map(|id| disk(id, 1)));
    m.seeds = vec![1];
    m
}

fn map(epoch_count: u64, key: &MapKey) -> Vec<(ClusterMap, MapRow)> {
    let mut m = founding();
    let mut out = Vec::new();
    for _ in 0..epoch_count {
        out.push((m.clone(), key.sign(&m).unwrap()));
        m = m.successor(T0);
    }
    out
}

/// A release node that starts in `dir`; node.toml names the root of the fixtures.
fn node(dir: &Path) -> MapState {
    let root = Some(root().id());
    MapState::load("eu1", root, BuildKind::Release, Some(dir.to_path_buf()))
}

/// A dev node that starts in `dir`; node.toml names no root.
fn dev_node(dir: &Path) -> MapState {
    MapState::load("eu1", None, BuildKind::Dev, Some(dir.to_path_buf()))
}

/// Changes the map file in `dir`: a disk that gives back other bytes, or somebody who can write to it.
fn change_file(dir: &Path, change: impl FnOnce(&mut serde_json::Value)) {
    let file = dir.join(MAP_FILE);
    let mut doc = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    change(&mut doc);
    std::fs::write(&file, serde_json::to_vec(&doc).unwrap()).unwrap();
}

/// The database is put back to an older state (or its newest rows are deleted) while the node restarts: it keeps the map it took, and
/// says that the one listed is older.
#[test]
fn an_older_map_is_refused_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let key = map_key(0);
    let maps = map(3, &key);
    let keys = vec![vouched(&key, T0)];
    let rows: Vec<MapRow> = maps.iter().map(|(_, r)| r.clone()).collect();
    let s = node(dir.path());
    assert_eq!(s.judge(&keys, &rows, T0).took, Some(3));
    drop(s);
    // restarted; Turso lost epoch 3
    let s = node(dir.path());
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
    let key = map_key(0);
    let maps = map(3, &key);
    let keys = vec![vouched(&key, T0)];
    let rows: Vec<MapRow> = maps.iter().map(|(_, r)| r.clone()).collect();
    let s = node(dir.path());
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
    let reloaded = node(dir.path());
    assert_eq!(reloaded.current().map(|c| c.map.epoch), Some(3));
}

#[test]
fn a_forged_map_is_refused_and_the_node_keeps_the_one_it_has() {
    let dir = tempfile::tempdir().unwrap();
    let key = map_key(0);
    let maps = map(2, &key);
    let keys = vec![vouched(&key, T0)];
    let s = node(dir.path());
    s.judge(&keys, &[maps[0].1.clone()], T0);
    let thief = map_key_of(&root(), 0, 9);
    let forged = thief.sign(&maps[1].0).unwrap();
    let report = s.judge(&keys, &[forged], T0);
    assert_eq!(report.took, None);
    assert!(report.refused[0].refusal.alerts());
    assert_eq!(s.current().map(|c| c.map.epoch), Some(1));
}

/// K10 (BuildKind, TESTREVIEW27): without a root in node.toml a release node takes no map at all, and says that there is one it
/// cannot use. A dev node keeps the first root that vouches for a map key, also after a restart: the map of another one is refused.
#[test]
fn k10_only_a_dev_node_picks_its_root_itself() {
    let key = map_key(0);
    let keys = [vouched(&key, T0)];
    let rows = [map(1, &key).remove(0).1];
    let release = MapState::load("eu1", None, BuildKind::Release, None);
    let report = release.judge(&keys, &rows, T0);
    assert_eq!(report.took, None);
    assert_eq!(report.refused[0].refusal, Refusal::NoTrustedKey);
    assert_eq!(release.signed(), Known::NotKnown(Why::Unreadable));

    let dir = tempfile::tempdir().unwrap();
    // a row that names the good root and is not signed by it is no reason to keep that root
    let mut claimed = keys[0].clone();
    claimed.activated_at += 1;
    let dev = dev_node(dir.path());
    assert_eq!(dev.judge(&[claimed], &rows, T0).took, None);
    assert!(!dir.path().join(MAP_PINS_FILE).exists());
    assert_eq!(dev.judge(&keys, &rows, T0).took, Some(1));
    let theirs = root_of(2);
    let other = map_key_of(&theirs, 0, 1);
    let mut foreign = founding().successor(T0);
    foreign.root = theirs.id();
    let offered = [vouched_by(&theirs, &other, T0)];
    let rows = [other.sign(&foreign).unwrap()];
    let report = dev_node(dir.path()).judge(&offered, &rows, T0);
    assert_eq!(report.took, None, "the root that was seen first stays");
}

fn a_dispute() -> Dispute {
    Dispute {
        epoch: 2,
        since: T0,
        hashes: [[1; 48], [2; 48]].map(MapHash::from_bytes).into(),
    }
}

/// Two maps with the number 2, and what a node needs to see them.
struct TwoMaps {
    dir: tempfile::TempDir,
    keys: Vec<KeyRow>,
    key: MapKey,
    /// 1, 2, 3 of the operator.
    ours: Vec<(ClusterMap, MapRow)>,
    /// 2 with other addresses, signed by the same key.
    other: MapRow,
}

impl TwoMaps {
    fn new() -> TwoMaps {
        let key = map_key(0);
        let ours = map(3, &key);
        let mut other = ours[1].0.clone();
        other.operator = "Somebody else".into();
        TwoMaps {
            dir: tempfile::tempdir().unwrap(),
            keys: vec![vouched(&key, T0)],
            other: key.sign(&other).unwrap(),
            ours,
            key,
        }
    }

    fn row(&self, epoch: usize) -> MapRow {
        self.ours[epoch - 1].1.clone()
    }

    /// Map 4 on top of 3, with the word of the root key that 2 and 3 of the operator count.
    fn settled(&self) -> MapRow {
        let row = self.key.sign(&self.ours[2].0.successor(T0)).unwrap();
        let counts = [1, 2].map(|i| (self.ours[i].0.epoch, self.ours[i].1.hash_of_body()));
        root().settle(&row, counts.into()).unwrap()
    }

    /// A node that holds 2 and has then seen the other one in its place.
    fn in_dispute(&self) -> MapState {
        let s = node(self.dir.path());
        assert_eq!(s.judge(&self.keys, &[self.row(2)], T0).took, Some(2));
        assert_eq!(s.may_delete(), MayDelete::Yes);
        assert_eq!(s.judge(&self.keys, &[self.other.clone()], T0).took, None);
        s
    }
}

/// The row of map 2 was replaced for a while. RED when the node forgets that with the next poll or with a restart: then it takes map 3
/// and deletes what lies in the wrong place by it.
#[test]
fn a_dispute_is_remembered_after_its_row_is_deleted_and_after_a_restart() {
    let maps = TwoMaps::new();
    let mut s = maps.in_dispute();
    for _ in 0..2 {
        for rows in [vec![maps.row(2), maps.row(3)], vec![maps.row(3)]] {
            let report = s.judge(&maps.keys, &rows, T0);
            assert_eq!(report.took, None, "{:?}", report.refused);
            assert!(report.refused.iter().any(|r| r.refusal.alerts()));
        }
        let said = s.status().dispute.expect("the status names it");
        assert_eq!((said.epoch, said.hashes.len()), (2, 2));
        assert_eq!(s.may_delete(), MayDelete::No(said));
        // the map it has goes on
        assert_eq!(s.current().map(|c| c.map.epoch), Some(2));
        assert!(matches!(s.signed(), Known::Known(_)));
        s = node(maps.dir.path());
    }
    assert_eq!(s.judge(&maps.keys, &[maps.settled()], T0).took, Some(4));
    assert_eq!((s.dispute(), s.may_delete()), (None, MayDelete::Yes));
    assert_eq!(node(maps.dir.path()).may_delete(), MayDelete::Yes);
}

/// Whichever server leads, a file in the trash must get its whole time again after a dispute. RED when a server that saw nothing of the
/// dispute, or that was started again, does not know the moment from which the time counts anew, or when a later map moves it.
#[test]
fn every_node_knows_from_when_the_time_of_the_trash_counts_anew() {
    let maps = TwoMaps::new();
    let s = maps.in_dispute();
    assert_eq!(
        s.anew_from(),
        Some(T0),
        "it began with map 2 and never saw map 1"
    );
    let away = tempfile::tempdir().unwrap();
    let other = node(away.path());
    assert_eq!(other.judge(&maps.keys, &[maps.row(1)], T0).took, Some(1));
    assert_eq!(other.anew_from(), None);
    // map 5 is there as well when the two look again
    let fifth = maps.settled().parse().unwrap().successor(T0);
    let sixth = maps.key.sign(&fifth.successor(T0)).unwrap();
    let rows = [maps.settled(), maps.key.sign(&fifth).unwrap()];
    let took = T0 + 5 * 86_400;
    for (s, dir) in [(s, maps.dir.path()), (other, away.path())] {
        assert_eq!(s.judge(&maps.keys, &rows, took).took, Some(5));
        assert_eq!(s.judge(&maps.keys, &rows, took + 60).took, None);
        assert_eq!(
            s.judge(&maps.keys, &[sixth.clone()], took + 90).took,
            Some(6)
        );
        assert_eq!(s.anew_from(), Some(took));
        assert_eq!(node(dir).anew_from(), Some(took));
    }
}

/// A node takes the map that settles the dispute while its clock says 2100. RED when the trash is then kept until 2100, also after the
/// clock is right again. RED too when a clock that is behind moves the moment to before the dispute was settled.
#[test]
fn a_clock_that_was_ahead_does_not_keep_the_trash_for_good() {
    let maps = TwoMaps::new();
    let s = maps.in_dispute();
    let day = 86_400;
    let ahead = T0 + 80 * 365 * day;
    let row = maps.settled();
    assert_eq!(s.judge(&maps.keys, &[row.clone()], ahead).took, Some(4));
    assert_eq!(s.anew_from(), Some(ahead));
    let s = node(maps.dir.path());
    let rows = [row];
    for (now, from) in [
        (T0 + day, T0 + day),
        (T0 + 2 * day, T0 + day),
        (T0 - day, T0),
    ] {
        s.judge(&maps.keys, &rows, now);
        assert_eq!(s.anew_from(), Some(from), "{now}");
    }
    assert_eq!(node(maps.dir.path()).anew_from(), Some(T0));
}

/// RED when a node with a full disk goes on deleting, or when it never writes the dispute down.
#[test]
fn a_dispute_that_could_not_be_written_down_counts_and_is_written_at_the_next_poll() {
    let maps = TwoMaps::new();
    let file = maps.dir.path().join(MAP_FILE);
    let s = node(maps.dir.path());
    s.judge(&maps.keys, &[maps.row(2)], T0);
    let before = std::fs::read(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    s.judge(&maps.keys, &[maps.other.clone()], T0);
    assert!(file.is_dir(), "setup: the file could not be written");
    assert!(matches!(s.may_delete(), MayDelete::No(_)));
    std::fs::remove_dir(&file).unwrap();
    std::fs::write(&file, before).unwrap();
    s.judge(&maps.keys, &[maps.row(3)], T0);
    let again = node(maps.dir.path());
    assert!(matches!(again.may_delete(), MayDelete::No(_)));
    assert_eq!(again.current().map(|c| c.map.epoch), Some(2));
}

/// The copy of the map on the disk is damaged, and what the node remembers is left. RED when the dispute goes with the map, or when a
/// map that opened again without it ends the dispute.
#[test]
fn a_node_that_has_only_the_memory_of_its_map_knows_of_the_dispute() {
    let maps = TwoMaps::new();
    drop(maps.in_dispute());
    change_file(maps.dir.path(), |doc| doc["row"]["body"] = "{}".into());
    let s = node(maps.dir.path());
    assert!(matches!(s.held(), Held::OnlyMemory { .. }));
    assert!(matches!(s.may_delete(), MayDelete::No(_)));
    let report = s.judge(&maps.keys, &[maps.row(2), maps.row(3)], T0);
    assert_eq!(report.took, Some(2), "the same map again");
    assert!(matches!(s.may_delete(), MayDelete::No(_)));
    let again = node(maps.dir.path());
    assert!(matches!(again.held(), Held::Map(_)));
    assert!(matches!(again.may_delete(), MayDelete::No(_)));
}

/// The watcher pages for the events of the last 24 hours. RED when an open dispute is an event only once and the page ends by itself.
#[test]
fn an_open_dispute_is_an_event_again_and_again() {
    let maps = TwoMaps::new();
    let s = maps.in_dispute();
    let dispute = s.dispute().unwrap();
    let said = MapRefusal {
        epoch: 2,
        refusal: Refusal::Disputed { dispute },
    };
    let day = 86_400 / DISPUTE_AGAIN.to_i64();
    assert!(day >= 2, "more than once in the 24 hours of the watcher");
    // T0 was said by the poll already
    let new = |now: i64| s.is_new(&said, UnixSecs::new(now));
    assert!(!new(T0));
    assert!(new(T0 + DISPUTE_AGAIN.to_i64()));
    assert!(!new(T0 + DISPUTE_AGAIN.to_i64()));
    let old = MapRefusal {
        epoch: 1,
        refusal: Refusal::Older { held: 2 },
    };
    assert!(s.is_new(&old, UnixSecs::new(T0)));
    assert!(!s.is_new(&old, UnixSecs::new(T0 + DISPUTE_AGAIN.to_i64())));
}

/// TESTREVIEW27 map_tests.rs:125: every refusal's event kind, one row per variant (the match
/// below has no wildcard, so a new variant does not compile until it has its row). Forks and disputes,
/// forged signatures, keys that may not sign a map or not this one, older epochs, broken chains, burn-ins of a disk with data, disks and servers that
/// vanish, come back or change their keys, and numbers of the metadata groups' keys that go back page
/// (`map_refused`, which the watcher pages on); a map signed by a retired key, one whose hash
/// or row does not match, an unsigned row, no root yet, a key not trusted yet, a map newer than this program and a body that
/// does not parse only warn (`map`) - the node keeps the map it has, and the next epoch from a
/// trusted key replaces it.
#[test]
fn an_alerting_refusal_is_its_own_event_kind_for_the_watcher() {
    use azlin_proto::events::{EventClass, EventKind};
    let (disk, server) = (3, 2);
    let numbers = GroupNumbers::none_yet(0);
    let every = [
        Refusal::NoTrustedKey,
        Refusal::Unsigned,
        Refusal::UntrustedKey { key_gen: 4 },
        Refusal::BadSignature { key_gen: 0 },
        Refusal::RetiredKey { key_gen: 1 },
        Refusal::NotItsUse { key_gen: 1 },
        Refusal::OtherCluster,
        Refusal::NewerRelease {
            raised: LaterRelease::ClusterVersion(2),
        },
        Refusal::BadBody { why: "x".into() },
        Refusal::HashMismatch,
        Refusal::WrongRow { why: "x".into() },
        Refusal::OtherRoot,
        Refusal::Older { held: 3 },
        Refusal::AllGone { held: 3 },
        Refusal::Fork {
            held_hash: "a".into(),
            seen_hash: "b".into(),
        },
        Refusal::Disputed {
            dispute: a_dispute(),
        },
        Refusal::BadSettlement { why: "x".into() },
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
        Refusal::ServerBack { server },
        Refusal::DroppedServer { server },
        Refusal::OtherKeys { server },
        Refusal::OlderFormats { held: 2, seen: 1 },
        Refusal::LowerKeyNumbers {
            held: numbers,
            seen: numbers,
        },
        Refusal::DroppedKeyNumbers { group: 0 },
    ];
    for r in &every {
        let want = match r {
            Refusal::Fork { .. }
            | Refusal::Disputed { .. }
            | Refusal::BadSettlement { .. }
            | Refusal::BrokenChain { .. }
            | Refusal::Unsigned
            | Refusal::HashMismatch
            | Refusal::WrongRow { .. }
            | Refusal::BadSignature { .. }
            | Refusal::NotItsUse { .. }
            | Refusal::OtherCluster
            | Refusal::Older { .. }
            | Refusal::AllGone { .. }
            | Refusal::OtherRoot
            | Refusal::BadTransition { .. }
            | Refusal::DroppedDisk { .. }
            | Refusal::ServerBack { .. }
            | Refusal::DroppedServer { .. }
            | Refusal::OtherKeys { .. }
            | Refusal::OlderFormats { .. }
            | Refusal::LowerKeyNumbers { .. }
            | Refusal::DroppedKeyNumbers { .. } => EventKind::MapRefused,
            Refusal::NoTrustedKey
            | Refusal::UntrustedKey { .. }
            | Refusal::RetiredKey { .. }
            | Refusal::NewerRelease { .. }
            | Refusal::BadBody { .. } => EventKind::Map,
        };
        assert_eq!(event_kind(r), want, "{r:?}");
        assert_eq!(
            event_kind(r).class() == EventClass::Paged,
            r.alerts(),
            "{r:?}: the watcher pages exactly the refusals that alert"
        );
    }
}

/// The disk was full when the node first saw generation 1 of the map key, so its file of the map keys was not written. The next
/// poll offers the same two rows and writes it. An example of what follows when it does not: the node starts again, somebody has
/// deleted the row of generation 1 from the database, and generation 0, which was replaced, counts once more.
#[test]
fn a_map_key_that_could_not_be_written_down_is_written_at_the_next_poll() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(MAP_KEYS_FILE);
    let rows = [vouched(&map_key(0), T0), vouched(&map_key(1), T0 + 3_600)];
    let s = node(dir.path());
    std::fs::create_dir(&file).unwrap();
    assert_eq!(s.trust(&rows).newest(), Some(1));
    assert!(file.is_dir(), "setup: the file could not be written");
    std::fs::remove_dir(&file).unwrap();
    // the database shows less than before, and still nothing is forgotten
    assert_eq!(s.trust(&rows[..1]).newest(), Some(1));

    let again = node(dir.path());
    assert_eq!(again.unreadable_state(), Vec::<String>::new());
    assert_eq!(again.trust(&rows[..1]).newest(), Some(1));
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
    const YEAR: i64 = 365 * 86_400;
    let activated = T0 + 3_600;
    let retired_at = activated + KEY_OVERLAP_SECS;
    for (what, now) in [
        ("a clock a year behind", retired_at - YEAR),
        ("a clock two years behind", retired_at - 2 * YEAR),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (k0, k1) = (map_key(0), map_key(1));
        let keys = vec![vouched(&k0, T0), vouched(&k1, activated)];
        let maps = map(4, &k0);
        let rows: Vec<MapRow> = vec![
            maps[0].1.clone(),
            maps[1].1.clone(),
            k1.sign(&maps[2].0).unwrap(),
        ];
        let s = node(dir.path());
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
/// (written with the epoch, in the same file) and `accept_over` reads it. Through the start of a node on
/// the damaged file and `MapState::judge`: epoch 4 signed by the retired generation is refused with the
/// clock a year behind; the good epoch 4, signed by the generation that signs the chain, is taken. RED by
/// the memory written without its generation: epoch 4 is taken, signed by generation 0.
///
/// The database lists epoch 3 as well, the map that the memory is of. So the node has it whole again after that poll, and goes on with
/// it. It takes no other map for that.
#[test]
fn x_delta_node5_11_a_node_that_holds_only_the_memory_of_its_map_still_refuses_a_retired_generations_next_epoch(
) {
    const YEAR: i64 = 365 * 86_400;
    let activated = T0 + 3_600;
    let retired_at = activated + KEY_OVERLAP_SECS;
    let now = retired_at - YEAR;
    let dir = tempfile::tempdir().unwrap();
    let (k0, k1) = (map_key(0), map_key(1));
    let keys = vec![vouched(&k0, T0), vouched(&k1, activated)];
    let maps = map(4, &k0);
    let rows: Vec<MapRow> = vec![
        maps[0].1.clone(),
        maps[1].1.clone(),
        k1.sign(&maps[2].0).unwrap(),
    ];
    let load = || node(dir.path());
    // epoch 3, signed by generation 1, is taken and written down
    assert_eq!(load().judge(&keys, &rows, now).took, Some(3));
    // the disk changed under the node: the body of the cached row stops matching its hash
    change_file(dir.path(), |doc| doc["row"]["body"] = "{}".into());
    let s = load();
    assert!(s.current().is_none(), "only the memory of epoch 3 is left");
    assert_eq!(
        s.memory().map(|m| (m.epoch, m.key_gen)),
        Some((3, 1)),
        "the memory carries the generation that signed epoch 3"
    );
    // epoch 4 signed by the RETIRED generation 0, beside the real history
    let mut listed = rows.clone();
    listed.push(k0.sign(&maps[3].0).unwrap());
    let report = s.judge(&keys, &listed, now);
    assert_eq!(
        report.took,
        Some(3),
        "the same map counts again, and the retired generation's next epoch is not taken"
    );
    assert_eq!(s.memory().map(|m| (m.epoch, m.key_gen)), Some((3, 1)));
    assert!(
        report
            .refused
            .iter()
            .any(|r| r.epoch == 4 && r.refusal == Refusal::RetiredKey { key_gen: 0 }),
        "{:?}",
        report.refused
    );
    // control: the good epoch 4, signed by generation 1, is taken at that clock, also when nothing but the memory is left
    change_file(dir.path(), |doc| doc["row"]["body"] = "{}".into());
    let s = load();
    assert!(s.current().is_none(), "only the memory of epoch 3 is left");
    let mut good = rows.clone();
    good.push(k1.sign(&maps[3].0).unwrap());
    assert_eq!(s.judge(&keys, &good, now).took, Some(4));
    assert_eq!(
        s.memory().map(|m| (m.epoch, m.key_gen)),
        Some((4, 1)),
        "and the memory moves on with it"
    );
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
    let key = map_key(0);
    let maps = map(1, &key);
    let keys = vec![vouched(&key, T0)];
    let s = node(dir.path());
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
    let key = map_key(0);
    let maps = map(1, &key);
    let keys = vec![vouched(&key, T0)];
    let s = node(dir.path());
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
    let key = map_key(0);
    let maps = map(3, &key);
    let keys = vec![vouched(&key, T0)];
    let rows: Vec<MapRow> = maps.iter().map(|(_, r)| r.clone()).collect();
    let s = node(dir.path());
    assert_eq!(s.judge(&keys, &rows, T0).took, Some(3), "setup");
    assert!(s.unreadable_state().is_empty(), "setup: everything reads");
    drop(s);
    // the file is damaged: a bad sector, a half-written copy
    std::fs::write(dir.path().join(MAP_FILE), b"{\"row\": tru").unwrap();
    let s = node(dir.path());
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

/// K5-6: a root that a dev node kept and that does not read any more is not "none seen yet". Read as that, the node
/// kept the next root it saw, so a Turso writer could pick the key that signs
/// the maps. Now no key is trusted until the file reads, and it is never written over.
#[test]
fn k5_6_a_kept_root_that_does_not_read_is_replaced_by_no_other() {
    let dir = tempfile::tempdir().unwrap();
    let key = map_key(0);
    let row = map(1, &key).remove(0).1;
    let s = dev_node(dir.path());
    assert_eq!(
        s.judge(&[vouched(&key, T0)], &[row], T0).took,
        Some(1),
        "setup: the first root is kept"
    );
    drop(s);
    // only that file remains, and it does not read
    std::fs::remove_file(dir.path().join(MAP_FILE)).unwrap();
    std::fs::remove_file(dir.path().join(MAP_KEYS_FILE)).unwrap();
    std::fs::write(dir.path().join(MAP_PINS_FILE), b"not json").unwrap();
    let s = dev_node(dir.path());
    let bad = s.unreadable_state();
    assert_eq!(bad.len(), 1, "{bad:?}");
    let theirs = root_of(2);
    let other = map_key_of(&theirs, 0, 1);
    let mut foreign = founding();
    foreign.root = theirs.id();
    let offered = [vouched_by(&theirs, &other, T0)];
    let r = s.judge(&offered, &[other.sign(&foreign).unwrap()], T0);
    assert_eq!(r.took, None, "K5-6: another root was kept instead");
    assert_eq!(
        std::fs::read(dir.path().join(MAP_PINS_FILE)).unwrap(),
        b"not json",
        "the file that does not read was written over"
    );
}

/// A server that was taken out does not come back with its old row: not in the next map, not after a restart, and not when the
/// node's copy of the map is damaged and only its memory is left. The machine joins as a new server instead.
#[test]
fn a_removed_server_stays_removed() {
    let key = map_key(0);
    let keys = [vouched(&key, T0)];
    let mut with = founding();
    with.servers.push(server(2, 1));
    let mut without = with.successor(T0);
    without.servers[1].state = ServerState::Removed;
    let mut back = without.successor(T0);
    back.servers[1].state = ServerState::Member;
    let mut anew = without.successor(T0);
    anew.servers.push(server(3, 1));
    let sign = |m: &ClusterMap| key.sign(m).unwrap();
    for damaged in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let taken = [sign(&with), sign(&without)];
        assert_eq!(node(dir.path()).judge(&keys, &taken, T0).took, Some(2));
        if damaged {
            change_file(dir.path(), |doc| doc["row"]["body"] = "{}".into());
        }
        let s = node(dir.path());
        assert_eq!(s.current().is_none(), damaged);
        // the database lists the new map alone: the node knows by itself who was removed
        let report = s.judge(&keys, &[sign(&back)], T0);
        assert_eq!(report.took, None, "damaged {damaged}");
        let why: Vec<Refusal> = report.refused.into_iter().map(|r| r.refusal).collect();
        assert_eq!(why, [Refusal::ServerBack { server: 2 }]);
        let report = s.judge(&keys, &[sign(&anew)], T0);
        assert_eq!(report.took, Some(3), "{:?}", report.refused);
    }
}

/// "The cluster has no map" and "there is one, and it cannot be read here" are two answers to whoever asks for the map. Before, both
/// were none, and a program that hears none may write as if there were a single server.
#[test]
fn no_map_and_a_map_that_cannot_be_read_are_two_answers() {
    let dir = tempfile::tempdir().unwrap();
    let key = map_key(0);
    let keys = [vouched(&key, T0)];
    let row = map(1, &key).remove(0).1;
    let answers = |s: &MapState| {
        let (map, seeds) = (s.signed(), s.seeds());
        let word = |r: Known<Arc<Signed>>| r.map(|signed| signed.mark.number().get());
        assert_eq!(word(map.clone()), word(seeds));
        word(map)
    };
    let s = node(dir.path());
    assert_eq!(answers(&s), Known::NotKnown(Why::NoAnswer), "nobody asked");
    s.judge(&keys, &[], T0);
    assert_eq!(answers(&s), Known::NotThere);
    let mut cut = row.clone();
    cut.body.pop();
    s.judge(&keys, &[cut], T0);
    assert_eq!(answers(&s), Known::NotKnown(Why::Unreadable));
    s.judge(&keys, &[row], T0);
    assert_eq!(answers(&s), Known::Known(1));
    change_file(dir.path(), |doc| doc["row"]["body"] = "{}".into());
    let s = node(dir.path());
    assert_eq!(answers(&s), Known::NotKnown(Why::Unreadable));
}

/// What the node hands out is what an app takes: the map with a credential, the seeds without one.
#[test]
fn an_app_opens_what_the_node_hands_out() {
    let dir = tempfile::tempdir().unwrap();
    let key = map_key(0);
    let (map, row) = map(1, &key).remove(0);
    let s = node(dir.path());
    s.judge(&[vouched(&key, T0)], &[row], T0);
    let anchors = Anchors {
        root: root().id(),
        cluster: Some("eu1".into()),
    };
    let bytes = |handed: Known<Arc<Signed>>| match handed {
        Known::Known(signed) => signed.bytes.clone(),
        Known::NotThere | Known::NotKnown(_) => panic!("{handed:?}"),
    };
    let opened = open(&bytes(s.signed()), &anchors, &Seen::Never).unwrap();
    assert_eq!(opened.map, map);
    let list = open_seeds(&bytes(s.seeds()), &anchors, &opened.seen()).unwrap();
    assert_eq!(list.seeds[0].key, map.servers[0].link);
}

/// Somebody who can write to the disk changes the address of a server in the copy, and the hash in the memory beside it: at the start
/// the signature is checked again, so the node does not use it. The map of the database, which is the same one, is used again
/// although its key has ended in the meantime.
#[test]
fn a_copy_that_was_changed_on_the_disk_is_not_used() {
    let dir = tempfile::tempdir().unwrap();
    let (old, new) = (map_key(0), map_key(1));
    let row = map(1, &old).remove(0).1;
    let keys = [vouched(&old, T0)];
    let later = T0 + 10 * KEY_OVERLAP_SECS;
    assert_eq!(
        node(dir.path()).judge(&keys, &[row.clone()], T0).took,
        Some(1)
    );
    assert_eq!(
        node(dir.path()).current().map(|c| c.map.epoch),
        Some(1),
        "a copy that nobody touched is used"
    );
    change_file(dir.path(), |doc| {
        let body = row.body.replace("10.0.0.1", "10.0.0.9");
        let hash = azlin_proto::placement::names::MapHash::of(&body).to_string();
        doc["memory"]["hash"] = hash.clone().into();
        doc["row"]["hash"] = hash.into();
        doc["row"]["body"] = body.into();
    });
    assert!(node(dir.path()).current().is_none());
    // with its own hash back in the memory it is known which map it was
    change_file(dir.path(), |doc| {
        doc["memory"]["hash"] = row.hash.clone().into();
    });
    let s = node(dir.path());
    assert!(s.current().is_none());
    let keys = [vouched(&old, T0), vouched(&new, T0 + 1)];
    let report = s.judge(&keys, &[row], later);
    assert_eq!(report.took, Some(1), "{:?}", report.refused);
    assert!(s.current().is_some());
}

/// A row without a signature is no map of a careless operator: `azctl` writes none. Somebody else writes into the database, and the
/// operator is called.
#[test]
fn a_row_without_a_signature_pages() {
    let dir = tempfile::tempdir().unwrap();
    let key = map_key(0);
    let mut row = map(1, &key).remove(0).1;
    row.sig = String::new();
    let report = node(dir.path()).judge(&[vouched(&key, T0)], &[row], T0);
    let refusals: Vec<Refusal> = report.refused.into_iter().map(|r| r.refusal).collect();
    assert_eq!(refusals, [Refusal::Unsigned]);
    let kind = event_kind(&refusals[0]);
    assert_eq!(kind.class(), azlin_proto::events::EventClass::Paged);
}

/// The table of the maps, as the control database has it.
fn maps_table() -> rusqlite::Connection {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch(
        "create table cluster_maps (cluster text not null, epoch integer not null, body text not \
         null, hash text not null, key_gen integer not null, sig text not null, created_at \
         integer not null, primary key (cluster, epoch));",
    )
    .unwrap();
    db
}

fn insert(db: &rusqlite::Connection, row: &MapRow) {
    db.execute(
        "insert into cluster_maps values (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        rusqlite::params![
            row.cluster,
            row.epoch as i64,
            row.body,
            row.hash,
            row.key_gen,
            row.sig,
            row.created_at
        ],
    )
    .unwrap();
}

/// The page that a poll reads, from the highest number `top` down.
fn page(db: &rusqlite::Connection, top: i64) -> Vec<MapRow> {
    let mut statement = db.prepare(&poll_maps_sql()).unwrap();
    let args = rusqlite::params![MAX_BODY as i64, "eu1", POLL_BUDGET.to_i64(), top];
    let read = |r: &rusqlite::Row<'_>| {
        Ok(MapRow {
            cluster: r.get(0)?,
            epoch: r.get::<_, i64>(1)? as u64,
            body: r.get(2)?,
            hash: r.get(3)?,
            key_gen: r.get(4)?,
            sig: r.get(5)?,
            created_at: r.get(6)?,
        })
    };
    let rows = statement.query_map(args, read).unwrap();
    rows.map(Result::unwrap).collect()
}

/// Somebody writes 16 rows with high numbers into the database, and later 40. The newest 16 rows have no map then. The node finds the
/// new map below them, also when it lies more than two pages down: each look goes on where the last one stopped.
#[test]
fn sixteen_bad_rows_do_not_hide_the_good_map() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let key = map_key(0);
    let maps = map(4, &key);
    let keys = [vouched(&key, T0)];
    let db = maps_table();
    let s = node(dir.path());
    let look = || {
        runtime.block_on(async {
            let read = |top| {
                let rows = page(&db, top);
                async move { Ok::<_, String>(rows) }
            };
            let rows = s.read_maps(&keys, T0, read).await.unwrap();
            (rows.len(), s.judge(&keys, &rows, T0).took)
        })
    };
    let bad = |epoch: u64| MapRow {
        epoch,
        sig: String::new(),
        ..maps[0].1.clone()
    };
    insert(&db, &maps[0].1);
    assert_eq!(look(), (1, Some(1)));

    (901..=916).for_each(|epoch| insert(&db, &bad(epoch)));
    insert(&db, &maps[1].1);
    assert_eq!(look(), (18, Some(2)), "below one page of bad rows");

    // 56 bad rows lie above map 3 now, more than three pages
    (917..=956).for_each(|epoch| insert(&db, &bad(epoch)));
    insert(&db, &maps[2].1);
    let took: Vec<Option<u64>> = (0..3).map(|_| look().1).collect();
    assert_eq!(took, [None, None, Some(3)]);

    // a new map is found again from the top, and a look never reads more than two pages
    insert(&db, &maps[3].1);
    let looks: Vec<(usize, Option<u64>)> = (0..3).map(|_| look()).collect();
    assert_eq!(looks[2].1, Some(4), "{looks:?}");
    assert!(looks.iter().all(|(read, _)| *read <= 2 * rows::POLL_ROWS));

    // the rows are taken away: the first look sees the maps
    db.execute("delete from cluster_maps where epoch > 900", [])
        .unwrap();
    assert_eq!(look(), (4, None));
}

/// ARCH27 K8 PATTERN (map POLL_ROWS 16 x MAX_BODY 1 MiB vs sqld's 10 MB): a poll read the newest
/// 16 rows whatever their size, up to 16 MiB of bodies, which sqld refuses (10 MB): every poll
/// failed and the node kept its old map for good. The poll's read stops at POLL_BUDGET of bodies,
/// newest first, the newest row always; a body over MAX_BODY arrives empty and counts nothing.
#[test]
fn k8_a_poll_of_big_maps_stays_under_sqld_s_answer_limit_and_reads_the_newest_first() {
    let db = maps_table();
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
    let rows = read(&poll_maps_sql(), &[&limit, &"eu1", &budget, &FROM_THE_TOP]);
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
    assert!(
        epochs.len() >= 6 && epochs.len() < rows::POLL_ROWS,
        "{epochs:?}"
    );
    // the old read: 16 rows, about 16 MiB of bodies, past sqld's answer limit
    let page = rows::POLL_ROWS;
    let old = format!(
        "select cluster, epoch, case when length(body) <= ?1 then body else '' end as body from \
         cluster_maps where cluster = ?2 order by epoch desc limit {page}"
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
        read(&poll_maps_sql(), &[&limit, &"eu1", &budget, &FROM_THE_TOP]).len(),
        rows::POLL_ROWS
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
        let key = map_key(0);
        let maps = map(4, &key);
        let keys = vec![vouched(&key, T0)];
        let rows: Vec<MapRow> = maps.iter().map(|(_, r)| r.clone()).collect();
        let s = node(dir.path());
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
        let thief = map_key_of(&root(), 0, 9);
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

/// A server that cannot reach the database hears of the maps from the others. RED when a map that came that way is judged by weaker
/// rules, is lost with a restart, or sits in the answer for the last poll of the database.
#[test]
fn a_map_from_another_server_counts_like_one_of_the_database() {
    let maps = TwoMaps::new();
    let dir = tempfile::tempdir().unwrap();
    let s = node(dir.path());
    let offer = |row: &MapRow| s.offered(&maps.keys, row, T0);
    let took = |number: usize| {
        let (map, row) = &maps.ours[number - 1];
        Offered::Took(MapMemory::of(row, map).mark().unwrap())
    };
    assert_eq!(offer(&maps.row(1)), took(1));
    // it need not have seen the one between
    assert_eq!(offer(&maps.row(3)), took(3));
    assert_eq!(offer(&maps.row(3)), Offered::Same);
    assert_eq!(offer(&maps.row(1)), Offered::Older);
    assert_eq!(
        (s.dispute(), s.status().last_poll),
        (None, PollReport::default())
    );

    let mut forged = maps.settled();
    forged.body = forged.body.replace("\"operator\":\"", "\"operator\":\"X");
    assert!(matches!(
        offer(&forged),
        Offered::Refused(Refusal::BadSignature { .. })
    ));
    let mut elsewhere = maps.settled();
    elsewhere.cluster = "us1".into();
    assert_eq!(offer(&elsewhere), Offered::Refused(Refusal::OtherCluster));
    assert_eq!(s.current().map(|c| c.map.epoch), Some(3));
    // what it hands on is enough for a server that has nothing
    let next = tempfile::tempdir().unwrap();
    let after_a_restart = node(dir.path());
    let held = after_a_restart.current().unwrap();
    let there = node(next.path()).offered(&after_a_restart.key_rows(), &held.row, T0);
    assert_eq!(there, took(3));
}

/// Two servers hold two maps with one number, and neither of them needs the database to notice.
#[test]
fn a_second_map_from_another_server_opens_the_dispute() {
    let maps = TwoMaps::new();
    let s = node(maps.dir.path());
    assert!(matches!(
        s.offered(&maps.keys, &maps.row(2), T0),
        Offered::Took(_)
    ));
    let answer = s.offered(&maps.keys, &maps.other, T0);
    assert!(matches!(answer, Offered::Refused(_)), "{answer:?}");
    assert_eq!(s.dispute().map(|d| d.epoch), Some(2));
    assert!(matches!(
        node(maps.dir.path()).may_delete(),
        MayDelete::No(_)
    ));
}
