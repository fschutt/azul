//! Who wrote something, and the id every character, item and step has for good.

use std::fmt;

/// A member of the space the document lives in, as the log and the peers name them.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Person(pub [u8; 16]);

/// One session of one person: a document opened on a device. It numbers what it writes without gaps, so
/// a number is never used for two things. A device that lost its journal takes a new session.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Actor {
    pub person: Person,
    pub session: u64,
}

/// The id of a character, an item or a step.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Id {
    pub actor: Actor,
    pub n: u64,
}

impl Id {
    /// The id `k` further on.
    #[must_use]
    pub fn plus(self, k: u64) -> Id {
        Id { actor: self.actor, n: self.n.saturating_add(k) }
    }

    /// The id before this one of the same session.
    #[must_use]
    pub fn before(self) -> Option<Id> {
        self.n.checked_sub(1).map(|n| Id { actor: self.actor, n })
    }
}

impl fmt::Debug for Person {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c, ..] = self.0;
        write!(f, "{a:02x}{b:02x}{c:02x}")
    }
}

impl fmt::Debug for Actor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}/{:x}", self.person, self.session)
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}:{}", self.actor, self.n)
    }
}
