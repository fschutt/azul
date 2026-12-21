//! What a host can do, as flags the UI reads: a control for a capability the host does not
//! have is hidden, never a button that fails. A flag is [`Cap::Yes`], [`Cap::No`] or
//! [`Cap::Unknown`]; an unknown one is tried once and a refusal is remembered
//! ([`Capabilities::learned_no`]). Presets are per forge; a self-hosted version can differ, which
//! is why the answer of the host outranks the preset.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::ForgeKind;

/// One thing a forge may or may not do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    IssuesWrite,
    Labels,
    Milestones,
    AssigneesMultiple,
    ChangesCreate,
    ChangesDraft,
    ReviewInline,
    ReviewBatch,
    Approve,
    RequestChanges,
    RequestReviewers,
    ThreadsResolvable,
    Suggestions,
    MergeMethods,
    AutoMerge,
    Checks,
    RunsList,
    RunsRerun,
    RunsCancel,
    Logs,
    Artifacts,
    Releases,
    BranchProtectionView,
    Notifications,
    Search,
    Graphql,
    Etag,
    Reactions,
}

/// Every capability, in the order the UI lists them.
pub static ALL: [Capability; 28] = [
    Capability::IssuesWrite,
    Capability::Labels,
    Capability::Milestones,
    Capability::AssigneesMultiple,
    Capability::ChangesCreate,
    Capability::ChangesDraft,
    Capability::ReviewInline,
    Capability::ReviewBatch,
    Capability::Approve,
    Capability::RequestChanges,
    Capability::RequestReviewers,
    Capability::ThreadsResolvable,
    Capability::Suggestions,
    Capability::MergeMethods,
    Capability::AutoMerge,
    Capability::Checks,
    Capability::RunsList,
    Capability::RunsRerun,
    Capability::RunsCancel,
    Capability::Logs,
    Capability::Artifacts,
    Capability::Releases,
    Capability::BranchProtectionView,
    Capability::Notifications,
    Capability::Search,
    Capability::Graphql,
    Capability::Etag,
    Capability::Reactions,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Cap {
    Yes,
    No,
    #[default]
    Unknown,
}

/// The flags of one host.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Capabilities {
    flags: BTreeMap<Capability, Cap>,
}

impl Capabilities {
    /// Every flag unknown: a forge we have no preset for.
    #[must_use]
    pub fn unknown() -> Self {
        Capabilities::default()
    }

    /// The preset of `forge` (from the matrix in the forge brief; the host's answers refine it).
    #[must_use]
    pub fn preset(forge: ForgeKind) -> Self {
        let mut caps = Capabilities::unknown();
        match forge {
            ForgeKind::Github => {
                for c in ALL {
                    caps.set(c, Cap::Yes);
                }
            }
            ForgeKind::Gitlab => {
                for c in ALL {
                    caps.set(c, Cap::Yes);
                }
                // No general ETag is documented; "requested changes" and several assignees
                // depend on the version and the plan.
                caps.set(Capability::Etag, Cap::Unknown);
                caps.set(Capability::RequestChanges, Cap::Unknown);
                caps.set(Capability::AssigneesMultiple, Cap::Unknown);
            }
            ForgeKind::Forgejo => {
                for c in ALL {
                    caps.set(c, Cap::Yes);
                }
                // What Forgejo 17's API has no call for. No ETag was seen on its answers.
                caps.set(Capability::Graphql, Cap::No);
                caps.set(Capability::ThreadsResolvable, Cap::No);
                caps.set(Capability::Etag, Cap::No);
                // An older server, or Gitea, may have no runs and logs in its API.
                for c in [
                    Capability::RunsList,
                    Capability::RunsRerun,
                    Capability::RunsCancel,
                    Capability::Logs,
                    Capability::Artifacts,
                ] {
                    caps.set(c, Cap::Unknown);
                }
            }
            ForgeKind::Bitbucket => {
                caps.set(Capability::Graphql, Cap::No);
                caps.set(Capability::ReviewBatch, Cap::No);
                caps.set(Capability::ChangesDraft, Cap::Unknown);
            }
        }
        caps
    }

    /// The copy in the repository's own refs ([`crate::offline`]): it can be read and nothing
    /// else, so every flag is `No` and the UI hides the controls. The write flags turn to `Yes`
    /// when items can be written to the refs (FORGE-13).
    #[must_use]
    pub fn offline() -> Self {
        let mut caps = Capabilities::unknown();
        for c in ALL {
            caps.set(c, Cap::No);
        }
        caps
    }

    /// The flag of `capability`.
    #[must_use]
    pub fn get(&self, capability: Capability) -> Cap {
        self.flags.get(&capability).copied().unwrap_or_default()
    }

    /// Sets a flag.
    pub fn set(&mut self, capability: Capability, value: Cap) {
        self.flags.insert(capability, value);
    }

    /// Whether the UI shows the control: everything but a flag that is `No`. An unknown one is
    /// shown and tried; a refusal flips it ([`Capabilities::learned_no`]).
    #[must_use]
    pub fn offers(&self, capability: Capability) -> bool {
        self.get(capability) != Cap::No
    }

    /// The host refused (404 / 405 / 501 for the endpoint): remember it.
    pub fn learned_no(&mut self, capability: Capability) {
        self.set(capability, Cap::No);
    }

    /// The host did it: remember it.
    pub fn learned_yes(&mut self, capability: Capability) {
        self.set(capability, Cap::Yes);
    }
}

#[cfg(test)]
#[path = "caps_test.rs"]
mod caps_test;
