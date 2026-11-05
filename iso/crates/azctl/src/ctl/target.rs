//! What a destructive command acts on, named in words a person reads (ARCH28 RF26, AR4-3 step 2;
//! REVIEW28 X-AR4-25).
//!
//! `Action.destructive` was a boolean set by hand at 35 sites, and a destructive plan could name
//! nothing it destroys: the confirm said "this deletes something". Now [`Action::destructive`] is
//! the only way to make a destructive action, and it takes [`Targets`], a list that cannot be
//! empty; the action document lists them (`targets`), so the confirm shows what is wiped,
//! revoked or blocked. A command that finds nothing to destroy (a load-balancer sync that deletes
//! no record) is not destructive: [`Action::destroying`] makes either from what it found.
//!
//! A target says whose it is ([`Claim`]): `Own` was read from this environment's registry,
//! `Free` is a place nothing lives at, `Foreign` belongs to somebody else, `Unknown` was named by
//! the command's own arguments and checked against nothing. The claim of a server, resolved
//! against the provider's list and the registry before anything is wiped, is made by
//! `claim_server` (B30-OPS-A, RF26 step 2).
//!
//! [`Action::destructive`]: super::out::Action::destructive
//! [`Action::destroying`]: super::out::Action::destroying

use serde::Serialize;

/// What kind of thing a target is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    /// A rented server at a provider.
    Server,
    /// A node of the cluster.
    Node,
    /// A disk of a node.
    Disk,
    /// A bucket and what is in it.
    Bucket,
    /// A drive of the file service.
    Drive,
    /// A database: the control database, a restore into it.
    Database,
    /// A folder on this computer.
    Folder,
    /// A key: the cluster map's, a signing key.
    Key,
    /// A record at a DNS or load-balancer provider.
    Record,
    /// A name resolvers answer for.
    Name,
    /// A public link.
    Link,
    /// A provider's entry in the configuration.
    Provider,
}

/// Whose a target is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Claim {
    /// Read from this environment's own registry.
    Own,
    /// A place nothing lives at.
    Free,
    /// Somebody else's.
    Foreign,
    /// Named by the command's arguments; checked against nothing.
    Unknown,
}

/// One thing a destructive command acts on, as the confirm shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Target {
    pub kind: TargetKind,
    /// In the operator's words: which one, and where.
    pub words: String,
    pub claim: Claim,
}

impl Target {
    /// `words` of a `kind` the command's arguments named, checked against nothing.
    pub fn new(kind: TargetKind, words: impl Into<String>) -> Target {
        Target {
            kind,
            words: words.into(),
            claim: Claim::Unknown,
        }
    }

    /// `words` of a `kind` read from this environment's own registry.
    pub fn own(kind: TargetKind, words: impl Into<String>) -> Target {
        Target {
            claim: Claim::Own,
            ..Target::new(kind, words)
        }
    }

    /// The same target with `claim`.
    #[must_use]
    pub fn claimed(mut self, claim: Claim) -> Target {
        self.claim = claim;
        self
    }
}

/// A list of targets that is never empty: a destructive action cannot be built without one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Targets(Vec<Target>);

impl Targets {
    /// A list of this one target.
    #[must_use]
    pub fn one(target: Target) -> Targets {
        Targets(vec![target])
    }

    /// The list of `items`, none for an empty one: a command that finds nothing to destroy is not
    /// destructive.
    pub fn of(items: impl IntoIterator<Item = Target>) -> Option<Targets> {
        let list: Vec<Target> = items.into_iter().collect();
        (!list.is_empty()).then_some(Targets(list))
    }

    /// The targets, at least one.
    #[must_use]
    pub fn as_slice(&self) -> &[Target] {
        &self.0
    }

    /// The targets, for the action document.
    pub(crate) fn into_vec(self) -> Vec<Target> {
        self.0
    }
}

#[cfg(test)]
#[path = "target_tests.rs"]
mod tests;
