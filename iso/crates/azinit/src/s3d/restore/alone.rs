//! Whether this server is the only one that votes. Only such a server begins with a copy.
//!
//! What happens otherwise: three new servers are there, all three vote, and server 1 begins with the copy. It starts again and stands alone in its
//! new group. Servers 2 and 3 have heard nothing of that. They are two of three, choose server 2, and that one leads the empty group. Server 1 has
//! to follow every leader that was chosen after it. So the accounts of the copy are gone again, and all three say that they are up to date.
//!
//! So the vote goes to one server first:
//!
//! ```text
//!  azctl map voters 1 --among 1     servers 2 and 3 stay in the group and follow. They can choose nobody
//!  azctl map apply
//!  azctl restore                    server 1 begins with the copy, leads, and the others take everything from it
//!  azctl map voters 3               they vote again
//!  azctl map apply
//! ```

use std::collections::BTreeSet;

use crate::s3d::raft::{Earlier, Group, RaftNode, Voters};

/// How far the empty group is, as this server knows it. It has done nothing yet, so both are small.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub term: u64,
    pub index: u64,
}

/// Why this server does not begin with a copy now.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotAlone {
    #[error("the log is being started")]
    NoLog,
    #[error("this server is in no metadata group yet: wait until it leads one of its own")]
    NoGroup,
    #[error("neither the map nor the rows of the block say who votes")]
    NobodyNamed,
    /// The group as it runs. While the voters are being changed, the old ones count as well.
    #[error("the metadata group still has the voters {all:?}. {}", first(.me))]
    OthersVote { me: u64, all: BTreeSet<u64> },
    /// The group follows the map a minute later, also after the restore.
    #[error("the map gives the vote to {all:?}. {}", first(.me))]
    MapNamesOthers { me: u64, all: BTreeSet<u64> },
    #[error("this server votes alone and does not lead yet: order it again in a moment")]
    DoesNotLead,
}

/// What to do before the restore.
fn first(me: &u64) -> String {
    format!(
        "The others could choose a leader without the restored server, and its accounts would be gone again. Leave the vote to this one first: `azctl map voters 1 --among {me}` and `azctl map apply`. After the restore the others get their votes back the same way"
    )
}

/// Whether nobody but server `me` votes, in the group as it runs and in `named`, the group of the map.
///
/// # Errors
/// See [`NotAlone`].
pub fn votes_alone(me: u64, raft: &RaftNode, named: Option<&Group>) -> Result<(), NotAlone> {
    let only = BTreeSet::from([me]);
    let sets = match raft.voters(&Earlier::Never) {
        Voters::Are(sets) => sets,
        Voters::Newcomer | Voters::NotSaid => return Err(NotAlone::NoGroup),
        Voters::NoCore => return Err(NotAlone::NoLog),
    };
    if sets.iter().any(|set| *set != only) {
        let all = sets.into_iter().flatten().collect();
        return Err(NotAlone::OthersVote { me, all });
    }
    let named = named.ok_or(NotAlone::NobodyNamed)?;
    if *named.voters() != only {
        let all = named.voters().clone();
        return Err(NotAlone::MapNamesOthers { me, all });
    }
    Ok(())
}

/// The place of a server that votes alone and leads.
///
/// # Errors
/// See [`NotAlone`].
pub async fn leads_alone(
    me: u64,
    raft: &RaftNode,
    named: Option<&Group>,
) -> Result<Place, NotAlone> {
    votes_alone(me, raft, named)?;
    if !raft.is_leader().await {
        return Err(NotAlone::DoesNotLead);
    }
    let metrics = raft.metrics();
    Ok(Place {
        term: metrics.current_term,
        index: metrics.last_log_index.unwrap_or(0),
    })
}
