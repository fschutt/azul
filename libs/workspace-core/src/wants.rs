//! What a person wants to do with the app: the one question of a new account, with several answers. They say which areas the window shows
//! from the start and what the Overview offers to do first. They forbid nothing: what a person may do is a role's
//! ([`crate::admin_model::Role`]), and the answers can be changed in the settings at any time.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// An answer to "What do you want to do first?". The order is the one of the question.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Want {
    /// "Mail, calendar and files for my company".
    Office,
    /// "Set up a club, a family or a team".
    Team,
    /// "Publish a website".
    Website,
    /// "Write and publish software".
    Software,
    /// "Look after other companies".
    Companies,
    /// "Show everything": no answer but a line below them, it ends the question at once.
    Everything,
}

impl Want {
    /// The answers, in the order of the question.
    pub const ANSWERS: [Want; 5] = [Want::Office, Want::Team, Want::Website, Want::Software, Want::Companies];
    /// Everything that can be ticked in the settings: the answers and "Show everything".
    pub const ALL: [Want; 6] = [Want::Office, Want::Team, Want::Website, Want::Software, Want::Companies, Want::Everything];

    /// The name scripts and ids know it by.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Want::Office => "office",
            Want::Team => "team",
            Want::Website => "website",
            Want::Software => "software",
            Want::Companies => "companies",
            Want::Everything => "everything",
        }
    }
}

/// How much a page says at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    /// How it stands in plain words and the next step. The rest is behind "Details".
    Plain,
    /// Everything.
    Full,
}

/// The answers that were ticked. None of them: the question was not answered yet.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Wants(BTreeSet<Want>);

impl Wants {
    /// The answers in `ticked`.
    #[must_use]
    pub fn of(ticked: &[Want]) -> Wants {
        Wants(ticked.iter().copied().collect())
    }

    /// Whether the question is still to be asked.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `want` was ticked.
    #[must_use]
    pub fn has(&self, want: Want) -> bool {
        self.0.contains(&want)
    }

    /// What was ticked, in the order of the question.
    pub fn iter(&self) -> impl Iterator<Item = Want> + '_ {
        self.0.iter().copied()
    }

    /// The same answers with `want` ticked, or without it when it was.
    #[must_use]
    pub fn toggled(&self, want: Want) -> Wants {
        let mut wants = self.0.clone();
        if !wants.remove(&want) {
            wants.insert(want);
        }
        Wants(wants)
    }

    /// How much the pages say: whoever runs servers and software sees the whole of it, everybody else what they need.
    #[must_use]
    pub fn depth(&self) -> Depth {
        let technical = self.iter().any(|want| match want {
            Want::Software | Want::Companies | Want::Everything => true,
            Want::Office | Want::Team | Want::Website => false,
        });
        if technical { Depth::Full } else { Depth::Plain }
    }

    /// The names of what was ticked, as a scenario reads them.
    #[must_use]
    pub fn names(&self) -> String {
        self.iter().map(Want::name).collect::<Vec<_>>().join(" ")
    }
}

#[cfg(test)]
#[path = "wants_test.rs"]
mod wants_test;
