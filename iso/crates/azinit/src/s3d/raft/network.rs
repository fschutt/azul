//! How openraft talks to the other nodes: its three RPCs go over the cluster's internal RPC client
//! (`/raft/append`, `/raft/vote`, `/raft/snapshot`) with postcard bodies.

use std::sync::Arc;

use openraft::error::{InstallSnapshotError, NetworkError, RPCError, RaftError, Unreachable};
use openraft::network::{RPCOption, RaftNetwork, RaftNetworkFactory};
use openraft::raft::{
    AppendEntriesRequest, AppendEntriesResponse, InstallSnapshotRequest, InstallSnapshotResponse,
    VoteRequest, VoteResponse,
};
use openraft::BasicNode;
use serde::{Deserialize, Serialize};

use super::clock::{ClockWord, TimeKeeper};
use super::TypeConfig;
use crate::s3d::cluster::{Client, ClusterError};
use crate::s3d::pg::budget::Budgets;

/// How many followers receive a snapshot from this node at once, as the leader (X-EDGE-B-1). A snapshot
/// is a copy of meta.db - tens of GB on a big block - read from this node's disk and sent in chunks over
/// its link, and the follower's answer to the last chunk comes only after the install (a sync, a quick
/// check, a copy and a hash of the file: about 3.3 s a GB measured, 165 s for 50 GB against the 600 s the
/// leader waits). Followers that all fell behind at once (a rack that was out) took the leader's disk and
/// link together and every send went later; one at a time each is whole sooner, and the others wait for
/// their place instead of failing.
pub const SNAPSHOT_SENDS: usize = 1;

/// What the snapshots this node sends share: the [`SNAPSHOT_SENDS`] places, and the background budget of
/// the server's link ([`Budgets::link`]) that every chunk pays before it goes, so a snapshot and the
/// repairs share the link as background work does and users keep theirs.
pub struct SnapshotSends {
    places: Arc<tokio::sync::Semaphore>,
    budgets: Arc<Budgets>,
}

impl SnapshotSends {
    /// The places and the budget of a node: the budget is the placement-group engine's, one link.
    pub fn new(budgets: Arc<Budgets>) -> Arc<SnapshotSends> {
        Arc::new(SnapshotSends {
            places: Arc::new(tokio::sync::Semaphore::new(SNAPSHOT_SENDS)),
            budgets,
        })
    }
}

/// What a [`Network`] needs besides the clocks.
#[derive(Clone)]
pub struct Factory {
    /// The cluster RPC client, shared by the [`Network`] of every peer.
    pub client: Arc<Client>,
    /// The places and the link budget the snapshots this node sends share, one for every peer.
    pub sends: Arc<SnapshotSends>,
}

/// Makes one [`Network`] per peer for openraft.
#[derive(Clone)]
pub struct Links {
    /// The client and the budget for snapshots.
    pub factory: Factory,
    /// Keeps what each peer says about its clock.
    pub time: Arc<TimeKeeper>,
}

/// A follower's answer to `/raft/append`. The leader sends one twice a second at least, so it always knows what the clocks of the others
/// show, and that before it deletes something.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Appended {
    /// What openraft answers.
    pub raft: AppendEntriesResponse<u64>,
    /// The clock of the follower.
    pub clock: ClockWord,
}

/// openraft's connection to one peer.
pub struct Network {
    /// The peer's node id.
    target: u64,
    /// The shared cluster RPC client.
    client: Arc<Client>,
    /// Where the peer's word about its clock goes.
    time: Arc<TimeKeeper>,
    /// The snapshot sends' places and budget, shared with every other peer's connection.
    sends: Arc<SnapshotSends>,
    /// The place of the snapshot being sent to this peer: taken with its first chunk and kept while the
    /// send goes on - a chunk that fails is tried again by openraft at the same offset inside the same
    /// send - and given back with its last chunk, with the last of the tries a chunk gets, when the
    /// send starts over, and with the connection if openraft drops it.
    place: Option<tokio::sync::OwnedSemaphorePermit>,
    /// The chunks of the send in a row that failed: when openraft stops trying the send is over and
    /// its place goes back ([`SNAPSHOT_CHUNK_TRIES`]).
    failed: u32,
}

/// How many chunk calls in a row may fail before openraft gives the whole send up: its
/// `SNAPSHOT_CHUNK_MAX_RETRIES` (openraft 0.9.25, `network/snapshot_transport.rs`: `Chunked::send_snapshot`
/// counts `consecutive_failures` of a chunk, retries the SAME offset after a short backoff, resets the count
/// with every chunk that is answered, and returns the error at the fifth). The send is over then and its
/// place must go back at once; the replication layer starts a new one later, from the first chunk. The
/// crate pins openraft's version (`=0.9.25`): a new version is checked against this number. Were it
/// wrong - the place given back too early - the chunks that follow take a place of their own and wait
/// their turn ([`Network::install_snapshot`]), so the cap never leaks, it only costs a wait (X-DELTA-NODE5-8).
pub const SNAPSHOT_CHUNK_TRIES: u32 = 5;

impl RaftNetworkFactory<TypeConfig> for Links {
    type Network = Network;

    async fn new_client(&mut self, target: u64, _node: &BasicNode) -> Self::Network {
        Network {
            target,
            client: self.factory.client.clone(),
            time: self.time.clone(),
            sends: self.factory.sends.clone(),
            place: None,
            failed: 0,
        }
    }
}

/// An unreachable peer or a timeout becomes `Unreachable`, which makes openraft back off before it
/// tries that peer again. Anything else is a network error.
fn map_err<E: std::error::Error>(e: ClusterError) -> RPCError<u64, BasicNode, E> {
    match e {
        ClusterError::Unsent(m) | ClusterError::Unreachable(m) | ClusterError::Timeout(m) => {
            RPCError::Unreachable(Unreachable::new(&std::io::Error::other(m)))
        }
        other => RPCError::Network(NetworkError::new(&std::io::Error::other(other.to_string()))),
    }
}

impl RaftNetwork<TypeConfig> for Network {
    async fn append_entries(
        &mut self,
        rpc: AppendEntriesRequest<TypeConfig>,
        option: RPCOption,
    ) -> Result<AppendEntriesResponse<u64>, RPCError<u64, BasicNode, RaftError<u64>>> {
        let answer: Appended = self
            .client
            .post(self.target, "/raft/append", &rpc, option.hard_ttl())
            .await
            .map_err(map_err)?;
        self.time.heard(self.target, answer.clock);
        Ok(answer.raft)
    }

    async fn install_snapshot(
        &mut self,
        rpc: InstallSnapshotRequest<TypeConfig>,
        option: RPCOption,
    ) -> Result<
        InstallSnapshotResponse<u64>,
        RPCError<u64, BasicNode, RaftError<u64, InstallSnapshotError>>,
    > {
        if rpc.offset == 0 {
            // a new send, or one that starts over: the place an earlier attempt held goes first, so a
            // send that was cut off never waits for itself, and then it waits for its turn
            self.place = None;
            self.failed = 0;
        }
        if self.place.is_none() {
            // a send that starts waits for its turn, and so does a chunk in the middle of a send that holds
            // no place (its place went back before openraft was done with it) instead of going on beside
            // the send that has the place now (X-DELTA-NODE5-8). One site takes the place for both.
            // policy: the places are never closed; were they, the send goes without one - uncapped, as it was
            self.place = self.sends.places.clone().acquire_owned().await.ok();
        }
        // a chunk pays the link's background budget before it goes
        self.sends
            .budgets
            .link(azlin_proto::units::ByteSize::of_len(rpc.data.len()))
            .await;
        let last = rpc.done;
        let sent = self
            .client
            .post(self.target, "/raft/snapshot", &rpc, option.hard_ttl())
            .await
            .map_err(map_err);
        match &sent {
            // the send is whole, or openraft has given its last try to a chunk and returns the error: the
            // place goes back. A chunk that fails with tries left is tried again by openraft at the same
            // offset, inside this send, and the place stays with it - handing it back would let the next
            // follower start its snapshot beside the retry, the two sends at once the cap is there to
            // stop, in exactly the case of a busy follower or a lossy link
            Ok(_) => {
                self.failed = 0;
                if last {
                    self.place = None;
                }
            }
            Err(_) => {
                self.failed = self.failed.saturating_add(1);
                if self.failed >= SNAPSHOT_CHUNK_TRIES {
                    self.place = None;
                }
            }
        }
        sent
    }

    async fn vote(
        &mut self,
        rpc: VoteRequest<u64>,
        option: RPCOption,
    ) -> Result<VoteResponse<u64>, RPCError<u64, BasicNode, RaftError<u64>>> {
        self.client
            .post(self.target, "/raft/vote", &rpc, option.hard_ttl())
            .await
            .map_err(map_err)
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    use bytes::Bytes;
    use http::StatusCode;
    use openraft::raft::InstallSnapshotResponse;
    use openraft::{LogId, SnapshotMeta, StoredMembership, Vote};

    use super::*;
    use crate::s3d::cluster::{serve, Peer, RpcHandler};

    /// What the peers saw of the snapshots sent to them.
    #[derive(Default)]
    struct Seen {
        /// Sends that began (their first chunk came) and have not ended (their last chunk was answered, or
        /// one failed).
        open: AtomicUsize,
        /// The most sends open at once.
        most: AtomicUsize,
        /// Chunks that came.
        chunks: AtomicUsize,
    }

    impl Seen {
        fn begin(&self) {
            let now = self.open.fetch_add(1, Ordering::SeqCst) + 1;
            self.most.fetch_max(now, Ordering::SeqCst);
        }

        fn end(&self) {
            self.open.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// One follower: a server that answers every chunk of a snapshot after a hold, and fails the second
    /// chunk of the first send it gets when it is asked to.
    struct Follower {
        seen: Arc<Seen>,
        fail_the_second_chunk_once: AtomicBool,
    }

    const HOLD: Duration = Duration::from_millis(60);

    impl RpcHandler for Follower {
        fn handle(
            &self,
            _peer: Peer,
            _method: String,
            path: String,
            _headers: http::HeaderMap,
            body: Bytes,
        ) -> Pin<Box<dyn Future<Output = (StatusCode, Bytes)> + Send + '_>> {
            Box::pin(async move {
                let Ok(req) = azlin_proto::rpc::decode::<
                    openraft::raft::InstallSnapshotRequest<TypeConfig>,
                >(&body) else {
                    return (StatusCode::BAD_REQUEST, Bytes::new());
                };
                if path != "/raft/snapshot" {
                    return (StatusCode::NOT_FOUND, Bytes::new());
                }
                self.seen.chunks.fetch_add(1, Ordering::SeqCst);
                if req.offset == 0 {
                    self.seen.begin();
                }
                tokio::time::sleep(HOLD).await;
                if req.offset == 3
                    && self
                        .fail_the_second_chunk_once
                        .swap(false, Ordering::SeqCst)
                {
                    self.seen.end();
                    return (StatusCode::INTERNAL_SERVER_ERROR, Bytes::new());
                }
                if req.done {
                    self.seen.end();
                }
                let answer = InstallSnapshotResponse { vote: req.vote };
                (
                    StatusCode::OK,
                    Bytes::from(azlin_proto::rpc::encode(&answer)),
                )
            })
        }
    }

    async fn follower(seen: &Arc<Seen>, fail: bool) -> String {
        let listener = crate::s3d::cluster::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        tokio::spawn(serve(
            listener,
            None,
            Arc::new(Follower {
                seen: seen.clone(),
                fail_the_second_chunk_once: AtomicBool::new(fail),
            }),
        ));
        addr
    }

    /// The chunk at `offset` of a snapshot; `done` is the last.
    fn chunk(offset: u64, done: bool) -> InstallSnapshotRequest<TypeConfig> {
        InstallSnapshotRequest {
            vote: Vote::new(1, 1),
            meta: SnapshotMeta {
                last_log_id: Some(LogId::new(openraft::CommittedLeaderId::new(1, 1), 9)),
                last_membership: StoredMembership::default(),
                snapshot_id: "1-9-1".into(),
            },
            offset,
            data: vec![7u8; 3],
            done,
        }
    }

    fn option() -> RPCOption {
        RPCOption::new(Duration::from_secs(20))
    }

    /// One snapshot of `chunks` chunks of three bytes to `net`, sent the way openraft's chunk loop sends
    /// one (`Chunked::send_snapshot`, openraft 0.9.25 `network/snapshot_transport.rs`): the chunks in
    /// order, the last one `done`; a chunk whose call fails is tried again at the SAME offset after a
    /// short backoff, inside the same send, and the error of the [`SNAPSHOT_CHUNK_TRIES`]th failure in a
    /// row ends the send. The replication layer then starts a new send from the first chunk - which is what
    /// the tests below used to do at the first failed chunk, the loop openraft does not run.
    async fn send_chunks(net: &mut Network, chunks: u64) -> Result<(), String> {
        let (mut offset, mut failures) = (0u64, 0u32);
        loop {
            let done = offset / 3 + 1 == chunks;
            match net.install_snapshot(chunk(offset, done), option()).await {
                Ok(_) => {
                    failures = 0;
                    if done {
                        return Ok(());
                    }
                    offset += 3;
                }
                Err(e) => {
                    failures += 1;
                    if failures >= SNAPSHOT_CHUNK_TRIES {
                        return Err(e.to_string());
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }
        }
    }

    /// One snapshot of three chunks to `net`.
    async fn send(net: &mut Network) -> Result<(), String> {
        send_chunks(net, 3).await
    }

    /// What a follower that logs every chunk that comes saw: (its node, the chunk's offset), in order.
    type Arrivals = Arc<std::sync::Mutex<Vec<(u64, u64)>>>;

    /// A follower of node `node` that logs each chunk and answers 500 to the first `failing` arrivals of
    /// the chunk at offset `at`.
    struct Recorder {
        node: u64,
        log: Arrivals,
        at: u64,
        /// How many arrivals at `at` are still to fail.
        failing: std::sync::Mutex<u32>,
    }

    impl RpcHandler for Recorder {
        fn handle(
            &self,
            _peer: Peer,
            _method: String,
            path: String,
            _headers: http::HeaderMap,
            body: Bytes,
        ) -> Pin<Box<dyn Future<Output = (StatusCode, Bytes)> + Send + '_>> {
            Box::pin(async move {
                let Ok(req) = azlin_proto::rpc::decode::<
                    openraft::raft::InstallSnapshotRequest<TypeConfig>,
                >(&body) else {
                    return (StatusCode::BAD_REQUEST, Bytes::new());
                };
                if path != "/raft/snapshot" {
                    return (StatusCode::NOT_FOUND, Bytes::new());
                }
                self.log
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .push((self.node, req.offset));
                tokio::time::sleep(HOLD).await;
                let fails = req.offset == self.at && {
                    let mut left = self.failing.lock().unwrap_or_else(|p| p.into_inner());
                    let fail = *left > 0;
                    *left = left.saturating_sub(1);
                    fail
                };
                if fails {
                    return (StatusCode::INTERNAL_SERVER_ERROR, Bytes::new());
                }
                let answer = InstallSnapshotResponse { vote: req.vote };
                (
                    StatusCode::OK,
                    Bytes::from(azlin_proto::rpc::encode(&answer)),
                )
            })
        }
    }

    /// Serves a [`Recorder`] and answers its address.
    async fn recorder(node: u64, log: &Arrivals, at: u64, failing: u32) -> String {
        let listener = crate::s3d::cluster::bind("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        tokio::spawn(serve(
            listener,
            None,
            Arc::new(Recorder {
                node,
                log: log.clone(),
                at,
                failing: std::sync::Mutex::new(failing),
            }),
        ));
        addr
    }

    /// Where in `log` the first and the last chunk of `node` came, and how many did.
    fn span(log: &Arrivals, node: u64) -> (usize, usize, usize) {
        let all = log.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let at: Vec<usize> = all
            .iter()
            .enumerate()
            .filter(|(_, (n, _))| *n == node)
            .map(|(i, _)| i)
            .collect();
        (
            at.first().copied().unwrap_or(usize::MAX),
            at.last().copied().unwrap_or(0),
            at.len(),
        )
    }

    /// The places of the snapshot sends that are free.
    fn client_places(f: &Links) -> usize {
        f.factory.sends.places.available_permits()
    }

    fn peers() -> (Arc<Client>, Links) {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let control = crate::s3d::control::Control::new(
            1,
            None,
            None,
            azlin_proto::keys::BoxKey::generate(),
            Duration::from_secs(10),
            86_400,
        );
        let client = Arc::new(Client::new(Arc::new(control), None));
        let sends = SnapshotSends::new(Arc::new(Budgets::unlimited()));
        let links = Links {
            factory: Factory {
                client: client.clone(),
                sends,
            },
            time: TimeKeeper::of_this_server(1),
        };
        (client, links)
    }

    /// X-EDGE-B-1: a leader sends one snapshot at a time. Two followers that both fell behind - each gets
    /// its own three-chunk send, driven together through `Network::install_snapshot`, the call openraft's
    /// replication makes - are not sent at once: the second waits for the first's last chunk, and
    /// every chunk of both arrives. The follower's answer to the last chunk comes only after its install
    /// (about 3.3 s a GB), and a leader that sent to every lagging follower at once took its disk and link
    /// for all of them. RED by the cap at two places (`SNAPSHOT_SENDS` = 2) or no places at all: two
    /// sends are open at once.
    #[tokio::test]
    async fn x_edge_b_1_two_followers_that_need_a_snapshot_are_sent_one_at_a_time() {
        let seen = Arc::new(Seen::default());
        let (client, mut factory) = peers();
        for node in [2u64, 3] {
            let addr = follower(&seen, false).await;
            client.addr_override.write().unwrap().insert(node, addr);
        }
        let mut a = factory.new_client(2, &BasicNode::default()).await;
        let mut b = factory.new_client(3, &BasicNode::default()).await;
        let (ra, rb) = tokio::join!(send(&mut a), send(&mut b));
        ra.unwrap();
        rb.unwrap();
        assert_eq!(seen.chunks.load(Ordering::SeqCst), 6, "every chunk arrived");
        assert_eq!(
            seen.most.load(Ordering::SeqCst),
            1,
            "two snapshots were sent at once"
        );
        assert_eq!(seen.open.load(Ordering::SeqCst), 0);
    }

    /// X-EDGE-B-1, X-DELTA-NODE5-8: a chunk that fails is tried again by openraft at the SAME offset inside
    /// the same send (up to five failures in a row), and the send keeps its place meanwhile. The place
    /// went back at the first failed chunk, so the follower that waited for it began its snapshot while
    /// the first one's retry was still to come: two sends at once, the very thing the cap is for, in the
    /// stressed case of a busy follower or a lossy link. Here follower A's FOURTH chunk fails once - a
    /// reset, a 500 of the follower's slow handler - and is tried again, through the chunk loop of
    /// openraft ([`send_chunks`]); follower B, who waits for the place, gets none of its chunks to the wire
    /// before A's last chunk has been answered, and every chunk of both arrives. RED by the place given back
    /// at the failure: B's first chunk arrives before A's retry.
    #[tokio::test]
    async fn x_delta_node5_8_a_chunk_that_fails_is_tried_again_inside_its_send_and_the_next_follower_waits(
    ) {
        let log: Arrivals = Arc::default();
        let (client, mut factory) = peers();
        // five chunks (offsets 0, 3, 6, 9, 12): the fourth, at 9, fails once for follower 2
        let a_addr = recorder(2, &log, 9, 1).await;
        let b_addr = recorder(3, &log, 9, 0).await;
        client.addr_override.write().unwrap().insert(2, a_addr);
        client.addr_override.write().unwrap().insert(3, b_addr);
        let mut a = factory.new_client(2, &BasicNode::default()).await;
        let mut b = factory.new_client(3, &BasicNode::default()).await;
        let (ra, rb) = tokio::time::timeout(Duration::from_secs(30), async {
            tokio::join!(send_chunks(&mut a, 5), send_chunks(&mut b, 5))
        })
        .await
        .expect("a send waited for a place nobody gave back");
        ra.unwrap();
        rb.unwrap();
        let (a_first, a_last, a_chunks) = span(&log, 2);
        let (b_first, _, b_chunks) = span(&log, 3);
        assert_eq!(
            (a_chunks, b_chunks),
            (6, 5),
            "A's five chunks and the retry of the fourth, B's five"
        );
        assert!(
            a_first < b_first,
            "the follower that waited for the place went first"
        );
        assert!(
            b_first > a_last,
            "follower B's snapshot began (its chunk {b_first}) before A's send was whole (its last chunk {a_last}): two sends at once"
        );
        assert_eq!(
            client_places(&factory),
            SNAPSHOT_SENDS,
            "every place is back"
        );
    }

    /// X-EDGE-B-1, X-DELTA-NODE5-8: a send whose chunk fails every time gives its place back when openraft
    /// gives the send up - the fifth failure in a row - and not before: follower B waits through all five
    /// tries of A's chunk (none of its chunks comes first), is sent whole meanwhile A has given up, and A's
    /// send, started over from its first chunk by the replication layer, goes through. No deadlock: it is
    /// still one send at a time. RED by the place given back at the first failure: B's snapshot begins
    /// while A is still on its tries; by the place kept for ever: B waits for ever (the test's timeout
    /// fires).
    #[tokio::test]
    async fn x_delta_node5_8_a_send_that_fails_every_try_gives_its_place_back_when_openraft_gives_up_and_a_restart_does_not_wait_for_itself(
    ) {
        let log: Arrivals = Arc::default();
        let (client, mut factory) = peers();
        // follower 2 fails the chunk at 3 on its first five arrivals: one send's five tries
        let a_addr = recorder(2, &log, 3, SNAPSHOT_CHUNK_TRIES).await;
        let b_addr = recorder(3, &log, 3, 0).await;
        client.addr_override.write().unwrap().insert(2, a_addr);
        client.addr_override.write().unwrap().insert(3, b_addr);
        let mut a = factory.new_client(2, &BasicNode::default()).await;
        let mut b = factory.new_client(3, &BasicNode::default()).await;
        let (b_done, b_is_done) = tokio::sync::oneshot::channel::<()>();
        let both = async {
            let first = async {
                let failed = send_chunks(&mut a, 3).await;
                assert!(failed.is_err(), "the planted failures did not end the send");
                // the replication layer starts the snapshot over from the first chunk, after B has been sent:
                // the place was given back with the fifth failure, or B never gets it
                b_is_done.await.unwrap();
                send_chunks(&mut a, 3).await
            };
            let second = async {
                let sent = send_chunks(&mut b, 3).await;
                b_done.send(()).unwrap();
                sent
            };
            tokio::join!(first, second)
        };
        let (ra, rb) = tokio::time::timeout(Duration::from_secs(30), both)
            .await
            .expect("a send waited for a place nobody gave back");
        ra.unwrap();
        rb.unwrap();
        let all = log.lock().unwrap_or_else(|p| p.into_inner()).clone();
        // A's first send: chunk 0, then the chunk at 3 five times; only then does B's first chunk come
        let fifth_try = all
            .iter()
            .enumerate()
            .filter(|(_, c)| **c == (2, 3))
            .nth(usize::try_from(SNAPSHOT_CHUNK_TRIES).unwrap() - 1)
            .map(|(i, _)| i)
            .expect("A's chunk was not tried five times");
        let (b_first, _, b_chunks) = span(&log, 3);
        assert!(
            b_first > fifth_try,
            "follower B's snapshot began (its chunk {b_first}) before openraft gave A's send up (its fifth try {fifth_try}): two sends at once"
        );
        assert_eq!(b_chunks, 3, "B's snapshot went whole");
        assert_eq!(
            all.iter().filter(|c| c.0 == 2 && c.1 == 12).count(),
            0,
            "no chunk beyond the three"
        );
        assert_eq!(
            client_places(&factory),
            SNAPSHOT_SENDS,
            "every place is back"
        );
    }

    /// X-EDGE-B-1: a send whose chunk call is cut off by a timeout (openraft drops the future of a call
    /// that outlasts its timeout) leaves its place with the connection, and the send that starts over from
    /// the first chunk must not wait for the place it holds itself - the only one there is. RED by the
    /// place not given up before it is taken again: the restart waits for ever (the test's timeout fires).
    #[tokio::test]
    async fn x_edge_b_1_a_send_cut_off_by_a_timeout_does_not_wait_for_its_own_place() {
        let seen = Arc::new(Seen::default());
        let (client, mut factory) = peers();
        let addr = follower(&seen, false).await;
        client.addr_override.write().unwrap().insert(2, addr);
        let mut a = factory.new_client(2, &BasicNode::default()).await;
        // the first chunk is answered; the second takes longer than its timeout and is dropped
        a.install_snapshot(chunk(0, false), option()).await.unwrap();
        let cut =
            tokio::time::timeout(HOLD / 4, a.install_snapshot(chunk(3, false), option())).await;
        assert!(cut.is_err(), "the chunk was answered within its timeout");
        // openraft starts the snapshot over: the place the cut-off send held is its own to give up
        tokio::time::timeout(Duration::from_secs(10), send(&mut a))
            .await
            .expect("a restarted send waited for the place it holds itself")
            .unwrap();
    }

    /// X-DELTA-NODE5-8, the pair of [`SNAPSHOT_CHUNK_TRIES`]: it is the retry budget of the chunk loop of the
    /// openraft this crate pins - `SNAPSHOT_CHUNK_MAX_RETRIES` of 0.9.25, private to openraft, so it cannot be read
    /// from here - and the place of a send goes back with it. The number is right for that version only: a new
    /// openraft's `Chunked::send_snapshot` (`network/snapshot_transport.rs`) is read before this test is changed.
    #[test]
    fn x_delta_node5_8_the_chunk_tries_are_those_of_the_openraft_the_crate_pins() {
        let manifest = include_str!("../../../../../Cargo.toml");
        assert!(
            manifest.contains(r#"openraft = { version = "=0.9.25""#),
            "the workspace pins another openraft than 0.9.25: read its chunk loop's retry budget and check SNAPSHOT_CHUNK_TRIES (network.rs) before this test is changed"
        );
        assert_eq!(
            SNAPSHOT_CHUNK_TRIES, 5,
            "openraft 0.9.25's SNAPSHOT_CHUNK_MAX_RETRIES"
        );
    }
}
