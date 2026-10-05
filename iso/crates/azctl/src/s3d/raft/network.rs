//! `RaftNetwork` over the internal RPC (`/raft/append`, `/raft/vote`, `/raft/snapshot`), postcard bodies.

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

#[derive(Clone)]
pub struct Factory {
    pub client: Arc<Client>,
}

pub struct Network {
    target: u64,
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

fn map_err<E: std::error::Error>(e: ClusterError) -> RPCError<u64, BasicNode, E> {
    match e {
        ClusterError::Unreachable(m) | ClusterError::Timeout(m) => {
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
