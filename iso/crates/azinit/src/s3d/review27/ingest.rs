//! REVIEW27 regression tests (REGRESS27): one per finding, each reproducing the failure on the code REVIEW27
//! read. A known open bug is `#[ignore = "RNN open: ..."]`; its fix lane removes the marker in the commit of the
//! fix. Index: iso/docs/REVIEW27-TESTS.md.
//!
//! The placed write and read (ingest.rs) on one store of 12 disks, as ingest_tests.rs runs them; for
//! R21 the 12 disks stand for three servers of a stage-1' map, the two others reached through a
//! test double of the shard RPCs, and the node's map cache is a double of [`Views`].

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use azlin_proto::placement::liveness::OutSet;
use azlin_proto::placement::map::{ClusterMap, Dc, Disk, DiskState, Rule, Server, VoterCount};
use azlin_proto::placement::names::MapHash;
use azlin_proto::placement::{pg_of, ServerId, DATA_SHARDS};
use azlin_proto::receipt::Receipt;
use azlin_proto::shard::{data_ranges, GetReply, GetShard, PutShard};
use bytes::Bytes;
use ed25519_dalek::SigningKey;

use super::{read_part, write_body, Placed, Shards, StoreShards, Views, Written};
use crate::s3d::cluster::shards::{get_reply, put_reply};
use crate::s3d::cluster::{NotStored, Wrote};
use crate::s3d::store::faults::{DiskFault, Faults};
use crate::s3d::store::shard::index::IndexConfig;
use crate::s3d::store::shard::reader::ReadConfig;
use crate::s3d::store::shard::{BurnInGate, DiskSpec, ShardConfig, ShardStore};
use crate::s3d::NodeError;
use azlin_proto::units::Millis;

const BUCKET: &str = "drive-a";
const NONCE: [u8; 32] = [9; 32];

fn key() -> SigningKey {
    SigningKey::from_bytes(&[1; 32])
}

fn label(disk: u32) -> String {
    format!("azlin-data{disk}")
}

/// A server of `servers` in its own datacenter each, `12 / servers` disks per server (disks
/// 1..=12 in order), every one signing with [`key`].
fn map(servers: u32, epoch: u64) -> ClusterMap {
    let rule = if servers == 1 {
        Rule::ONE_SERVER
    } else {
        Rule::THREE_DCS_ONE_SERVER
    };
    let mut m = azlin_proto::placement::fixture::first("test", rule, 0);
    m.epoch = epoch;
    for id in 1..=servers {
        m.dcs.push(Dc {
            id,
            name: format!("dc{id}"),
            metro: String::new(),
        });
        m.servers.push(Server {
            id,
            dc: id,
            name: format!("s{id}"),
            sign_pubkey: azlin_proto::b64(key().verifying_key().as_bytes()),
            cluster_addr: format!("127.0.0.1:{id}"),
            ..azlin_proto::placement::fixture::server(id, id)
        });
    }
    let per = 12 / servers;
    for id in 1..=12u32 {
        m.disks.push(Disk {
            id,
            server: (id - 1) / per + 1,
            tag: format!("t{id}"),
            capacity_gb: 16_000,
            state: DiskState::In,
            weight_milli: 1000,
        });
    }
    m.voters = VoterCount::at_most(m.eligible().count());
    m
}

/// Twelve disks in one shard store, as ingest_tests.rs opens them.
fn store(dir: &std::path::Path, faults: Arc<Faults>) -> Arc<ShardStore> {
    let specs = (1..=12)
        .map(|id| DiskSpec {
            id,
            dir: dir.join(label(id)),
            index: None,
            tag: format!("t{id}"),
        })
        .collect();
    let cfg = ShardConfig {
        volume_bytes: 64 << 20,
        preallocate: false,
        queue_bytes: 64 << 20,
        queue_wait: Duration::from_secs(2),
        read: ReadConfig {
            threads: 2,
            queue: 64,
            direct: false,
            ..ReadConfig::default()
        },
        index: IndexConfig { cache_kib: 1024 },
        burnin: BurnInGate::Off,
    };
    Arc::new(ShardStore::open(specs, key(), faults, cfg).unwrap())
}

fn body(len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len];
    blake3::Hasher::new()
        .update(b"review27 ingest body")
        .finalize_xof()
        .fill(&mut out);
    out
}

fn stream(b: &[u8]) -> impl futures::Stream<Item = Result<Bytes, NodeError>> + Unpin {
    let pieces: Vec<Result<Bytes, NodeError>> = b
        .chunks(700_001)
        .map(|c| Ok(Bytes::copy_from_slice(c)))
        .collect();
    futures::stream::iter(pieces)
}

/// Writes `b` with the maps `views` gives (a fixed `Arc<Placed>`, or a map cache).
async fn write<T: Shards, V: Views + Clone>(
    t: &Arc<T>,
    views: V,
    b: &[u8],
) -> Result<Written, NodeError> {
    let limit = u32::try_from(b.len().div_ceil(4 << 20).max(1)).unwrap();
    write_body(
        t.clone(),
        views,
        BUCKET,
        NONCE,
        limit,
        stream(b),
        azlin_proto::units::ByteSize::tib(1),
    )
    .await
}

/// R20: a ranged read (AzDrive's one GET per file of a pack) asks only the data shard(s) holding
/// the range and waits for them with no deadline; a slow or hung local data disk (SCSI retries
/// for minutes, a disk the latency monitor has not drained yet) holds every such GET for as long
/// as the disk takes, although four other shards would answer at once. Fixed by 4d9e5c8e (the
/// range waits `RANGE_FAST`, 1 s, then the chunk is read whole from any 4 shards).
#[tokio::test]
async fn r20_a_ranged_read_does_not_wait_out_a_hung_data_disk() {
    let dir = tempfile::tempdir().unwrap();
    let faults = Arc::new(Faults::default());
    let shards = Arc::new(StoreShards {
        me: 1,
        store: store(dir.path(), faults.clone()),
        cluster: None,
    });
    let view = Arc::new(Placed::new(map(1, 1), &OutSet::default()));
    let b = body(3 << 20);
    let w = write(&shards, view.clone(), &b).await.unwrap();
    let c = &w.chunks[0];
    let p = view.check.placer().place(pg_of(&c.id)).unwrap();
    let (from, len) = (1000usize, 5000usize);
    // every data shard the range lies in is on a disk that answers after 12 s
    for r in data_ranges(c.len, DATA_SHARDS as u8, from as u32, len as u32) {
        faults.set(
            &label(p.disks[usize::from(r.pos)]),
            DiskFault {
                slow_io_ms: Some(Millis::new(12_000)),
                ..Default::default()
            },
        );
    }
    let started = Instant::now();
    let got = tokio::time::timeout(
        Duration::from_secs(5),
        read_part(&shards, &view, c, from, len),
    )
    .await;
    assert!(
        got.is_ok(),
        "R20: a ranged read of 5,000 bytes waited {:?} for one slow data disk instead of reading \
         around it",
        started.elapsed()
    );
    let bytes = got.unwrap().unwrap();
    assert_eq!(&bytes[..], &b[from..from + len]);
}

/// The shard RPCs of a stage-1' node whose peers (servers 2 and 3) published map epoch 2 while
/// this node still writes under epoch 1: they refuse every older put with `StaleMap`, as
/// cluster/shards.rs does. All twelve disks are in one local store; this node is server 1.
struct PeersAhead {
    store: Arc<ShardStore>,
    /// The map the peers hold: the same layout at epoch 2.
    newer: Arc<Placed>,
    /// The disks that answered `StaleMap`.
    stale: Mutex<HashSet<u32>>,
}

impl Shards for PeersAhead {
    async fn put(&self, server: ServerId, req: PutShard, payload: Bytes) -> Wrote<Receipt> {
        if server != 1 && req.epoch < self.newer.epoch() {
            self.stale.lock().unwrap().insert(req.disk);
            return Wrote::NotStored(NotStored::StaleMap {
                epoch: self.newer.epoch(),
                hash: MapHash::from_bytes([2; 48]),
            });
        }
        Wrote::here(put_reply(self.store.put(&req, payload).await))
    }

    async fn get(&self, _server: ServerId, req: GetShard) -> Result<(GetReply, Bytes), String> {
        get_reply(self.store.get(req.disk, &req.key, req.range).await)
    }
}

/// This node's map cache: epoch 1 until a write tells it a peer holds a newer epoch
/// ([`Views::saw_newer`]), then the peers' epoch 2, fetched at once.
#[derive(Clone)]
struct Cache {
    old: Arc<Placed>,
    newer: Arc<Placed>,
    fetched: Arc<AtomicBool>,
}

impl Views for Cache {
    fn view(&self) -> Option<Arc<Placed>> {
        Some(if self.fetched.load(Ordering::Relaxed) {
            self.newer.clone()
        } else {
            self.old.clone()
        })
    }

    fn saw_newer(&self, epoch: u64) -> bool {
        if epoch <= self.newer.epoch() {
            self.fetched.store(true, Ordering::Relaxed);
        }
        true
    }

    fn dispute(&self) -> Option<azlin_proto::placement::sign::Dispute> {
        None
    }
}

/// R21: a write takes one map view for its whole body and lands `StaleMap` in the "other answer"
/// arm: the disk is counted dead and the position goes to substitutes, which answer `StaleMap`
/// too, until the position runs out of disks. For up to 30 s after every map publish (the poll
/// interval), a node that has not polled yet fails its writes with 503; design §3.4 says to
/// fetch the newer map and resend the positions that moved. Fixed by d81de066 (the write takes
/// its map from [`Views`] per chunk; a chunk refused for a stale map is written again under the
/// newer one).
#[tokio::test]
async fn r21_a_stale_map_answer_refreshes_the_map_instead_of_failing_the_write() {
    let dir = tempfile::tempdir().unwrap();
    let old = Arc::new(Placed::new(map(3, 1), &OutSet::default()));
    let peers = Arc::new(PeersAhead {
        store: store(dir.path(), Arc::new(Faults::default())),
        newer: Arc::new(Placed::new(map(3, 2), &OutSet::default())),
        stale: Mutex::new(HashSet::new()),
    });
    let b = body(4 << 20);
    let id = azlin_proto::ingest::chunk_id(&NONCE, 0, 0);
    let pg = pg_of(&id);
    let home = old.check.placer().place(pg).unwrap();
    assert_eq!(
        peers.newer.check.placer().place(pg).unwrap().disks,
        home.disks,
        "setup: epoch 2 places the chunk where epoch 1 does"
    );
    let cache = Cache {
        old: old.clone(),
        newer: peers.newer.clone(),
        fetched: Arc::new(AtomicBool::new(false)),
    };
    let w = write(&peers, cache.clone(), &b).await;
    assert!(
        w.is_ok(),
        "R21: the write failed because the peers hold a newer map ({} disks answered StaleMap and \
         were counted dead): {:?}",
        peers.stale.lock().unwrap().len(),
        w.as_ref().err()
    );
    let w = w.unwrap();
    assert!(
        !peers.stale.lock().unwrap().is_empty() && cache.fetched.load(Ordering::Relaxed),
        "setup: the peers refused the epoch-1 write and the cache fetched epoch 2"
    );
    for r in &w.receipts {
        assert_eq!(
            r.disk,
            home.disks[usize::from(r.pos)],
            "R21: position {} went to a substitute because its home answered StaleMap",
            r.pos
        );
    }
}

/// R21 (TESTREVIEW27 review27/ingest.rs:259): the newer map moves one position of the chunk; the
/// write resends that position to its new home under epoch 2, not to its old one or a
/// substitute. (The test above has epoch 2 place the chunk where epoch 1 does, so "resend the
/// positions that moved" went untested.)
#[tokio::test]
async fn r21_a_newer_map_that_moves_a_position_gets_the_shard_at_its_new_home() {
    let dir = tempfile::tempdir().unwrap();
    let old = Arc::new(Placed::new(map(3, 1), &OutSet::default()));
    let id = azlin_proto::ingest::chunk_id(&NONCE, 0, 0);
    let pg = pg_of(&id);
    let home = old.check.placer().place(pg).unwrap();
    let mut out = OutSet::default();
    out.disks.insert(home.disks[3]);
    let newer = Arc::new(Placed::new(map(3, 2), &out));
    let moved = newer.check.placer().place(pg).unwrap();
    assert_ne!(
        moved.disks[3], home.disks[3],
        "setup: epoch 2 moves position 3"
    );
    let peers = Arc::new(PeersAhead {
        store: store(dir.path(), Arc::new(Faults::default())),
        newer: newer.clone(),
        stale: Mutex::new(HashSet::new()),
    });
    let cache = Cache {
        old,
        newer,
        fetched: Arc::new(AtomicBool::new(false)),
    };
    let w = write(&peers, cache.clone(), &body(4 << 20))
        .await
        .expect("R21: the write failed under the newer map");
    assert!(
        cache.fetched.load(Ordering::Relaxed),
        "setup: the cache fetched epoch 2 (the peers refused epoch 1)"
    );
    let at3 = w
        .receipts
        .iter()
        .find(|r| r.pos == 3)
        .expect("position 3 was written");
    assert_eq!(
        at3.disk, moved.disks[3],
        "R21: position 3 was not resent to its new home (old home {})",
        home.disks[3]
    );
    // every position at its epoch-2 home; a disk both epochs place the same answers the resend
    // with the receipt it kept (epoch 1), which a commit takes (an older epoch is not refused)
    for r in &w.receipts {
        let p = usize::from(r.pos);
        assert_eq!(
            r.disk, moved.disks[p],
            "R21: position {p} is not at its epoch-2 home"
        );
        assert!(
            r.epoch == 2 || home.disks[p] == moved.disks[p],
            "R21: position {p} moved but kept its epoch-1 receipt"
        );
    }
}
