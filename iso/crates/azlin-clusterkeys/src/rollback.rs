//! Going back to the release before.
//!
//! A server goes back by itself when a new release does not start or falls over and over. That is safe only as long as the version of the
//! cluster is the one that the older release knows: after it was raised, the disks and the log hold forms that the older release does not
//! read. Then the way out is a newer release.

use azlin_proto::placement::map::ClusterMap;

use crate::version::{ClusterVersion, Release};

/// Who wants to go back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    /// The server, after it has fallen a few times.
    Itself,
    Operator,
}

/// A way back that is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WayBack {
    /// The version was not raised since the installation.
    Open,
    /// It was raised, and the older release reads it all the same. The operator is told that a newer release is the better way.
    OpenButRaised,
}

/// Why a server does not go back, or does not start.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NoWay {
    #[error("the cluster went from version {installed} to {now} since this release was installed: only an operator may go back, and a newer release is the better way")]
    Raised {
        installed: ClusterVersion,
        now: ClusterVersion,
    },
    #[error("{release} reads the formats up to version {reads}, and the cluster is at {now}: it would not read its own disks")]
    CannotRead {
        release: String,
        reads: ClusterVersion,
        now: ClusterVersion,
    },
}

/// Whether a server may go back to `older`. `installed` is the version that the cluster had when the release of now was installed.
///
/// # Errors
/// Why it may not.
pub fn may_go_back(
    who: Who,
    now: ClusterVersion,
    installed: ClusterVersion,
    older: &Release,
) -> Result<WayBack, NoWay> {
    reads(older, now)?;
    match (now == installed, who) {
        (true, Who::Itself | Who::Operator) => Ok(WayBack::Open),
        (false, Who::Operator) => Ok(WayBack::OpenButRaised),
        (false, Who::Itself) => Err(NoWay::Raised { installed, now }),
    }
}

/// Whether `release` may start in the cluster of `map`. Asked before it writes anything.
///
/// # Errors
/// The cluster writes forms that this release does not read.
pub fn may_start(release: &Release, map: &ClusterMap) -> Result<(), NoWay> {
    reads(release, ClusterVersion::of(map))
}

fn reads(release: &Release, now: ClusterVersion) -> Result<(), NoWay> {
    if release.reads(now) {
        Ok(())
    } else {
        Err(NoWay::CannotRead {
            release: release.name.clone(),
            reads: release.reads_up_to,
            now,
        })
    }
}

#[cfg(test)]
#[path = "rollback_test.rs"]
mod tests;
