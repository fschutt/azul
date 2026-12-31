//! `GET /admin/status` `time_check`: whether the server knows what time it is, and what waits because it does not.
//!
//! A server deletes many things because time went by: a file that was deleted thirty days ago, an upload that nobody finished. With a wrong
//! clock it would delete them too early. So it compares its clock with signed answers of time servers, and while the two do not fit, these
//! deletions wait. Everything else goes on.
//!
//! The leader of the metadata group also writes the time into every entry, and waits end by that time. `entries` says whether the group is
//! sure of it, and `others` names the server whose clock is wrong.
//!
//! Example: the clock of a server jumps 400 days ahead. `clock` says `not_certain` with `too_far_off`, `deletions` says `waiting`, and
//! uploads and downloads work as before.

use serde::{Deserialize, Serialize};

use crate::units::Secs;

/// What a server says about its clock, and about the deletions that go by it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct TimeCheck {
    /// Whether the clock can be used.
    pub clock: ClockState,
    /// For how long `clock` has been certain, or for how long it has not. It is counted without the clock that is in question.
    pub clock_for: Secs,
    /// Whether deletions wait.
    pub deletions: Deletions,
    /// For how long the deletions have been waiting, or have been allowed.
    pub deletions_for: Secs,
    /// The time servers of the last round of questions, with what each of them said.
    pub asked: Vec<TimeServer>,
    /// The time that this server writes into the entries of the metadata log.
    pub entries: EntryTimes,
    /// What the other voters say about their clocks. The leader hears it with every heartbeat; on another server this is empty or old.
    pub others: Vec<OtherClock>,
}

/// The time in the entries of the metadata log. The server that leads the group makes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum EntryTimes {
    /// This server has made none: another one leads.
    #[default]
    NotMade,
    /// The clock of the leader and those of most voters fit the signed time.
    Agreed,
    /// The time goes on, and it is not certain that it is the right one. Files are saved, and people sign in. No wait begins and none ends,
    /// for example the 48 hours of a new device.
    NotAgreed {
        /// Why, for a person.
        text: String,
    },
    /// Every entry gets the time of the one before it, until a clock can be used again. The same waits as above.
    StandStill {
        /// Why, for a person.
        text: String,
    },
}

/// What another voter last said about its clock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct OtherClock {
    /// The number of that server.
    pub server: u64,
    /// What it said.
    pub said: ClockSaid,
    /// How long ago.
    pub ago: Secs,
}

/// What a voter says about its clock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
#[serde(rename_all = "snake_case", tag = "clock")]
pub enum ClockSaid {
    /// It fits the signed time.
    Fits {
        /// How far it is ahead of the clock of the server that gives this status. A minus: it is behind.
        ahead_of_mine_ms: i64,
    },
    /// That server has no signed time to compare it with.
    NotCompared {
        /// How far it is ahead of the clock of the server that gives this status.
        ahead_of_mine_ms: i64,
    },
    /// It is wrong.
    Wrong,
}

/// Whether the clock of a server can be used.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum ClockState {
    /// It fits the signed time.
    Certain {
        /// How far it is ahead of it. A minus: it is behind.
        ahead_ms: i64,
    },
    /// It does not fit, or the signed time is not known. The deletions that go by time wait.
    NotCertain {
        /// The reason, as a word that stays the same.
        why: ClockDoubt,
        /// The same for a person, with its numbers.
        text: String,
    },
    /// The server has not said it.
    #[default]
    NotSaid,
}

/// Why a server does not trust its clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClockDoubt {
    /// The time servers that the map of the cluster names cannot be asked, for example because a key is none, or the server lost its copy
    /// of the map. The text beside it says which.
    NoServers,
    /// No time server was asked since this server started.
    NotAsked,
    /// Too few of them answered.
    TooFewAnswers,
    /// Their answers contradict each other.
    AnswersDisagree,
    /// The last good answers are too old.
    AnswersTooOld,
    /// The clock is too far from the signed time.
    TooFarOff,
}

/// The deletions that go by time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
#[serde(rename_all = "snake_case", tag = "state")]
pub enum Deletions {
    /// This server wanted to delete no such thing since it started. Only the server that leads the metadata group does.
    #[default]
    NoneDue,
    /// The last one was allowed.
    Allowed,
    /// The last one waits, and is tried again at the next tick.
    Waiting {
        /// The word of `azlin_timeguard::MassWait`, `no-servers` or `no-voters`.
        why: String,
        /// The same for a person.
        text: String,
    },
}

/// What one time server said in the last round of questions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
pub struct TimeServer {
    /// Its address in the settings.
    pub address: String,
    /// Who runs it.
    pub operator: String,
    /// Its answer.
    pub said: ServerAnswer,
}

/// How a time server answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(any(test, feature = "strict-docs"), serde(deny_unknown_fields))]
#[serde(rename_all = "snake_case", tag = "answer")]
pub enum ServerAnswer {
    /// A signed time.
    Time {
        /// How far the clock of the server that asked was ahead of it. A minus: it was behind.
        clock_ahead_ms: i64,
    },
    /// The same, and it does not fit what most of the others say.
    OtherTime {
        /// How far the clock of the server that asked was ahead of it.
        clock_ahead_ms: i64,
    },
    /// No answer came in time.
    Silent {
        /// What came instead, or why it could not be asked.
        text: String,
    },
}

#[cfg(test)]
#[path = "time_doc_test.rs"]
mod tests;
