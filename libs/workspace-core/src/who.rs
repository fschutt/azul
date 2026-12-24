//! Who a person is: the one question of a new account. The answer says which areas the window shows from the start and what the Overview
//! offers to do first. It forbids nothing: what a person may do is a role's ([`crate::admin_model::Role`]), and the answer can be changed in the
//! settings at any time.

use serde::{Deserialize, Serialize};

/// The answer to "What describes you best?".
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Who {
    /// The question was not answered yet.
    #[default]
    NotSaid,
    /// "I have a shop or a business".
    Business,
    /// "I work with a team".
    Team,
    /// "I build websites and software".
    Builder,
    /// "I'm an experienced user": everything is shown.
    Experienced,
}

impl Who {
    /// The answers, in the order of the question.
    pub const ANSWERS: [Who; 4] = [Who::Business, Who::Team, Who::Builder, Who::Experienced];

    /// The name scripts and ids know it by.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Who::NotSaid => "not-said",
            Who::Business => "business",
            Who::Team => "team",
            Who::Builder => "builder",
            Who::Experienced => "experienced",
        }
    }

    /// Whether the question is still to be asked. By reference: serde asks so.
    #[allow(clippy::trivially_copy_pass_by_ref)]
    #[must_use]
    pub const fn is_open(&self) -> bool {
        match self {
            Who::NotSaid => true,
            Who::Business | Who::Team | Who::Builder | Who::Experienced => false,
        }
    }
}

#[cfg(test)]
#[path = "who_test.rs"]
mod who_test;
