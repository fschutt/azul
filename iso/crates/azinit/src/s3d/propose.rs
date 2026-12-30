//! How an entry of the metadata group gets to the server that leads it, and what the caller hears when it does not.

use std::future::Future;
use std::time::Duration;

use azlin_proto::raft::{RaftRequest, RaftResponse};
use azlin_proto::rpc::ProposeReply;

use super::cluster::ClusterError;
use super::raft::ProposeError;
use super::{forwarded, Forwarded, NodeError, LEADER_WAIT, PROPOSE_ATTEMPTS};

/// The metadata group, as somebody sees it who has an entry for it.
pub(super) trait Group: Sync {
    /// The number of this server.
    fn me(&self) -> u64;

    /// Who leads. It waits for an election out of what is left of `wait`.
    fn leader(&self, wait: &mut Duration) -> impl Future<Output = Option<u64>> + Send;

    /// Puts the entry into the log here. This server leads, or did a moment ago.
    fn here(
        &self,
        entry: &RaftRequest,
        id: [u8; 16],
    ) -> impl Future<Output = Result<RaftResponse, ProposeError>> + Send;

    /// Hands the entry to another server.
    fn there(
        &self,
        leader: u64,
        entry: &RaftRequest,
        id: [u8; 16],
    ) -> impl Future<Output = Result<ProposeReply, ClusterError>> + Send;
}

/// Whether an entry was handed to a server that led the group and does not any more.
///
/// Such a server answers "not the leader" in two cases that look the same: it never led, or it wrote the entry into
/// its log and took it out again when the next leader had another one in its place. In the second case a third server
/// may still hold the entry and bring it back when it leads. One example: five servers vote, the entry is on two of
/// them, a third becomes leader and stops at once, and then the second of the two is elected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Offered {
    /// Nobody took it.
    ToNobody,
    /// A server took it or not, and said that it does not lead.
    ToOneThatDoesNotLead,
}

impl Offered {
    /// What the caller hears of a proposal that ends in `why`: "nothing was logged" only when that is certain.
    fn ends(self, why: NodeError) -> NodeError {
        match (self, why) {
            (Offered::ToOneThatDoesNotLead, NodeError::Unavailable(why)) => {
                NodeError::MaybeApplied(format!(
                    "{why}; before that the leader changed, so it may still apply"
                ))
            }
            (Offered::ToNobody | Offered::ToOneThatDoesNotLead, why) => why,
        }
    }
}

/// Brings an entry to whoever leads, and tries again while an election runs. Every try has the same `id`, so the
/// entry applies once however often it arrives.
pub(super) async fn propose(
    group: &impl Group,
    entry: &RaftRequest,
    id: [u8; 16],
) -> Result<RaftResponse, NodeError> {
    let mut last = String::new();
    let mut offered = Offered::ToNobody;
    let mut wait = LEADER_WAIT;
    for attempt in 0..PROPOSE_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(200 * u64::from(attempt))).await;
        }
        let Some(leader) = group.leader(&mut wait).await else {
            last = "no leader".into();
            continue;
        };
        if leader == group.me() {
            match group.here(entry, id).await {
                Ok(said) => return Ok(said),
                Err(ProposeError::NotLeader(_)) => offered = Offered::ToOneThatDoesNotLead,
                Err(ProposeError::NotProposed(why)) => {
                    return Err(offered.ends(NodeError::Unavailable(why)))
                }
                Err(ProposeError::MaybeApplied(why)) => return Err(NodeError::MaybeApplied(why)),
                Err(ProposeError::Fatal(why)) => return Err(NodeError::Internal(why)),
            }
            continue;
        }
        match forwarded(group.there(leader, entry, id).await) {
            Forwarded::Done(said) => return said.map_err(|why| offered.ends(why)),
            // not sent
            Forwarded::Again(Some(why)) => last = why,
            Forwarded::Again(None) => offered = Offered::ToOneThatDoesNotLead,
        }
    }
    Err(offered.ends(NodeError::Unavailable(format!("no majority: {last}"))))
}

#[cfg(test)]
#[path = "propose_test.rs"]
mod tests;
