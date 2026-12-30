//! A cluster that grows from one server to six, in one process: every server has its own log, its own copy of the
//! metadata, its own keys and its own port, and they speak over real links. What is asked is always the same: does each
//! server of the map know what was saved, whether it votes or not, and does one that is no part of it say so?

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use azlin_mesh::Id;
use azlin_proto::ingest::chunk_id;
use azlin_proto::keys::Seed;
use azlin_proto::outcome::Read;
use azlin_proto::placement::map::VoterCount;
use azlin_proto::placement::pg_of;
use azlin_proto::raft::{
    ChunkRef, ObjectMeta, Proof, QuotaCheck, RaftRequest, RaftResponse, StoredBytes, PROTOCOL,
};
use azlin_proto::rpc;
use azlin_regbase::LeaderTime;
use azlin_seams::Span;
use azlin_timeguard::{Stamp, Sure, VoterSays};
use bytes::Bytes;
use hyper::StatusCode;
use openraft::raft::{AppendEntriesRequest, AppendEntriesResponse};
use openraft::{BasicNode, CommittedLeaderId, Entry, EntryPayload, LogId, Vote};
use tokio::time::Instant;

use super::clock::stamps::NotSigned;
use super::clock::testing::{
    keeper, tick, wait_until_certain, word_of, Clock, World, DAY, FAR_AHEAD,
};
use super::clock::TimeKeeper;
use super::tests::put;
use super::{
    network, Earlier, Group, HandedOver, NotAppended, OwnCopy, ProposeError, RaftNode, TypeConfig,
    Voters, VotersStay,
};
use crate::s3d::cluster::net::id_of;
use crate::s3d::cluster::{bind, serve, Client, ControlPlane, Net, Peer, RpcHandler};
use crate::s3d::control::Control;
use crate::s3d::meta::{LogStore, StateMachine};
use crate::s3d::pg::budget::Budgets;
use crate::s3d::pg::check::Catalog;
use crate::s3d::pg::tests::{chunk, write, Chunk, Stage0};
use crate::s3d::pg::unsaved::Freshness;
use crate::s3d::placed::MetaCatalog;

/// Longer than anything here takes. Nothing waits for it unless something is wrong.
const SOON: Duration = Duration::from_secs(60);
/// Later than any shard the tests write, so none counts as young.
const NOW: i64 = 4_000_000_000;

/// What a server answers to the others.
struct Answers {
    id: u64,
    raft: Arc<RaftNode>,
    away: AtomicBool,
}

impl Answers {
    async fn answer(&self, path: &str, body: &[u8]) -> Option<Vec<u8>> {
        match path {
            "/raft/append" => {
                let answer = self.raft.append(rpc::decode(body).ok()?).await.ok()?;
                Some(rpc::encode(&answer))
            }
            "/raft/vote" => {
                let answer = self.raft.vote(rpc::decode(body).ok()?).await.ok()?;
                Some(rpc::encode(&answer))
            }
            "/raft/snapshot" => {
                let raft = self.raft.handle()?;
                let answer = raft.install_snapshot(rpc::decode(body).ok()?).await.ok()?;
                Some(rpc::encode(&answer))
            }
            "/rpc/ping" => {
                let ping = self.raft.ping(self.id, "1.0.0".into(), true, false);
                Some(rpc::encode(&ping))
            }
            _ => None,
        }
    }
}

impl RpcHandler for Answers {
    fn handle(
        &self,
        _: Peer,
        _: String,
        path: String,
        _: http::HeaderMap,
        body: Bytes,
    ) -> Pin<Box<dyn Future<Output = (StatusCode, Bytes)> + Send + '_>> {
        Box::pin(async move {
            if self.away.load(Ordering::SeqCst) {
                return (StatusCode::SERVICE_UNAVAILABLE, Bytes::new());
            }
            match self.answer(&path, &body).await {
                Some(answer) => (StatusCode::OK, Bytes::from(answer)),
                None => (StatusCode::INTERNAL_SERVER_ERROR, Bytes::new()),
            }
        })
    }
}

struct Server {
    id: u64,
    link: Id,
    addr: String,
    net: Net,
    client: Arc<Client>,
    raft: Arc<RaftNode>,
    sm: StateMachine,
    answers: Arc<Answers>,
    dir: tempfile::TempDir,
}

impl Server {
    /// A server with an empty log, which knows nobody yet.
    async fn start(id: u64) -> Server {
        Server::with_clocks(id, TimeKeeper::of_this_server(id)).await
    }

    /// The same with the clocks of a test.
    async fn with_clocks(id: u64, time: Arc<TimeKeeper>) -> Server {
        Server::in_folder(id, time, tempfile::tempdir().unwrap()).await
    }

    /// A server that starts with what lies in `dir`, at an address of its own.
    async fn in_folder(id: u64, time: Arc<TimeKeeper>, dir: tempfile::TempDir) -> Server {
        crate::util::install_crypto_provider();
        let seed = Seed::generate();
        let listener = bind("127.0.0.1:0".parse().unwrap()).await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let net = Net::new(&seed).unwrap();
        net.begin(ControlPlane::Answered);
        let control = Control::new(
            i64::try_from(id).unwrap(),
            None,
            None,
            seed.box_key(),
            Duration::from_secs(10),
            86_400,
        );
        let client = Arc::new(Client::new(Arc::new(control), Some(net.clone())));
        let factory = network::Factory {
            client: client.clone(),
            sends: network::SnapshotSends::new(Arc::new(Budgets::unlimited())),
        };
        let log = LogStore::open(&dir.path().join("raft.db")).unwrap();
        let sm =
            StateMachine::open(&dir.path().join("meta.db"), &dir.path().join("snapshots")).unwrap();
        let config = RaftNode::config(true);
        let raft = RaftNode::start_with(id, config, factory, log, sm.clone(), time)
            .await
            .unwrap();
        let answers = Arc::new(Answers {
            id,
            raft: raft.clone(),
            away: AtomicBool::new(false),
        });
        let handler: Arc<dyn RpcHandler> = answers.clone();
        tokio::spawn(serve(listener, Some(net.clone()), handler));
        Server {
            id,
            link: id_of(&seed),
            addr,
            net,
            client,
            raft,
            sm,
            answers,
            dir,
        }
    }

    /// The metadata as the repair of this server asks it.
    fn metadata(&self) -> MetaCatalog {
        MetaCatalog::of(
            self.id,
            self.sm.clone(),
            self.raft.clone(),
            self.client.clone(),
        )
    }

    /// It answers nobody from now on, or it does again.
    fn goes_away(&self, away: bool) {
        self.answers.away.store(away, Ordering::SeqCst);
    }
}

/// Every server knows every other one: its key, its address.
fn introduce(servers: &[Server]) {
    let listed: Vec<(u64, Id)> = servers.iter().map(|s| (s.id, s.link)).collect();
    let addrs: Vec<(u64, String)> = servers.iter().map(|s| (s.id, s.addr.clone())).collect();
    for server in servers {
        let at = servers
            .iter()
            .map(|s| (s.addr.parse::<SocketAddr>().unwrap().ip(), s.link));
        server.net.nodes().set(listed.clone(), at.collect());
        *server.client.addr_override.write().unwrap() = addrs.iter().cloned().collect();
    }
}

/// The group that a map with these servers gives: as many voters as it can have, the lowest numbers first.
fn group(servers: &[Server]) -> Group {
    let voters = VoterCount::at_most(servers.len()).count();
    let voters = servers.iter().take(voters).map(|s| s.id).collect();
    let all = servers.iter().map(|s| (s.id, BasicNode::new(&s.addr)));
    Group::new(voters, all.collect()).unwrap()
}

/// Asks again and again until `done`.
async fn until<F: Future<Output = bool>>(what: &str, done: impl Fn() -> F) {
    let deadline = Instant::now() + SOON;
    while !done().await {
        assert!(Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn leader(servers: &[Server]) -> &Server {
    let deadline = Instant::now() + SOON;
    loop {
        for server in servers {
            if server.raft.is_leader().await {
                return server;
            }
        }
        assert!(Instant::now() < deadline, "no leader");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The leader's loop, faster: it makes the group `want` and tries again as long as something is missing.
async fn becomes(servers: &[Server], want: &Group) {
    let deadline = Instant::now() + SOON;
    loop {
        let raft = &leader(servers).await.raft;
        let done = raft.change_membership(want).await;
        if done.is_ok() && raft.is_made_of(want) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the group is not {want}: {done:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Server 1 alone, which leads.
async fn first() -> Vec<Server> {
    let servers = vec![Server::start(1).await];
    introduce(&servers);
    let alone = group(&servers).voting();
    servers[0].raft.initialize(alone).await.unwrap();
    leader(&servers).await;
    servers
}

/// One more server, which every other one knows.
async fn one_more(servers: &mut Vec<Server>) {
    let id = u64::try_from(servers.len()).unwrap() + 1;
    servers.push(Server::start(id).await);
    introduce(servers);
}

/// Saves a file of one chunk, number `n`, and says which chunk that is.
async fn save(servers: &[Server], n: u8) -> Chunk {
    let nonce = [n; 32];
    let id = chunk_id(&nonce, 0, 0);
    let quota = QuotaCheck::Enforce(StoredBytes(u64::MAX));
    let open = RaftRequest::SessionOpen {
        bucket: "b".into(),
        session: [n; 16],
        nonce,
        reserved: 100,
        chunk_limit: 1,
        ttl_secs: 3600,
        at: 10,
        quota,
        replaces: None,
    };
    let commit = RaftRequest::Commit {
        bucket: "b".into(),
        key: format!("file {n}"),
        meta: ObjectMeta {
            size: azlin_proto::units::ByteSize::new(100),
            etag: "e".into(),
            created_at: 11,
            chunks: vec![ChunkRef::placed(id, 100, [1; 32], 7)],
            ..Default::default()
        },
        if_match: None,
        if_none_match_any: false,
        quota,
        proof: Proof {
            session: [n; 16],
            object: 0,
            receipts: Vec::new(),
            missing: Vec::new(),
            shards: Vec::new(),
            checked: true,
        },
    };
    let raft = &leader(servers).await.raft;
    let opened = raft.propose_to_log(open).await;
    assert!(matches!(opened, Ok(RaftResponse::Ok)), "{n}: {opened:?}");
    let saved = raft.propose_to_log(commit).await;
    assert!(
        matches!(saved, Ok(RaftResponse::Written { .. })),
        "{n}: {saved:?}"
    );
    Chunk {
        id,
        pg: pg_of(&id),
        ..chunk(u32::from(n))
    }
}

/// How many shards the repair of `server` makes anew when one of the six of `saved` is missing.
async fn rebuilt_by(server: &Server, saved: &Chunk) -> u64 {
    let stage = Stage0::new();
    write(&stage, saved, &[5]).await;
    stage.engine.set_catalog(Arc::new(server.metadata()));
    let report = stage.pass(NOW).await;
    report.healed.iter().map(|(_, h)| h.rebuilt).sum()
}

fn votes(server: &Server) -> Voters {
    server.raft.voters(&Earlier::Never)
}

/// RED when a server without a vote is left out of the group: it stays "not known" for ever, and its repair makes no
/// shard anew. iso/mutants/FOLLOWERS-LEFT-OUT.patch leaves it out. RED too when the server that was taken out at the end
/// goes on saying that it is up to date, or that a file which was saved since is not there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_server_of_the_map_has_its_own_copy_whether_it_votes_or_not() {
    let mut servers = first().await;
    for n in 2..=6u8 {
        let before = save(&servers, n).await;
        one_more(&mut servers).await;
        let new = &servers[usize::from(n) - 1];
        // it is on the map and nobody has let it in: it says that it does not know, and not that nothing is there
        assert_eq!(new.raft.own_copy(), OwnCopy::NotKnown, "{n}");
        let asked = new.metadata().chunk(&before.id).await;
        assert!(matches!(asked, Read::Failed(_)), "{n}: {asked:?}");

        let want = group(&servers);
        becomes(&servers, &want).await;
        until("the new server is up to date", || async {
            new.raft.own_copy() == OwnCopy::UpToDate
                && new.metadata().freshness().await == Freshness::UpToDate
        })
        .await;
        assert_eq!(votes(new), Voters::Are(vec![want.voters().clone()]), "{n}");
        let asked = new.metadata().chunk(&before.id).await;
        assert!(matches!(asked, Read::Found(_)), "{n}: {asked:?}");
        assert_eq!(rebuilt_by(new, &before).await, 1, "{n}");
    }

    // the map takes server 6 out again
    let five = group(&servers[..5]);
    becomes(&servers[..5], &five).await;
    let since = save(&servers[..5], 7).await;
    let gone = &servers[5];
    until("server 6 says that it does not know", || async {
        gone.raft.own_copy() == OwnCopy::NotKnown
    })
    .await;
    let asked = gone.metadata().chunk(&since.id).await;
    assert!(matches!(asked, Read::Failed(_)), "{asked:?}");
    assert_eq!(gone.metadata().freshness().await, Freshness::MayBeBehind);
    for server in &servers {
        server.raft.shutdown().await;
    }
}

/// With two servers both vote until there is a map, and the first map leaves the vote to one of them. RED when the other
/// one is no member any more: it would go on with the copy it had.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_server_that_loses_its_vote_stays_in_the_group() {
    let mut servers = first().await;
    one_more(&mut servers).await;
    let all = servers.iter().map(|s| (s.id, BasicNode::new(&s.addr)));
    becomes(&servers, &Group::all_vote(all.collect()).unwrap()).await;
    becomes(&servers, &group(&servers)).await;
    let only_one = Voters::Are(vec![BTreeSet::from([1])]);
    until("server 2 has no vote", || async {
        votes(&servers[1]) == only_one
    })
    .await;
    let since = save(&servers, 1).await;
    until("server 2 knows what was saved since", || async {
        let asked = servers[1].metadata().chunk(&since.id).await;
        matches!(asked, Read::Found(_))
    })
    .await;
    for server in &servers {
        server.raft.shutdown().await;
    }
}

/// A server without a vote goes away. RED when a write, an entry of the newest protocol, a new server or the freshness
/// of another copy waits for it. RED too when a leader that never heard it lets it hold back the newest entries for good.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_server_without_a_vote_that_is_away_holds_up_nothing() {
    let mut servers = first().await;
    one_more(&mut servers).await;
    becomes(&servers, &group(&servers)).await;
    let first = servers[0].raft.clone();
    servers[1].goes_away(true);
    let started = Instant::now();
    save(&servers, 1).await;
    assert!(started.elapsed() < Duration::from_secs(5), "a write waited");
    assert!(first.speaks(PROTOCOL).await, "it said so before it went");
    let fresh = servers[0].metadata().freshness().await;
    assert_eq!(fresh, Freshness::UpToDate);

    // This leader has just been chosen and never heard server 2. It cannot know what that one reads, so until its next look at
    // the group it logs no entry of a newer protocol; then server 2 is out until it answers.
    {
        let _no_round_runs = first.words.round.lock().await;
        first.words.retain(&BTreeMap::new());
    }
    assert!(!first.speaks(PROTOCOL).await);
    let two = group(&servers);
    assert!(!first.is_made_of(&two), "there is something to do");
    let done = first.change_membership(&two).await;
    assert_eq!(done, Err(VotersStay::NoAnswer(vec![2])));
    assert!(first.speaks(PROTOCOL).await);
    save(&servers, 2).await;

    // server 2 stays away, and server 3 comes in
    let third = Server::start(3).await;
    servers.push(third);
    introduce(&servers);
    let all = servers.iter().map(|s| (s.id, BasicNode::new(&s.addr)));
    let three = Group::new([1].into(), all.collect()).unwrap();
    let done = first.change_membership(&three).await;
    assert_eq!(done, Err(VotersStay::NoAnswer(vec![2])));
    until("server 3 is up to date", || async {
        servers[2].metadata().freshness().await == Freshness::UpToDate
    })
    .await;

    // it is back
    servers[1].goes_away(false);
    becomes(&servers, &three).await;
    until("server 2 is up to date", || async {
        servers[1].metadata().freshness().await == Freshness::UpToDate
    })
    .await;
    for server in &servers {
        server.raft.shutdown().await;
    }
}

/// The leader's clock is `ahead[0]` seconds ahead, those of the two others `ahead[1]` and `ahead[2]`. The leader has heard that, and sends
/// the tick that ends the kept versions, by its own clock.
async fn tick_with_clocks(
    servers: &[Server],
    clocks: &[Arc<Clock>],
    ahead: [i64; 3],
) -> Result<RaftResponse, ProposeError> {
    loop {
        let first = leader(servers).await;
        let (mine, others): (Vec<_>, Vec<_>) = servers
            .iter()
            .zip(clocks)
            .partition(|(server, _)| server.id == first.id);
        let in_order: Vec<_> = mine.into_iter().chain(others).zip(ahead).collect();
        for ((_, clock), ahead) in &in_order {
            clock.set_ahead(*ahead);
        }
        until("the leader hears the clocks of the others", || async {
            let time = first.raft.time();
            let heard = in_order.iter().skip(1).all(|((server, _), ahead)| {
                match word_of(time, server.id) {
                    Some(VoterSays::NoTrustedClock) => *ahead != 0,
                    Some(VoterSays::Clock(_)) => *ahead == 0,
                    Some(VoterSays::NotCompared(_)) | None => false,
                }
            });
            heard || !first.raft.is_leader().await
        })
        .await;
        let now = in_order[0].0 .1.secs();
        match first.raft.propose_to_log(tick(now)).await {
            Err(ProposeError::NotLeader(_)) => {}
            answer => return answer,
        }
    }
}

/// Three servers with these clocks, which have asked the time servers of `world`. One of them leads.
async fn three_with(world: &Arc<World>, clocks: &[Arc<Clock>; 3]) -> Vec<Server> {
    let mut servers = Vec::new();
    for (id, clock) in (1u64..).zip(clocks) {
        servers.push(Server::with_clocks(id, keeper(id, clock)).await);
    }
    introduce(&servers);
    for server in &servers {
        server.raft.time().begin(world.clone());
        wait_until_certain(server.raft.time()).await;
    }
    let alone = group(&servers[..1]).voting();
    servers[0].raft.initialize(alone).await.unwrap();
    becomes(&servers, &group(&servers)).await;
    servers
}

/// The time for the next entry, from whoever leads.
async fn next_time(servers: &[Server]) -> (u64, Stamp) {
    let deadline = Instant::now() + SOON;
    loop {
        let first = leader(servers).await;
        match first.raft.stamp().await {
            Ok(stamp) => return (first.id, stamp),
            Err(why) => assert!(Instant::now() < deadline, "no time: {why}"),
        }
    }
}

/// The clock of the leader jumps a day ahead. No entry gets a time of tomorrow, so nobody's 48 hours are over. After a minute another
/// server leads, and the time goes on. RED when the leader takes the time from its own clock (iso/mutants/TIME-LEADER-ALONE.patch), and
/// also when it keeps the lead and the time of the group stands still for good (iso/mutants/TIME-READS-KEEP-THE-LEAD.patch).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_leader_whose_clock_jumps_ahead_ends_no_wait_and_lets_another_one_lead() {
    let world = World::at_noon();
    let clocks = [world.clock(0), world.clock(0), world.clock(0)];
    let servers = three_with(&world, &clocks).await;
    let noon = LeaderTime::from_secs(u64::try_from(world.secs()).unwrap());
    let sure = |(_, stamp): (u64, Stamp)| stamp.sure == Sure::Agreed;
    until("the group is sure of the time", || async {
        sure(next_time(&servers).await)
    })
    .await;

    let (id, _) = next_time(&servers).await;
    let place = usize::try_from(id).unwrap() - 1;
    clocks[place].set_ahead(DAY);
    let first = &servers[place].raft;
    let stamp = first.stamp().await.unwrap();
    assert_eq!((stamp.time, stamp.sure), (noon, Sure::NotAgreed));
    // what ends without an entry of its own does not end either: the pause after a lockdown, in which no file is deleted
    assert_eq!(first.agreed_now().await.unwrap(), noon);
    assert!(matches!(
        first.time_to_sign(),
        Err(NotSigned::ClockIsWrong(_))
    ));
    assert_eq!(first.look_who_should_lead().await, HandedOver::Not);
    // what people save goes on
    save(&servers, 1).await;

    world.pass(Duration::from_secs(61));
    // somebody lists files all the time, and for each list the leader asks the others whether it still leads
    let (reader, reads) = (Arc::clone(first), Arc::new(AtomicBool::new(true)));
    let goes_on = Arc::clone(&reads);
    let reading = tokio::spawn(async move {
        while goes_on.load(Ordering::Relaxed) {
            let _: Result<(), ProposeError> = reader.ensure_linearizable().await;
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    });
    until("another server leads", || async {
        first.look_who_should_lead().await == HandedOver::Done
    })
    .await;
    reads.store(false, Ordering::Relaxed);
    reading.await.unwrap();
    until("the time goes on", || async {
        let (now, stamp) = next_time(&servers).await;
        assert!(now != id || stamp.sure == Sure::NotAgreed, "{stamp:?}");
        stamp.sure == Sure::Agreed && stamp.time.elapsed_since(noon) >= Some(Span::secs(60))
    })
    .await;
    save(&servers, 2).await;
    for server in &servers {
        server.raft.shutdown().await;
    }
}

/// Entry `index`, which server 2 wrote when it led in `term`.
fn id(term: u64, index: u64) -> LogId<u64> {
    LogId::new(CommittedLeaderId::new(term, 2), index)
}

/// A file is saved at `at`.
fn saved_at(id: LogId<u64>, at: i64) -> Entry<TypeConfig> {
    let mut request = put("k", 0);
    request.stamp(at, Sure::Agreed);
    Entry {
        log_id: id,
        payload: EntryPayload::Normal(request),
    }
}

/// The first entry of a new leader. It has no time.
fn begins(id: LogId<u64>) -> Entry<TypeConfig> {
    Entry {
        log_id: id,
        payload: EntryPayload::Blank,
    }
}

/// Server 2, which leads in `term`, sends these entries. `after` is the one before them, and those up to `counts` are on most servers.
fn sends(
    term: u64,
    after: Option<LogId<u64>>,
    entries: Vec<Entry<TypeConfig>>,
    counts: Option<LogId<u64>>,
) -> AppendEntriesRequest<TypeConfig> {
    AppendEntriesRequest {
        vote: Vote::new_committed(term, 2),
        prev_log_id: after,
        entries,
        leader_commit: counts,
    }
}

/// The same in term 5: an entry with each of these times, the first one with the number `first`.
fn from_two(first: u64, times: &[i64], counts: Option<u64>) -> AppendEntriesRequest<TypeConfig> {
    let entry = |(index, at): (u64, &i64)| saved_at(id(5, index), *at);
    sends(
        5,
        first.checked_sub(1).map(|before| id(5, before)),
        (first..).zip(times).map(entry).collect(),
        counts.map(|counts| id(5, counts)),
    )
}

/// Server 1 does not know the time yet, and takes entry 0 of now and entry 1 of tomorrow. It does not hear that they count.
async fn with_an_entry_of_tomorrow(world: &Arc<World>) -> (Server, i64) {
    let server = Server::with_clocks(1, keeper(1, &world.clock(0))).await;
    let tomorrow = world.secs() + DAY;
    let both = from_two(0, &[world.secs(), tomorrow], None);
    let answer = server.raft.append(both).await;
    assert!(
        matches!(&answer, Ok(done) if done.raft == AppendEntriesResponse::Success),
        "{answer:?}"
    );
    (server, tomorrow)
}

async fn learns_the_time(server: &Server, world: &Arc<World>) {
    server.raft.time().begin(world.clone());
    wait_until_certain(server.raft.time()).await;
}

/// A leader sends an entry of tomorrow, because its program has a fault. A server that knows what time it is does not write it into its
/// log, and it takes the next one. RED when it writes it: every wait that ends until tomorrow would be over.
#[tokio::test]
async fn an_entry_of_tomorrow_is_not_taken() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let server = Server::with_clocks(1, keeper(1, &clock)).await;
    server.raft.time().begin(world.clone());
    wait_until_certain(server.raft.time()).await;
    let tomorrow = world.secs() + DAY;
    let answer = server.raft.append(from_two(0, &[tomorrow], None)).await;
    assert!(
        matches!(
            answer,
            Err(NotAppended::Ahead {
                index: 0,
                leader: 2,
                secs: 86_400
            })
        ),
        "{answer:?}"
    );
    let in_a_moment = world.secs() + 20;
    let answer = server.raft.append(from_two(0, &[in_a_moment], None)).await;
    assert!(answer.is_ok(), "{answer:?}");
    server.raft.shutdown().await;
}

/// For a night no time server could be reached, and the clocks of two servers were a day ahead. So the entries that count are of tomorrow.
/// Now all clocks are right, and each new entry gets the time of the one before it. RED when a server does not take those: nobody could save
/// a file until tomorrow (iso/mutants/TIME-LOG-AHEAD-STOPS-ALL.patch).
#[tokio::test]
async fn while_the_log_is_ahead_files_are_still_saved() {
    let world = World::at_noon();
    let clock = world.clock(0);
    let server = Server::with_clocks(1, keeper(1, &clock)).await;
    server.raft.time().begin(world.clone());
    wait_until_certain(server.raft.time()).await;
    let tomorrow = world.secs() + DAY;
    // this server was away: one message brings the last entry that counts and the first new one
    let both = from_two(0, &[tomorrow, tomorrow], Some(0));
    let answer = server.raft.append(both).await;
    assert!(answer.is_ok(), "{answer:?}");
    until("the first one is applied", || async {
        server.sm.lock().leader_time().unwrap() == tomorrow
    })
    .await;
    let next = from_two(2, &[tomorrow], Some(0));
    let answer = server.raft.append(next).await;
    assert!(answer.is_ok(), "{answer:?}");
    // one second more is news, and it has not come
    let later = from_two(3, &[tomorrow + 1], Some(0));
    let answer = server.raft.append(later).await;
    assert!(
        matches!(answer, Err(NotAppended::Ahead { index: 3, .. })),
        "{answer:?}"
    );
    server.raft.shutdown().await;
}

/// An entry of tomorrow is in the log and does not count yet, and then the server learns the time. RED when it refuses the next message:
/// with it comes the word that the entry counts, and while the other server is away nobody could write
/// (iso/mutants/TIME-ONLY-WHAT-WAS-APPLIED.patch).
#[tokio::test]
async fn an_entry_that_is_in_the_log_and_does_not_count_yet_lets_the_next_one_in() {
    let world = World::at_noon();
    let (server, tomorrow) = with_an_entry_of_tomorrow(&world).await;
    learns_the_time(&server, &world).await;
    let later = from_two(2, &[tomorrow + 1], Some(0));
    let answer = server.raft.append(later).await;
    assert!(
        matches!(answer, Err(NotAppended::Ahead { index: 2, .. })),
        "{answer:?}"
    );
    let next = from_two(2, &[tomorrow], Some(1));
    let answer = server.raft.append(next).await;
    assert!(answer.is_ok(), "{answer:?}");
    server.raft.shutdown().await;
}

/// All servers start again, and a new leader sends the entry of tomorrow once more, with its own first entry. RED when a server refuses what
/// it has in its log already: each leader would send it again, and nobody could write until tomorrow.
#[tokio::test]
async fn after_a_restart_an_entry_of_the_own_log_is_no_news() {
    let world = World::at_noon();
    let (server, _) = with_an_entry_of_tomorrow(&world).await;
    server.raft.shutdown().await;
    let Server { dir, .. } = server;
    let server = Server::in_folder(1, keeper(1, &world.clock(0)), dir).await;
    learns_the_time(&server, &world).await;
    let tomorrow = world.secs() + DAY;
    let again = vec![saved_at(id(5, 1), tomorrow), begins(id(6, 2))];
    let answer = server
        .raft
        .append(sends(6, Some(id(5, 0)), again, None))
        .await;
    assert!(answer.is_ok(), "{answer:?}");
    // the entry before the next one has no time, and the one before that is of tomorrow
    let next = vec![saved_at(id(6, 3), tomorrow)];
    let answer = server
        .raft
        .append(sends(6, Some(id(6, 2)), next, None))
        .await;
    assert!(answer.is_ok(), "{answer:?}");
    server.raft.shutdown().await;
}

/// A new leader does not know how far the logs of the others go. It begins far back and comes nearer. RED when a server only remembers what
/// came last.
#[tokio::test]
async fn a_new_leader_that_begins_far_back_can_send_the_rest() {
    let world = World::at_noon();
    let (server, tomorrow) = with_an_entry_of_tomorrow(&world).await;
    learns_the_time(&server, &world).await;
    let far_back = vec![saved_at(id(5, 0), world.secs())];
    let rest = vec![saved_at(id(5, 1), tomorrow), begins(id(6, 2))];
    for message in [
        sends(6, None, far_back, None),
        sends(6, Some(id(5, 0)), rest, None),
    ] {
        let answer = server.raft.append(message).await;
        assert!(answer.is_ok(), "{answer:?}");
    }
    server.raft.shutdown().await;
}

/// Another leader wrote an entry of tomorrow with the number of the one in the log. RED when the number alone lets it in.
#[tokio::test]
async fn another_entry_of_tomorrow_with_the_same_number_is_not_taken() {
    let world = World::at_noon();
    let (server, tomorrow) = with_an_entry_of_tomorrow(&world).await;
    learns_the_time(&server, &world).await;
    let other = vec![saved_at(id(6, 1), tomorrow)];
    let answer = server
        .raft
        .append(sends(6, Some(id(5, 0)), other, None))
        .await;
    assert!(
        matches!(answer, Err(NotAppended::Ahead { index: 1, .. })),
        "{answer:?}"
    );
    server.raft.shutdown().await;
}

/// The leader sends an entry of tomorrow that goes on from one that this server does not have. RED when the server only refuses: the leader
/// has to hear that the entries before are missing, else it sends the same message for ever.
#[tokio::test]
async fn a_leader_hears_that_entries_are_missing_also_when_the_log_is_ahead() {
    let world = World::at_noon();
    let (server, tomorrow) = with_an_entry_of_tomorrow(&world).await;
    learns_the_time(&server, &world).await;
    let answer = server.raft.append(from_two(9, &[tomorrow], None)).await;
    assert!(
        matches!(&answer, Ok(done) if done.raft == AppendEntriesResponse::Conflict),
        "{answer:?}"
    );
    server.raft.shutdown().await;
}

/// The time service of a data center is wrong, and two of three servers believe it. They agree with each other and are the majority, but
/// the signed time servers contradict them. RED when the leader alone decides (iso/mutants/TIME-VOTERS-NOT-ASKED.patch takes its clock for
/// the one of every voter), or when a server says what its clock shows although it does not trust it
/// (iso/mutants/TIME-WORD-WITHOUT-CHECK.patch).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_majority_with_a_wrong_clock_deletes_nothing_either() {
    let world = World::at_noon();
    let clocks = [world.clock(0), world.clock(0), world.clock(0)];
    let servers = three_with(&world, &clocks).await;

    // a file was deleted an hour ago and can be restored for thirty days
    let first = leader(&servers).await;
    let written = first.raft.propose_to_log(put("k", 0)).await;
    assert!(
        matches!(written, Ok(RaftResponse::Written { .. })),
        "{written:?}"
    );
    let delete = RaftRequest::Delete {
        bucket: "b".into(),
        key: "k".into(),
        at: world.secs() - 3600,
        if_match: None,
    };
    let deleted = leader(&servers).await.raft.propose_to_log(delete).await;
    assert!(
        matches!(deleted, Ok(RaftResponse::Deleted { .. })),
        "{deleted:?}"
    );
    let kept = || {
        servers
            .iter()
            .all(|s| s.sm.lock().object("b", "k", true).unwrap().is_some())
    };
    until("every server has the file", || async { kept() }).await;

    // the leader is one of the two whose clock is wrong
    let answer = tick_with_clocks(&servers, &clocks, [FAR_AHEAD, FAR_AHEAD, 0]).await;
    assert!(
        matches!(&answer, Err(ProposeError::NotProposed(why)) if why.contains("does not trust its clock")),
        "{answer:?}"
    );
    // the leader is the one whose clock is right
    let answer = tick_with_clocks(&servers, &clocks, [0, FAR_AHEAD, FAR_AHEAD]).await;
    assert!(
        matches!(&answer, Err(ProposeError::NotProposed(why)) if why.contains("1 voters fit the signed time, 2 are needed")),
        "{answer:?}"
    );
    // uploads go on all the time
    let upload = leader(&servers)
        .await
        .raft
        .propose_to_log(put("l", 0))
        .await;
    assert!(
        matches!(upload, Ok(RaftResponse::Written { .. })),
        "{upload:?}"
    );
    // with one wrong clock of three the tick goes on, and by the right time the file is not due
    let answer = tick_with_clocks(&servers, &clocks, [0, FAR_AHEAD, 0]).await;
    assert!(
        matches!(answer, Ok(RaftResponse::Purged { objects: 0, .. })),
        "{answer:?}"
    );
    assert!(kept(), "the file was deleted an hour ago");
    for server in &servers {
        server.raft.shutdown().await;
    }
}

#[path = "restored_test.rs"]
mod restored_test;
