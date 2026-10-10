//! openraft glue (§4.4, D7): one Raft group per block; the log carries `RaftRequest`s; the state machine
//! is `meta.db`. Followers forward writes and linearizable reads to the leader (the `cluster` module).

pub mod network;

use std::collections::BTreeMap;
use std::sync::Arc;

use azlin_proto::raft::{RaftRequest, RaftResponse};
use openraft::error::{CheckIsLeaderError, ClientWriteError, RaftError};
use openraft::{BasicNode, Config, Raft, RaftMetrics};

use super::meta::{LogStore, StateMachine};

openraft::declare_raft_types!(
    pub TypeConfig:
        D = RaftRequest,
        R = RaftResponse,
        NodeId = u64,
        Node = BasicNode,
        SnapshotData = tokio::fs::File,
);

pub type Metrics = RaftMetrics<u64, BasicNode>;

#[derive(Debug, thiserror::Error)]
pub enum ProposeError {
    /// Not the leader: forward there (`None` while an election is running).
    #[error("not the leader (leader: {0:?})")]
    NotLeader(Option<u64>),
    /// The leader refused it for now (the per-bucket delete throttle, D42).
    #[error("throttled: {0}")]
    Throttled(String),
    #[error("raft: {0}")]
    Fatal(String),
}

pub struct RaftNode {
    pub raft: Raft<TypeConfig>,
}

impl RaftNode {
    /// Election timeout 1.5-3 s, heartbeat 500 ms (§4.4). Tests may shorten them.
    pub fn config(fast: bool) -> Config {
        let (hb, min, max) = if fast {
            (150, 450, 900)
        } else {
            (500, 1500, 3000)
        };
        Config {
            cluster_name: "azlin".into(),
            heartbeat_interval: hb,
            election_timeout_min: min,
            election_timeout_max: max,
            install_snapshot_timeout: 60_000,
            max_payload_entries: 300,
            snapshot_policy: openraft::SnapshotPolicy::LogsSinceLast(5000),
            max_in_snapshot_log_to_keep: 1000,
            purge_batch_size: 256,
            ..Default::default()
        }
    }

    pub async fn start(
        id: u64,
        config: Config,
        net: network::Factory,
        log: LogStore,
        sm: StateMachine,
    ) -> Result<Arc<RaftNode>, String> {
        let config = Arc::new(config.validate().map_err(|e| e.to_string())?);
        let raft = Raft::new(id, config, net, log.clone(), sm.clone())
            .await
            .map_err(|e| e.to_string())?;
        Ok(Arc::new(RaftNode { raft }))
    }

    /// Initializes a fresh cluster with these voters (no-op if already initialized).
    pub async fn initialize(&self, members: BTreeMap<u64, BasicNode>) -> Result<(), String> {
        match self.raft.is_initialized().await {
            Ok(true) => Ok(()),
            Ok(false) => match self.raft.initialize(members).await {
                Ok(()) => Ok(()),
                Err(RaftError::APIError(openraft::error::InitializeError::NotAllowed(_))) => Ok(()),
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn metrics(&self) -> Metrics {
        self.raft.metrics().borrow().clone()
    }

    pub async fn leader(&self) -> Option<u64> {
        self.raft.current_leader().await
    }

    #[allow(deprecated)]
    pub async fn is_leader(&self) -> bool {
        self.raft.is_leader().await.is_ok()
    }

    /// Proposes at this node (must be the leader) and waits for the apply result.
    pub async fn propose(&self, req: RaftRequest) -> Result<RaftResponse, ProposeError> {
        match self.raft.client_write(req).await {
            Ok(r) => Ok(r.data),
            Err(RaftError::APIError(ClientWriteError::ForwardToLeader(f))) => {
                Err(ProposeError::NotLeader(f.leader_id))
            }
            Err(RaftError::APIError(e)) => Err(ProposeError::Fatal(e.to_string())),
            Err(RaftError::Fatal(e)) => Err(ProposeError::Fatal(e.to_string())),
        }
    }

    /// A read-index check at the leader (`ensure_linearizable`, §4.3).
    pub async fn ensure_linearizable(&self) -> Result<(), ProposeError> {
        match self.raft.ensure_linearizable().await {
            Ok(_) => Ok(()),
            Err(RaftError::APIError(CheckIsLeaderError::ForwardToLeader(f))) => {
                Err(ProposeError::NotLeader(f.leader_id))
            }
            Err(RaftError::APIError(CheckIsLeaderError::QuorumNotEnough(_))) => {
                Err(ProposeError::NotLeader(None))
            }
            Err(RaftError::Fatal(e)) => Err(ProposeError::Fatal(e.to_string())),
        }
    }

    /// Replaces the membership: the new node set becomes the voters (§7.4 "replacing a dead server").
    pub async fn change_membership(&self, members: BTreeMap<u64, BasicNode>) -> Result<(), String> {
        use openraft::ChangeMembers;
        let ids: std::collections::BTreeSet<u64> = members.keys().copied().collect();
        self.raft
            .change_membership(ChangeMembers::AddNodes(members.clone()), false)
            .await
            .map_err(|e| e.to_string())?;
        self.raft
            .change_membership(ChangeMembers::ReplaceAllVoters(ids), false)
            .await
            .map_err(|e| e.to_string())?;
        self.raft
            .change_membership(ChangeMembers::ReplaceAllNodes(members), false)
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Forces a snapshot now (`/admin/snapshot`; the chaos "snapshot + log truncation" scenarios).
    pub async fn trigger_snapshot(&self) -> Result<(), String> {
        self.raft
            .trigger()
            .snapshot()
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn shutdown(&self) {
        let _ = self.raft.shutdown().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pristine() -> Option<PeerRaft> {
        Some(PeerRaft {
            term: 0,
            applied: 0,
            has_leader: false,
        })
    }

    fn running(term: u64) -> Option<PeerRaft> {
        Some(PeerRaft {
            term,
            applied: 40,
            has_leader: true,
        })
    }

    #[test]
    fn a_fresh_node_forms_a_new_block_only_with_a_pristine_majority() {
        // a new 2+1 block: both peers answer and have no log yet
        assert_eq!(
            bootstrap_decision(3, true, &[pristine(), pristine()]),
            Bootstrap::Initialize
        );
        // one peer still boots: two of three is a majority
        assert_eq!(
            bootstrap_decision(3, true, &[pristine(), None]),
            Bootstrap::Initialize
        );
        // alone it waits: a single node of three never forms a block
        assert_eq!(bootstrap_decision(3, true, &[None, None]), Bootstrap::Wait);
        // a one-node block (1+0) forms at once
        assert_eq!(bootstrap_decision(1, true, &[]), Bootstrap::Initialize);
        // two of four is no majority
        assert_eq!(
            bootstrap_decision(4, true, &[pristine(), None, None]),
            Bootstrap::Wait
        );
    }

    #[test]
    fn a_fresh_node_in_a_running_block_waits_to_be_added_and_never_initializes() {
        // a replacement (or a node whose meta disk was wiped): the others run the block, so its
        // own `initialize` would write a second history at log id 0 and start an election
        assert_eq!(
            bootstrap_decision(3, true, &[running(7), running(7)]),
            Bootstrap::Join
        );
        // one running peer is enough to know, even with the other one down
        assert_eq!(
            bootstrap_decision(3, true, &[running(7), None]),
            Bootstrap::Join
        );
        // two fresh nodes next to one that runs (two replacements at once): never a new block,
        // whose leader would truncate the survivor's log back to index 0
        assert_eq!(
            bootstrap_decision(3, true, &[pristine(), running(3)]),
            Bootstrap::Join
        );
        // a peer that initialized a moment ago (term 1, no leader yet) runs the block too
        let electing = Some(PeerRaft {
            term: 1,
            applied: 0,
            has_leader: false,
        });
        assert_eq!(
            bootstrap_decision(3, true, &[electing, pristine()]),
            Bootstrap::Join
        );
        // a node that is not among the block's rows never initializes
        assert_eq!(
            bootstrap_decision(3, false, &[pristine(), pristine()]),
            Bootstrap::Join
        );
    }
}
