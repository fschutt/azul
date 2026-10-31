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

/// Makes one [`Network`] per peer for openraft.
#[derive(Clone)]
pub struct Factory {
    /// The cluster RPC client, shared by the [`Network`] of every peer.
    pub client: Arc<Client>,
}

/// openraft's connection to one peer.
pub struct Network {
    /// The peer's node id.
    target: u64,
    /// The shared cluster RPC client.
    client: Arc<Client>,
}

impl RaftNetworkFactory<TypeConfig> for Factory {
    type Network = Network;

    async fn new_client(&mut self, target: u64, _node: &BasicNode) -> Self::Network {
        Network {
            target,
            client: self.client.clone(),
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
        self.client
            .post(self.target, "/raft/snapshot", &rpc, option.hard_ttl())
            .await
            .map_err(map_err)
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
