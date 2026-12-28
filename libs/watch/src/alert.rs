//! What is told: one thing that was seen, with its weight and what else was there at that moment.

use serde::{Deserialize, Serialize};

use crate::{
    item::{Item, Kind, Mark},
    machine::Finding,
};

/// The most lines and bytes that come with an alert.
pub const MOST_LINES: usize = 200;
pub const MOST_LINE: usize = 400;

/// How much an alert weighs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Weight {
    /// Kept, and rings nowhere.
    Note,
    Warning,
    /// Somebody may have broken in.
    Critical,
}

impl Weight {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Weight::Note => "note",
            Weight::Warning => "warning",
            Weight::Critical => "critical",
        }
    }
}

/// What is known about where a change comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Cause {
    /// Nobody said that it would come.
    NotSaid,
    /// A release that the owner signed.
    Release { version: String },
    /// The owner signed that it would come: the number of that text.
    Expected { number: u64 },
    /// An update that the owner signed went back to the program that was there before it.
    WentBack,
    /// The package manager says that the file is its own and unchanged. Root can forge that.
    Package { name: String },
    /// A job of azci on this server.
    Job,
    #[serde(other)]
    NotKnown,
}

/// How the watch before this one ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ending {
    /// It said that it was asked to end.
    Asked,
    /// It said nothing: it was killed, or it crashed.
    Killed,
    #[serde(other)]
    NotKnown,
}

/// A wall around a program that is not trusted. It counts the calls to the kernel that it refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Wall {
    /// Around the apps of a website.
    Runner,
    /// Around a job of azci.
    JobBox,
    #[serde(other)]
    NotKnown,
}

impl Wall {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Wall::Runner => "the wall around the apps",
            Wall::JobBox => "the wall around a job",
            Wall::NotKnown => "a wall",
        }
    }
}

/// What was seen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum What {
    /// An item is there that was not meant to be.
    Added { item: Item, is: Mark, cause: Cause },
    Changed { item: Item, was: Mark, is: Mark, cause: Cause },
    Removed { item: Item, was: Mark, cause: Cause },
    /// An item that was told is as it is meant to be again.
    Back { item: Item },
    /// A service of ours started a program that it never starts.
    Child { service: String, program: String, process: u32 },
    /// A wall refused so many calls since the last look.
    Refused { wall: Wall, count: u64 },
    /// Somebody opened a file that looks like a key and that nothing of ours opens ([`crate::canary`]).
    Touched { canary: String },
    /// A service of ours that talks to nobody outside of the server has a connection to there.
    Connected { service: String, address: String, port: u16 },
    /// An advisory touches a program of others that is used here. Not `is_sure`: which versions it means cannot be read.
    Hole { program: String, version: String, id: String, is_sure: bool, mended: Option<String> },
    /// A list of advisories has not answered since then: a new hole would not be known here.
    NotLooked { source: String, since_ms: u64 },
    /// The server itself is not in order.
    Weak { finding: Finding },
    /// An update left a part closed, or worse than before ([`crate::left`]).
    Left { left: Left },
    /// What was left of a part is gone: it is open again, or a person decided.
    LeftNoMore { left: Left },
    /// So many files in the folder of the updates are not in the known form.
    LeftNotRead { files: u64 },
    /// Somebody signed in over ssh. `has_shell`: the account is one for people.
    SignIn { user: String, has_shell: bool },
    /// The watch was started again although the server was not.
    BeganAgain { ended: Ending, cause: Cause },
    /// The watch was asked to end.
    Ends,
    /// So many alerts were left out, because nobody took them.
    LeftOut { count: u64 },
    /// Another server has given no sign of life since then.
    Silent { server: String, since_ms: u64 },
    HeardAgain { server: String },
    /// This server hears none of the others: the fault may be its own line.
    HearsNobody { since_ms: u64 },
    /// Another server goes by a list that the owner did not sign for it.
    OtherBaseline { server: String },
    /// Alerts of another server never came: it says that it made more than are here.
    AlertsMissing { server: String, count: u64 },
    #[serde(other)]
    NotKnown,
}

impl What {
    /// How much it weighs. A change that is explained is a note.
    #[must_use]
    pub fn weight(&self) -> Weight {
        match self {
            What::Added { item, cause, .. } => explained(cause).unwrap_or(if is_loopback(item) { Weight::Note } else { Weight::Critical }),
            What::Changed { cause, .. } => explained(cause).unwrap_or(Weight::Critical),
            What::Removed { item, cause, .. } => explained(cause).unwrap_or(if item.kind == Kind::Port { Weight::Note } else { Weight::Warning }),
            What::Touched { .. } | What::Connected { .. } | What::SignIn { has_shell: false, .. } | What::Child { .. } | What::Refused { wall: Wall::Runner, .. } | What::Silent { .. } | What::OtherBaseline { .. } | What::AlertsMissing { .. } => Weight::Critical,
            What::BeganAgain { cause, .. } => explained(cause).unwrap_or(Weight::Warning),
            What::Hole { .. } | What::NotLooked { .. } | What::Weak { .. } | What::Left { .. } | What::LeftNotRead { .. } | What::Refused { wall: Wall::JobBox | Wall::NotKnown, .. } | What::Ends | What::LeftOut { .. } | What::HearsNobody { .. } | What::NotKnown => Weight::Warning,
            What::SignIn { has_shell: true, .. } | What::Back { .. } | What::LeftNoMore { .. } | What::HeardAgain { .. } => Weight::Note,
        }
    }

    /// A short stable name.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            What::Added { .. } => "added",
            What::Changed { .. } => "changed",
            What::Removed { .. } => "removed",
            What::Back { .. } => "back",
            What::Child { .. } => "child",
            What::Refused { .. } => "refused",
            What::Hole { .. } => "hole",
            What::NotLooked { .. } => "not-looked",
            What::Weak { .. } => "weak",
            What::Left { .. } => "left",
            What::LeftNoMore { .. } => "left-no-more",
            What::LeftNotRead { .. } => "left-not-read",
            What::Touched { .. } => "touched",
            What::Connected { .. } => "connected",
            What::SignIn { .. } => "sign-in",
            What::BeganAgain { .. } => "began-again",
            What::Ends => "ends",
            What::LeftOut { .. } => "left-out",
            What::Silent { .. } => "silent",
            What::HeardAgain { .. } => "heard-again",
            What::HearsNobody { .. } => "hears-nobody",
            What::OtherBaseline { .. } => "other-baseline",
            What::AlertsMissing { .. } => "alerts-missing",
            What::NotKnown => "not-known",
        }
    }

    /// One sentence. Names in it may be the words of an attacker: [`crate::prompt::plain`] before it is shown.
    #[must_use]
    pub fn sentence(&self) -> String {
        match self {
            What::Added { item, cause, .. } => format!("new {}: {}{}", item.kind.word(), item.name, of(cause)),
            What::Changed { item, cause, .. } => format!("{} changed: {}{}", item.kind.word(), item.name, of(cause)),
            What::Removed { item, cause, .. } => format!("{} gone: {}{}", item.kind.word(), item.name, of(cause)),
            What::Back { item } => format!("{} is as signed again: {}", item.kind.word(), item.name),
            What::Child { service, program, process } => format!("{service} started a program it never starts: {program} (process {process})"),
            What::Refused { wall, count } => format!("{} refused {count} calls to the kernel", wall.word()),
            What::Hole { program, version, id, is_sure, mended } => {
                let touches = if *is_sure { "touches" } else { "may touch" };
                format!("{id} {touches} {program} {version}{}", mended.as_ref().map_or_else(String::new, |mended| format!("; mended in {mended}")))
            }
            What::NotLooked { source, .. } => format!("{source} does not answer: a new hole would not be known"),
            What::Weak { finding } => format!("the server is not in order: {}", finding.words()),
            What::Left { left } => left.sentence(),
            What::LeftNoMore { left } => format!("{} {} is open again, or a person decided", left.kind.word(), left.part),
            What::LeftNotRead { files } => format!("an update left {files} files that cannot be read: a part may be closed"),
            What::Touched { canary } => format!("somebody opened a file that only looks like a key: {canary}"),
            What::Connected { service, address, port } => format!("{service} never connects to other servers, and is connected to {address}:{port}"),
            What::SignIn { user, has_shell: true } => format!("sign-in: {user}"),
            What::SignIn { user, has_shell: false } => format!("sign-in of an account that is not for people: {user}"),
            What::BeganAgain { ended, cause } => match ended {
                Ending::Asked => format!("the watch was stopped and started again{}", of(cause)),
                Ending::Killed | Ending::NotKnown => format!("the watch was killed and started again{}", of(cause)),
            },
            What::Ends => "the watch was stopped".to_string(),
            What::LeftOut { count } => format!("{count} alerts were left out: too many at once"),
            What::Silent { server, .. } => format!("{server} is silent"),
            What::HeardAgain { server } => format!("{server} is heard again"),
            What::HearsNobody { .. } => "this server hears none of the others".to_string(),
            What::OtherBaseline { server } => format!("{server} goes by a state that the owner did not sign"),
            What::AlertsMissing { server, count } => format!("{count} alerts of {server} never came"),
            What::NotKnown => "something that this version has no word for".to_string(),
        }
    }

    /// The other server that this is about, when it is not the one that tells it.
    #[must_use]
    pub fn about(&self) -> Option<&str> {
        match self {
            What::Silent { server, .. } | What::HeardAgain { server } | What::OtherBaseline { server } | What::AlertsMissing { server, .. } => Some(server),
            What::Added { .. }
            | What::Changed { .. }
            | What::Removed { .. }
            | What::Back { .. }
            | What::Child { .. }
            | What::Refused { .. }
            | What::Hole { .. }
            | What::NotLooked { .. }
            | What::Weak { .. }
            | What::Left { .. }
            | What::LeftNoMore { .. }
            | What::LeftNotRead { .. }
            | What::Touched { .. }
            | What::Connected { .. }
            | What::SignIn { .. }
            | What::BeganAgain { .. }
            | What::Ends
            | What::LeftOut { .. }
            | What::HearsNobody { .. }
            | What::NotKnown => None,
        }
    }
}

const fn explained(cause: &Cause) -> Option<Weight> {
    match cause {
        Cause::Release { .. } | Cause::Expected { .. } | Cause::WentBack | Cause::Package { .. } | Cause::Job => Some(Weight::Note),
        Cause::NotSaid | Cause::NotKnown => None,
    }
}

fn of(cause: &Cause) -> String {
    match cause {
        Cause::NotSaid | Cause::NotKnown => String::new(),
        Cause::Release { version } => format!(" (release {version})"),
        Cause::Expected { number } => format!(" (announced by the owner, number {number})"),
        Cause::Package { name } => format!(" (package {name})"),
        Cause::WentBack => " (the update went back)".to_string(),
        Cause::Job => " (a job of azci)".to_string(),
    }
}

/// Whether the item is a port that only this server reaches.
fn is_loopback(item: &Item) -> bool {
    item.kind == Kind::Port && item.name.split_once(' ').is_some_and(|(_, address)| address.starts_with("127.") || address.starts_with("[::1]"))
}

/// One alert of one server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alert {
    /// The server that saw it.
    pub server: String,
    pub network: String,
    /// A random number for each start of the watch; the alerts of one start are numbered from 1 without a gap.
    pub boot: u64,
    pub number: u64,
    pub at_ms: u64,
    /// The program that watches, with its commit.
    pub version: String,
    pub what: What,
    /// How often it happened in the minute that this alert stands for.
    pub times: u32,
    /// What else was there: lines of the process list, the lines of a unit that start something. An attacker may have written them.
    pub evidence: Vec<String>,
}

impl Alert {
    /// Cuts the evidence to its caps.
    #[must_use]
    pub fn capped(mut self) -> Alert {
        self.evidence.truncate(MOST_LINES);
        for line in &mut self.evidence {
            if line.len() > MOST_LINE {
                line.truncate(line.floor_char_boundary(MOST_LINE));
            }
        }
        self
    }

    #[must_use]
    pub fn weight(&self) -> Weight {
        self.what.weight()
    }
}

#[cfg(test)]
#[path = "alert_test.rs"]
mod tests;
