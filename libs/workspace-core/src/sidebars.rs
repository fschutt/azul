//! The two sidebars of the window, one above the other: the areas, and the pages of the area that is open. Which of them a person closed
//! is kept at the account, as the answers of [`crate::wants`] are.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// One of the two sidebars, in their order from the top.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Bar {
    /// The areas of the window.
    Areas,
    /// The pages of the area that is open.
    Pages,
}

impl Bar {
    /// Both, from the top.
    pub const ALL: [Bar; 2] = [Bar::Areas, Bar::Pages];

    /// The name scripts and ids know it by.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Bar::Areas => "areas",
            Bar::Pages => "pages",
        }
    }
}

/// Whether a sidebar shows its rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fold {
    Open,
    /// Its heading is all that shows.
    Closed,
}

/// The sidebars that a person closed. A new account has none.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ClosedBars(BTreeSet<Bar>);

impl ClosedBars {
    /// Whether nothing is closed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// How `bar` stands.
    #[must_use]
    pub fn fold(&self, bar: Bar) -> Fold {
        if self.0.contains(&bar) {
            Fold::Closed
        } else {
            Fold::Open
        }
    }

    /// Opens or closes `bar`.
    pub fn set(&mut self, bar: Bar, fold: Fold) {
        match fold {
            Fold::Open => self.0.remove(&bar),
            Fold::Closed => self.0.insert(bar),
        };
    }

    /// The names of the closed ones, as a scenario reads them.
    #[must_use]
    pub fn names(&self) -> String {
        self.0.iter().map(|bar| bar.name()).collect::<Vec<_>>().join(" ")
    }
}

#[cfg(test)]
#[path = "sidebars_test.rs"]
mod sidebars_test;
