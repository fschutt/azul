//! Raising the version of a cluster: when it is allowed, and what else a map may change with it.

use azlin_proto::placement::map::{ClusterMap, ServerId};
use azlin_proto::units::Secs;

use crate::version::{ClusterVersion, Release};

/// What a server says about itself, and how long ago it said so by the clock of the database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub server: ServerId,
    pub release: Release,
    pub age: Secs,
}

/// Why a server holds the next version up.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Holds {
    #[error("server {server} has not said which release it runs")]
    Silent { server: ServerId },
    #[error("server {server} was heard {} s ago for the last time", .age.get())]
    LongAgo { server: ServerId, age: Secs },
    #[error(
        "server {server} runs {release}, which does not read version {needs}: update it first"
    )]
    TooOld {
        server: ServerId,
        release: String,
        needs: ClusterVersion,
    },
}

/// Whether the cluster can go to its next version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Raise {
    /// Every server reads this one.
    To(ClusterVersion),
    /// Every server was heard, and none of them runs a release with a newer version.
    Newest,
    /// These servers have to be updated or heard first, all of them and not only the first.
    Waits(Vec<Holds>),
}

/// Whether every member of `map` runs a release that reads the next version. A server that says nothing holds it up: it could be the one
/// that comes back tomorrow with the old release. What servers say that are not in the map does not count.
#[must_use]
pub fn may_raise(map: &ClusterMap, said: &[Said], heard_within: Secs) -> Raise {
    let next = ClusterVersion::of(map).next();
    let newest_of = |server: ServerId| {
        said.iter()
            .filter(|said| said.server == server)
            .min_by_key(|said| said.age)
    };
    let holds: Vec<Holds> = map
        .members()
        .filter_map(|member| {
            let server = member.id;
            match newest_of(server) {
                None => Some(Holds::Silent { server }),
                Some(said) if said.age > heard_within => Some(Holds::LongAgo {
                    server,
                    age: said.age,
                }),
                Some(said) if !said.release.reads(next) => Some(Holds::TooOld {
                    server,
                    release: said.release.name.clone(),
                    needs: next,
                }),
                Some(_) => None,
            }
        })
        .collect();
    let all_too_old = holds.len() == map.members().count()
        && holds.iter().all(|why| matches!(why, Holds::TooOld { .. }));
    match (all_too_old, holds.is_empty()) {
        // also a cluster without a server: there is nothing to raise yet
        (true, _) => Raise::Newest,
        (false, true) => Raise::To(next),
        (false, false) => Raise::Waits(holds),
    }
}

/// What a map does with the two version numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// It leaves both as they are.
    Unchanged,
    /// It raises the version of the cluster, and changes nothing else.
    Raises(ClusterVersion),
    /// It brings another placement function: pieces move, as with any planned change.
    Moves,
}

/// Why a map must not be signed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum BadStep {
    #[error("a version of the cluster goes back: {from} to {to}")]
    Back { from: u32, to: u32 },
    #[error("a version of the cluster is left out: {from} to {to}")]
    Skipped { from: u32, to: u32 },
    #[error("a map that raises the version of the cluster changes nothing else: raise it in a map of its own")]
    NotAlone,
    #[error("this map does not follow the one before it")]
    NotNext,
}

/// What `next` does with the versions of `below`, the map before it. `azctl` asks this before it signs.
///
/// A version is raised alone, so that it is known afterwards which change made a server stumble, and so that no server takes a new form
/// and a move of its disks at once.
///
/// # Errors
/// Why `next` must not be signed.
pub fn check_step(below: &ClusterMap, next: &ClusterMap) -> Result<Step, BadStep> {
    let mut alone = below.successor(next.created_at);
    if next.epoch != alone.epoch || next.prev != alone.prev {
        return Err(BadStep::NotNext);
    }
    one_up(below.cluster_version, next.cluster_version)?;
    one_up(below.placement_version, next.placement_version)?;
    if next.cluster_version != below.cluster_version {
        alone.cluster_version = next.cluster_version;
        return if alone == *next {
            Ok(Step::Raises(ClusterVersion::of(next)))
        } else {
            Err(BadStep::NotAlone)
        };
    }
    Ok(if next.placement_version == below.placement_version {
        Step::Unchanged
    } else {
        Step::Moves
    })
}

fn one_up(from: u32, to: u32) -> Result<(), BadStep> {
    if to < from {
        Err(BadStep::Back { from, to })
    } else if to - from > 1 {
        Err(BadStep::Skipped { from, to })
    } else {
        Ok(())
    }
}

#[cfg(test)]
#[path = "finalize_test.rs"]
mod tests;
