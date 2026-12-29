//! What the list says. A program with a language of its own gives the words for each; the English ones are here.

use azlin_watch::{
    alert::Weight,
    board::{Approved, Life, ServerRow},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Word {
    Watched,
    NotWatched,
    NeverHeard,
    Heard,
    Silent,
    NotKnown,
    NotApproved,
    Approved,
    OtherState,
    NoAlerts,
    Critical,
    Warning,
    Note,
    Seen,
    CopyPrompt,
    MoreSince,
    NotShown,
}

impl Word {
    pub const ALL: [Word; 17] = [
        Word::Watched,
        Word::NotWatched,
        Word::NeverHeard,
        Word::Heard,
        Word::Silent,
        Word::NotKnown,
        Word::NotApproved,
        Word::Approved,
        Word::OtherState,
        Word::NoAlerts,
        Word::Critical,
        Word::Warning,
        Word::Note,
        Word::Seen,
        Word::CopyPrompt,
        Word::MoreSince,
        Word::NotShown,
    ];

    #[must_use]
    pub const fn english(self) -> &'static str {
        match self {
            Word::Watched => "Watched",
            Word::NotWatched => "Not watched",
            Word::NeverHeard => "Never heard",
            Word::Heard => "Heard",
            Word::Silent => "Silent",
            Word::NotKnown => "Not known",
            Word::NotApproved => "State not approved",
            Word::Approved => "State approved",
            Word::OtherState => "Other state than approved",
            Word::NoAlerts => "No alerts",
            Word::Critical => "Critical",
            Word::Warning => "Warning",
            Word::Note => "Note",
            Word::Seen => "Seen",
            Word::CopyPrompt => "Copy prompt",
            // between a number and a time: "312 more since 2026-12-28 02:14 UTC"
            Word::MoreSince => "more since",
            // after a number: "102 not shown"
            Word::NotShown => "not shown",
        }
    }

    #[must_use]
    pub const fn of_weight(weight: Weight) -> Word {
        match weight {
            Weight::Critical => Word::Critical,
            Weight::Warning => Word::Warning,
            Weight::Note => Word::Note,
        }
    }

    /// Whether a server is heard, and whether its state was approved.
    #[must_use]
    pub const fn of_server(server: &ServerRow) -> (Word, Word) {
        let life = match server.life {
            Life::ThisServer => Word::Watched,
            Life::Off => Word::NotWatched,
            Life::NeverHeard => Word::NeverHeard,
            Life::Heard { .. } => Word::Heard,
            Life::Silent { .. } => Word::Silent,
            Life::NotKnown => Word::NotKnown,
        };
        let approved = match server.approved {
            Approved::NotYet => Word::NotApproved,
            Approved::Yes { .. } => Word::Approved,
            Approved::Other => Word::OtherState,
            Approved::NotKnown => Word::NotKnown,
        };
        (life, approved)
    }
}

#[cfg(test)]
#[path = "words_test.rs"]
mod tests;
