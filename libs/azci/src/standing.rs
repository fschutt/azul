//! Which kept things a run may write, and which it may read besides its own: the directory cache of `actions/cache` (`dircache.rs`), the step cache
//! (`cache_step.rs`), the folders that the native jobs of a repository share (`own_lane.rs`) and the remembered passes (`ci_cache.rs`).
//!
//! The process that starts the run works it out from the commits that it has fetched itself ([`crate::branches::Stands`]) and hands it to the jobs. As
//! on GitHub a run reads what it kept itself and what the main branch kept, and it writes only for itself. Example: a pull
//! request saves a cache with a changed compiler in it. The next job of the main branch, which has the secrets, reads the cache of the main branch.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{branches::Stands, ci_ref::RunRef, dircache::hex_of};

/// Whose kept things a run writes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", content = "of", rename_all = "kebab-case")]
#[must_use]
pub enum KeptFor {
    /// The commit is on the main branch of an approved repository.
    Main,
    /// Any other branch or tag, by its full ref.
    Side(String),
    /// A pull request, by its full ref; without one by its commit.
    Pull(String),
    /// Nobody worked it out: a job that a person starts by itself.
    #[default]
    Unsaid,
}

impl KeptFor {
    /// `at`: the ref that the run is for. `commit`: the one of its files.
    pub fn of(stands: &Stands, at: Option<&RunRef>, commit: Option<&str>) -> KeptFor {
        let name = at.map(RunRef::full).or(commit).unwrap_or_default().to_string();
        match stands {
            Stands::Main => KeptFor::Main,
            Stands::Pull => KeptFor::Pull(name),
            // a branch that gets secrets too is not the main one: what it keeps is its own
            Stands::Named(branch) => KeptFor::Side(format!("refs/heads/{branch}")),
            Stands::Side(_) | Stands::Files | Stands::StartedBelow | Stands::Shut(_) | Stands::NotKnown(_) => KeptFor::Side(name),
        }
    }

    /// The standing of a job that came without one, with the ref that its variables say. They never make it the main branch.
    pub fn or_side(self, full: Option<&str>) -> KeptFor {
        match (self, full) {
            (KeptFor::Unsaid, Some(full)) if !full.is_empty() => match RunRef::parse(full).map(|at| at.what() == crate::ci_ref::Kind::Pull) {
                Ok(false) => KeptFor::Side(full.to_string()),
                Ok(true) | Err(_) => KeptFor::Pull(full.to_string()),
            },
            (standing, _) => standing,
        }
    }

    pub fn is_pull(&self) -> bool {
        match self {
            KeptFor::Pull(_) => true,
            KeptFor::Main | KeptFor::Side(_) | KeptFor::Unsaid => false,
        }
    }

    pub fn is_main(&self) -> bool {
        match self {
            KeptFor::Main => true,
            KeptFor::Side(_) | KeptFor::Pull(_) | KeptFor::Unsaid => false,
        }
    }

    /// The name of its folder. A ref is a text of somebody else, so it goes in as a digest, and a branch never has the name of a pull request.
    pub fn folder(&self) -> PathBuf {
        PathBuf::from(match self {
            KeptFor::Main => "main".to_string(),
            KeptFor::Side(full) => format!("side-{}", &hex_of(full.as_bytes())[..32]),
            KeptFor::Pull(full) => format!("pull-{}", &hex_of(full.as_bytes())[..32]),
            KeptFor::Unsaid => "unsaid".to_string(),
        })
    }
}

#[cfg(test)]
#[path = "standing_test.rs"]
mod tests;
