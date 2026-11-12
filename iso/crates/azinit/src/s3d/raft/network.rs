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

/// Makes one [`Network`] per peer for openraft.
#[derive(Clone)]
pub struct Factory {
    /// The cluster RPC client, shared by the [`Network`] of every peer.
    pub client: Arc<Client>,
    /// The places and the link budget the snapshots this node sends share, one for every peer.
    pub sends: Arc<SnapshotSends>,
}

/// openraft's connection to one peer.
pub struct Network {
    /// The peer's node id.
    target: u64,
    /// The shared cluster RPC client.
    client: Arc<Client>,
    /// The snapshot sends' places and budget, shared with every other peer's connection.
    sends: Arc<SnapshotSends>,
    /// The place of the snapshot being sent to this peer: taken with its first chunk, given back with
    /// its last or when a chunk fails, and with the connection if openraft drops it.
    place: Option<tokio::sync::OwnedSemaphorePermit>,
}

impl RaftNetworkFactory<TypeConfig> for Factory {
    type Network = Network;

    async fn new_client(&mut self, target: u64, _node: &BasicNode) -> Self::Network {
        Network {
            target,
            client: self.client.clone(),
            sends: self.sends.clone(),
            place: None,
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
        self.client
            .post(self.target, "/raft/append", &rpc, option.hard_ttl())
            .await
            .map_err(map_err)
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
        if last || sent.is_err() {
            self.place = None;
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

    /// One snapshot of three chunks to `net`: the chunks in order, the last one `done`; the first error.
    async fn send(net: &mut Network) -> Result<(), String> {
        for (offset, done) in [(0, false), (3, false), (6, true)] {
            net.install_snapshot(chunk(offset, done), option())
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn peers() -> (Arc<Client>, Factory) {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let control = crate::s3d::control::Control::new(
            1,
            None,
            None,
            azlin_proto::keys::BoxKey::generate(),
            Duration::from_secs(10),
            86_400,
        );
        let client = Arc::new(Client::new(Arc::new(control), None).unwrap());
        let sends = SnapshotSends::new(Arc::new(Budgets::unlimited()));
        (client.clone(), Factory { client, sends })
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

    /// X-EDGE-B-1: a send that fails gives its place back at once, and one that starts over from its first
    /// chunk never waits for the place it held itself: follower A's second chunk fails, follower B (who
    /// waited for A's place) is sent whole meanwhile, and A's send, started over, goes through - no
    /// deadlock, still one send at a time. RED by the place kept on a failure: B waits for ever (the
    /// test's timeout fires).
    #[tokio::test]
    async fn x_edge_b_1_a_send_that_fails_gives_its_place_back_and_a_restart_does_not_wait_for_itself(
    ) {
        let seen = Arc::new(Seen::default());
        let (client, mut factory) = peers();
        for (node, fail) in [(2u64, true), (3, false)] {
            let addr = follower(&seen, fail).await;
            client.addr_override.write().unwrap().insert(node, addr);
        }
        let mut a = factory.new_client(2, &BasicNode::default()).await;
        let mut b = factory.new_client(3, &BasicNode::default()).await;
        let (b_done, b_is_done) = tokio::sync::oneshot::channel::<()>();
        let both = async {
            let first = async {
                let failed = send(&mut a).await;
                assert!(failed.is_err(), "the planted failure did not happen");
                // openraft backs off, and starts the snapshot over from the first chunk when the other
                // follower has been sent: its place was given back at the failure, or B never gets it
                b_is_done.await.unwrap();
                send(&mut a).await
            };
            let second = async {
                let sent = send(&mut b).await;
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
        assert_eq!(
            seen.most.load(Ordering::SeqCst),
            1,
            "two sends were open at once"
        );
        assert_eq!(seen.open.load(Ordering::SeqCst), 0);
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
}
