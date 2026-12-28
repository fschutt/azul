//! Whether an update begins by itself.

use serde::{Deserialize, Serialize};

use crate::part::{Kind, Weight};

/// What the owner chose for a kind on a machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Policy {
    /// Only when a person presses.
    ByPress,
    /// What closes a hole goes in by itself.
    SecurityByItself,
    AllByItself,
}

impl Policy {
    /// The setting before a person chooses one.
    #[must_use]
    pub const fn default_for(kind: Kind) -> Policy {
        match kind {
            Kind::App | Kind::Azci | Kind::Azproxy => Policy::SecurityByItself,
            Kind::Mail | Kind::System | Kind::Framework | Kind::Plugin | Kind::Theme | Kind::Runtime => Policy::ByPress,
        }
    }

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Policy::ByPress => "by-press",
            Policy::SecurityByItself => "security-by-itself",
            Policy::AllByItself => "all-by-itself",
        }
    }
}

/// Whether the first machine runs the new version well.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum First {
    /// This is the first one, or the only one.
    IsThis,
    Good,
    /// It was not updated yet, or nobody knows how it went.
    NotKnown,
    WentBack,
}

/// Whether an update begins now without a press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Begins {
    Now,
    /// It waits for a person.
    ForAPress,
    /// It waits for the first machine.
    ForTheFirst,
}

pub const fn begins(policy: Policy, weight: &Weight, first: First) -> Begins {
    match (policy, weight) {
        (Policy::ByPress, Weight::Security { .. } | Weight::Ordinary) | (Policy::SecurityByItself, Weight::Ordinary) => Begins::ForAPress,
        (Policy::SecurityByItself, Weight::Security { .. }) | (Policy::AllByItself, Weight::Security { .. } | Weight::Ordinary) => match first {
            First::IsThis | First::Good => Begins::Now,
            First::NotKnown => Begins::ForTheFirst,
            First::WentBack => Begins::ForAPress,
        },
    }
}

#[cfg(test)]
#[path = "policy_test.rs"]
mod tests;
