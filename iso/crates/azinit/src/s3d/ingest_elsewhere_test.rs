//! A read whose shards are not at home: a datacenter was dark during the write and serves again, the repair has not
//! been there yet, and something else fails.

use azlin_proto::ingest::{bucket_id, chunk_id};
use azlin_proto::placement::liveness::OutSet;
use azlin_proto::shard::ShardInfo;

use super::tests::{body, server_key, three_dcs, BUCKET};
use super::*;

const NONCE: [u8; 32] = [9; 32];
const CHUNKS: u32 = 16;
const LEN: usize = 4_000;
/// The datacenter that was dark during the write.
const DARK: u32 = 1;

/// How a server answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Server {
    Serves,
    /// It takes the question and never answers.
    Hangs,
}

/// Servers that keep what they are given. A disk in `broken` has nothing any more.
struct Keeps {
    /// Which server has which shard, on which disk.
    shards: Mutex<Vec<(ServerId, u32, ShardKey, Bytes)>>,
    broken: BTreeSet<u32>,
    hangs: BTreeSet<ServerId>,
    /// Every question, in order.
    asked: Mutex<Vec<(ServerId, u8)>>,
}

impl Shards for Keeps {
    async fn put(&self, server: ServerId, req: PutShard, payload: Bytes) -> Wrote<Receipt> {
        let receipt = Receipt {
            epoch: req.epoch,
            bucket: req.bucket,
            chunk: req.key.chunk,
            pos: req.key.pos,
            disk: req.disk,
            len: u32::try_from(payload.len()).unwrap(),
            blake3: req.blake3,
            sig: [0; 64],
        };
        let kept = (server, req.disk, req.key, payload);
        self.shards.lock().unwrap().push(kept);
        Wrote::Stored(receipt.signed(&server_key(server)))
    }

    async fn get(&self, server: ServerId, req: GetShard) -> Result<(GetReply, Bytes), String> {
        self.asked.lock().unwrap().push((server, req.key.pos));
        match self.serves(server) {
            Server::Hangs => std::future::pending().await,
            Server::Serves => {}
        }
        let shards = self.shards.lock().unwrap();
        let found = shards.iter().find(|(s, disk, key, _)| {
            *s == server && *key == req.key && !self.broken.contains(disk)
        });
        let Some((_, disk, _, bytes)) = found else {
            return Ok((GetReply::Missing, Bytes::new()));
        };
        let bytes = match req.range {
            None => bytes.clone(),
            Some((from, len)) => bytes.slice(from as usize..(from + len) as usize),
        };
        let info = ShardInfo {
            disk: *disk,
            bucket: 0,
            epoch: 1,
            k: DATA_SHARDS as u8,
            m: PARITY_SHARDS as u8,
            len: u32::try_from(bytes.len()).unwrap(),
            blake3: *blake3::hash(&bytes).as_bytes(),
            chunk_len: None,
            chunk_blake3: None,
            written_at: azlin_proto::units::UnixSecs::new(0),
            header_epoch: None,
        };
        Ok((GetReply::Found(info), bytes))
    }
}

impl Keeps {
    fn serves(&self, server: ServerId) -> Server {
        if self.hangs.contains(&server) {
            Server::Hangs
        } else {
            Server::Serves
        }
    }
}

/// Chunk `i`, written while [`DARK`] was dark: its shards lie 3 + 3 in the other two datacenters. The second value is
/// the view in which everybody serves again.
async fn written(i: u32) -> (Keeps, Placed, ChunkRef) {
    let mut map = three_dcs();
    // two servers in each datacenter
    map.servers.retain(|s| s.id % 3 != 0);
    map.disks.retain(|d| d.server % 3 != 0);
    map.set_rule(azlin_proto::placement::map::Rule::THREE_DCS_TWO_SERVERS);
    let mut skip = OutSet::default();
    skip.dcs.insert(DARK);
    let around = Arc::new(Placed::with_skip(map.clone(), &OutSet::default(), skip));
    let servers = Arc::new(Keeps {
        shards: Mutex::new(Vec::new()),
        broken: BTreeSet::new(),
        hangs: BTreeSet::new(),
        asked: Mutex::new(Vec::new()),
    });
    let id = chunk_id(&NONCE, 0, i);
    let data = Bytes::from(body(LEN));
    let written = write_chunk(&servers, &around, bucket_id(BUCKET), id, data).await;
    let (chunk, _) = written.expect("3 + 3 are saved");
    let shards = servers.shards.lock().unwrap().clone();
    assert_eq!(shards.len(), SHARDS, "setup: all six are there");
    let keeps = Keeps {
        shards: Mutex::new(shards),
        broken: BTreeSet::new(),
        hangs: BTreeSet::new(),
        asked: Mutex::new(Vec::new()),
    };
    (keeps, Placed::new(map, &OutSet::default()), chunk)
}

/// The places of the shards that are at home, and of those that are not.
fn places(servers: &Keeps, view: &Placed, chunk: &ChunkRef) -> (Vec<Place>, Vec<Place>) {
    let (_, placement) = view.placement(&chunk.id).unwrap();
    let shards = servers.shards.lock().unwrap();
    let all = shards.iter().map(|(server, disk, key, _)| Place {
        server: *server,
        disk: *disk,
        pos: key.pos,
    });
    all.partition(|p| placement.disks[usize::from(p.pos)] == p.disk)
}

#[derive(Debug, Clone, Copy)]
struct Place {
    server: ServerId,
    disk: u32,
    pos: u8,
}

/// A read must not ask one server twice for one shard: a chunk that is broken for good would make a storm.
fn nobody_was_asked_twice(servers: &Keeps) {
    let mut asked = servers.asked.lock().unwrap().clone();
    let all = asked.len();
    asked.sort_unstable();
    asked.dedup();
    assert_eq!(asked.len(), all, "a server was asked twice for one shard");
}

/// The datacenter serves again, the two shards that belong there still lie in the other two, and one disk elsewhere has
/// failed. Five shards can be read. RED when a read asks only the servers of each position's first candidates: it finds
/// three. iso/mutants/READ-ELSEWHERE.patch takes the other servers out.
#[tokio::test(start_paused = true)]
async fn a_read_finds_the_shards_that_were_written_around_a_dark_datacenter() {
    for i in 0..CHUNKS {
        let (mut servers, view, chunk) = written(i).await;
        let (home, away) = places(&servers, &view, &chunk);
        assert_eq!((home.len(), away.len()), (4, 2), "setup: chunk {i}");
        let (pg, placement) = view.placement(&chunk.id).unwrap();
        for p in &away {
            let first = view.first_servers(pg, &placement, p.pos);
            assert!(!first.contains(&p.server), "setup: chunk {i}, {p:?}");
        }
        servers.broken.insert(home[0].disk);
        let servers = Arc::new(servers);
        let whole = read_chunk(&servers, &view, &chunk).await;
        assert_eq!(whole.expect("five can be read"), body(LEN), "chunk {i}");
        nobody_was_asked_twice(&servers);
        // and a part of it, in every quarter
        for from in (0..LEN).step_by(LEN / 4) {
            let part = read_part(&servers, &view, &chunk, from, 100).await;
            assert_eq!(part.unwrap(), &body(LEN)[from..from + 100], "chunk {i}");
        }
    }
}

/// The same, and instead of a broken disk a whole server hangs that nobody counts as down yet. The other servers have
/// enough, so the read must not wait for it. RED when they are asked one after the other, or only after it has failed.
#[tokio::test(start_paused = true)]
async fn a_server_that_hangs_does_not_hold_up_the_ones_that_have_the_shards() {
    for i in 0..CHUNKS {
        let (mut servers, view, chunk) = written(i).await;
        let (home, away) = places(&servers, &view, &chunk);
        // a server of a datacenter that was not dark, with the fewest shards: at least four are left elsewhere
        let on = |server: ServerId| {
            let all = home.iter().chain(&away);
            all.filter(|p| p.server == server).count()
        };
        let one = home.iter().map(|p| p.server).min_by_key(|s| on(*s));
        let one = one.unwrap();
        assert!(on(one) <= 2, "setup: chunk {i}");
        servers.hangs.insert(one);
        let servers = Arc::new(servers);
        let began = tokio::time::Instant::now();
        let read =
            tokio::time::timeout(Duration::from_secs(5), read_chunk(&servers, &view, &chunk));
        let read = read.await.unwrap_or_else(|_| panic!("chunk {i} waits"));
        assert_eq!(read.expect("four can be read"), body(LEN), "chunk {i}");
        assert!(began.elapsed() <= HEDGE_AFTER * 3, "chunk {i}");
        nobody_was_asked_twice(&servers);
    }
}

/// The datacenter that came back takes questions and does not answer, and one disk elsewhere has failed. RED when the
/// other servers are asked only once the first ones have failed: that takes 30 seconds, and an app waits 20.
#[tokio::test(start_paused = true)]
async fn homes_that_hang_do_not_hold_up_the_shards_that_lie_elsewhere() {
    for i in 0..CHUNKS {
        let (mut servers, view, chunk) = written(i).await;
        let (home, _) = places(&servers, &view, &chunk);
        servers.broken.insert(home[0].disk);
        let dark = view.members.iter().filter(|(_, dc)| *dc == DARK);
        servers.hangs = dark.map(|(server, _)| *server).collect();
        let servers = Arc::new(servers);
        let read = read_chunk(&servers, &view, &chunk);
        let read = tokio::time::timeout(Duration::from_secs(5), read).await;
        let read = read.unwrap_or_else(|_| panic!("chunk {i} waits"));
        assert_eq!(read.expect("five can be read"), body(LEN), "chunk {i}");
        nobody_was_asked_twice(&servers);
    }
}

/// All four shards at home answer, and one of them is wrong although it matches its own hash. The right ones that are
/// missing lie elsewhere. RED when the second round, the one over all six, asks only the first candidates.
#[tokio::test(start_paused = true)]
async fn a_wrong_shard_at_home_is_read_around_with_the_ones_that_lie_elsewhere() {
    for i in 0..CHUNKS {
        let (servers, view, chunk) = written(i).await;
        let (home, _) = places(&servers, &view, &chunk);
        for (_, disk, _, bytes) in servers.shards.lock().unwrap().iter_mut() {
            if *disk == home[0].disk {
                *bytes = Bytes::from(vec![0xa5; bytes.len()]);
            }
        }
        let servers = Arc::new(servers);
        let read = read_chunk(&servers, &view, &chunk).await;
        assert_eq!(read.expect("five are right"), body(LEN), "chunk {i}");
    }
}

/// Only three shards are left. RED when this is anything else than "unavailable", which an app hears as "too few", or
/// when the read does not come to an end.
#[tokio::test(start_paused = true)]
async fn a_chunk_with_three_shards_left_is_unavailable() {
    for i in 0..CHUNKS {
        let (mut servers, view, chunk) = written(i).await;
        let (home, away) = places(&servers, &view, &chunk);
        servers
            .broken
            .extend([home[0].disk, home[1].disk, away[0].disk]);
        let servers = Arc::new(servers);
        match read_chunk(&servers, &view, &chunk).await {
            Err(NodeError::Unavailable(why)) => {
                assert!(why.contains("3 of 6 shards readable"), "{why}");
            }
            other => panic!("chunk {i}: {other:?}"),
        }
        nobody_was_asked_twice(&servers);
    }
}

/// Nothing failed, so four shards are at home, and no other server has to be asked. RED when every read goes to all.
#[tokio::test(start_paused = true)]
async fn a_read_that_finds_enough_at_home_asks_nobody_else() {
    for i in 0..CHUNKS {
        let (servers, view, chunk) = written(i).await;
        let (pg, placement) = view.placement(&chunk.id).unwrap();
        let servers = Arc::new(servers);
        let read = read_chunk(&servers, &view, &chunk).await;
        assert_eq!(read.unwrap(), body(LEN), "chunk {i}");
        for (server, pos) in servers.asked.lock().unwrap().iter() {
            let first = view.first_servers(pg, &placement, *pos);
            assert!(first.contains(server), "chunk {i}: {server} for {pos}");
        }
    }
}
