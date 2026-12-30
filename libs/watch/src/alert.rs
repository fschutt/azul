//! What is told: one thing that was seen, with its weight and what else was there at that moment.

use serde::{Deserialize, Serialize};

use crate::{
    item::{Item, Kind, Mark},
    left::Left,
    machine::Finding,
    numbers::Line,
    room::Room,
    sessions::is_ssh,
    share::Whose,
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
    /// The change has no known origin: no signed release, no announcement, no package.
    NotSaid,
    /// A release that the owner signed.
    Release { version: String },
    /// The owner announced this change (`azci alert expect`); the number names the announcement.
    Expected { number: u64 },
    /// A signed update was undone: the program from before the update is back.
    WentBack,
    /// The package manager says that the file is its own and unchanged. Root can forge that.
    Package { name: String },
    /// A job of azci on this server. `name` is empty when it could not be seen which one.
    Job { name: String },
    #[serde(other)]
    NotKnown,
}

/// How the watch before this one ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ending {
    /// It said that it was asked to end.
    Asked,
    /// It ended without a word, for example by `kill -9` or a crash.
    Killed,
    #[serde(other)]
    NotKnown,
}

/// Where a sign-in came from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Origin {
    /// The address, or the name that the ssh service looked up for it.
    Address { address: String },
    /// Nobody wrote it down, for example on a server without systemd-logind.
    #[serde(other)]
    NotKnown,
}

impl Origin {
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            Origin::Address { address } => format!("from {address}"),
            Origin::NotKnown => "from an address that is not known".to_string(),
        }
    }
}

/// A sandbox around a program that is not trusted. It counts the system calls that it refused.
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

/// A list of the watch that has a limit ([`crate::share`]).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum List {
    Ports,
    Setuid,
    Processes,
    /// The connections that the account of the watch made to other servers.
    Connections,
    /// The entries of a folder, or the lines of a file.
    Entries { path: String },
    /// The changes that are told one by one. `weight` is the one of the heaviest that was left out.
    Changes { weight: Weight },
    /// The names that are told one by one in a minute.
    Names { of: Group, weight: Weight },
    #[serde(other)]
    NotKnown,
}

/// Things that have a name and are told once a minute for each.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Group {
    /// Programs that this service never starts.
    Child { service: String },
    /// Servers that this service never connects to.
    Connected { service: String },
    /// Accounts that signed in: the ones for people, or the others.
    SignIn { has_shell: bool },
    /// Decoy files.
    Touched,
    #[serde(other)]
    NotKnown,
}

/// What found no place in a list: whose it is, and how much of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftOut {
    pub list: List,
    pub whose: Whose,
    pub count: u64,
}

impl LeftOut {
    /// One sentence. The path in it may be the words of an attacker.
    #[must_use]
    pub fn sentence(&self) -> String {
        let (whose, count) = (self.whose.word(), self.count);
        match &self.list {
            List::Ports => format!("{whose} has more open ports than are looked at: {count} are left out"),
            List::Setuid => format!("{whose} has more setuid programs than are looked at: {count} are left out"),
            List::Processes => format!("{whose} has more processes than are looked at: {count} are left out"),
            List::Connections => format!("{whose} has more connections to other servers than are looked at: {count} are left out"),
            List::Entries { path } => format!("{path} has more entries than are looked at: {count} or more are left out"),
            List::Changes { .. } => format!("{whose} changed more ports or programs than are told one by one: {count} more"),
            List::Names { of, .. } => {
                let names = match of {
                    Group::Child { service } => format!("{service} started programs it never starts, more"),
                    Group::Connected { service } => format!("{service} connected to servers it never connects to, more"),
                    Group::SignIn { .. } => "accounts signed in, more".to_string(),
                    Group::Touched => "files were opened that only look like a key, more".to_string(),
                    Group::NotKnown => "there is more".to_string(),
                };
                format!("{names} than are told one by one: {count} more")
            }
            List::NotKnown => format!("{whose} has more than is looked at: {count} are left out"),
        }
    }
}

/// What was seen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum What {
    /// The server has an item that is missing in its approved state, for example a new open port.
    Added { item: Item, is: Mark, cause: Cause },
    Changed { item: Item, was: Mark, is: Mark, cause: Cause },
    /// A job opened ports. One alert for all of them, and how many: a job can open any number.
    PortsOfJob { name: String },
    Removed { item: Item, was: Mark, cause: Cause },
    /// An item that was reported is back in its approved state.
    Back { item: Item },
    /// A service of ours started an unexpected program, for example `azrun` a shell.
    Child { service: String, program: String, process: u32 },
    /// A sandbox refused this many system calls since the last look.
    Refused { wall: Wall, count: u64 },
    /// Somebody opened a decoy key file ([`crate::canary`]).
    Touched { canary: String },
    /// A service that should only talk to this server is connected to another one, for example `azrun` to 203.0.113.5:443.
    Connected { service: String, address: String, port: u16 },
    /// An advisory affects a third-party program that is used here. `is_sure` is false when its version range could not be read.
    Hole { program: String, version: String, id: String, is_sure: bool, fixed: Option<String> },
    /// A list of advisories has been unreachable since then, so new advisories would be missed.
    NotLooked { source: String, since_ms: u64 },
    /// The server itself needs care, for example a kernel with known holes.
    Weak { finding: Finding },
    /// An update left a part closed or degraded ([`crate::left`]).
    Left { left: Left },
    /// A part that an update had left closed or degraded is fine again, or a person has decided about it.
    LeftNoMore { left: Left },
    /// The folder of the updates holds this many files that could not be read.
    LeftNotRead { files: u64 },
    /// Somebody signed in over ssh. `has_shell`: the account is one for people.
    SignIn { user: String, has_shell: bool, from: Origin },
    /// Systemd has a session of somebody who came from outside, and no process of ssh said who is in ([`crate::sessions`]). `by` is the service that let the
    /// person in, `process` the first process of the session. When that is ssh, other sign-ins may be missed too.
    SignInNotRead { user: String, has_shell: bool, from: Origin, by: String, process: u32 },
    /// The watch was restarted while the server kept running.
    BeganAgain { ended: Ending, cause: Cause },
    /// The watch was asked to end.
    Ends,
    /// A list was too short for all that is there, so something may be missing in it.
    NotAll { left: LeftOut },
    /// This many alerts were dropped because their receiver was unreachable for too long.
    LeftOut { count: u64 },
    /// Another server has given no sign of life since then.
    Silent { server: String, since_ms: u64 },
    HeardAgain { server: String },
    /// All other servers are silent at once: the connection of this server is the likely cause.
    HearsNobody { since_ms: u64 },
    /// Another server uses an approved state that differs from the one the owner signed.
    OtherBaseline { server: String },
    /// Another server reports more alerts than have arrived here.
    AlertsMissing { server: String, count: u64 },
    /// So many alerts of another server came from a start of its watch that is no longer known here, so their words are not kept. After hundreds of
    /// starts that somebody made up with the key of that server, also the alerts of its real watch end here.
    UnknownStart { server: String, count: u64 },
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
            What::Touched { .. } | What::Connected { .. } | What::SignIn { has_shell: false, .. } | What::SignInNotRead { has_shell: false, .. } | What::Child { .. } | What::Refused { wall: Wall::Runner, .. } | What::Silent { .. } | What::OtherBaseline { .. } | What::AlertsMissing { .. } | What::UnknownStart { .. } => Weight::Critical,
            What::BeganAgain { cause, .. } => explained(cause).unwrap_or(Weight::Warning),
            What::NotAll { left } => match (&left.list, left.whose) {
                (List::Changes { weight } | List::Names { weight, .. }, _) => *weight,
                (List::Ports | List::Setuid | List::Processes | List::Connections | List::Entries { .. } | List::NotKnown, whose) => match whose {
                    // only root can hide something there, and root can do more than that
                    Whose::Root => Weight::Warning,
                    Whose::Account { .. } | Whose::HighNumbers | Whose::NotKnown => Weight::Critical,
                },
            },
            What::Hole { .. } | What::NotLooked { .. } | What::SignInNotRead { has_shell: true, .. } | What::Weak { .. } | What::Left { .. } | What::LeftNotRead { .. } | What::Refused { wall: Wall::JobBox | Wall::NotKnown, .. } | What::Ends | What::LeftOut { .. } | What::HearsNobody { .. } | What::NotKnown => Weight::Warning,
            What::PortsOfJob { .. } | What::SignIn { has_shell: true, .. } | What::Back { .. } | What::LeftNoMore { .. } | What::HeardAgain { .. } => Weight::Note,
        }
    }

    /// Who can make alerts of this kind in any number: the service, the account, the address of a sign-in. Empty where that is always the same one. In a full
    /// room the one who has the most places gives one to another ([`crate::numbers`]).
    #[must_use]
    pub fn maker(&self) -> String {
        match self {
            What::Child { service, .. } | What::Connected { service, .. } => service.clone(),
            What::Added { item, is: mark, .. } | What::Changed { item, is: mark, .. } | What::Removed { item, was: mark, .. } => item.whose(mark).word(),
            What::PortsOfJob { name } => job(name),
            What::SignIn { user, from, .. } | What::SignInNotRead { user, from, .. } => format!("{user} {}", from.words()),
            What::NotAll { left } => left.whose.word(),
            What::Silent { server, .. } | What::HeardAgain { server } | What::OtherBaseline { server } | What::AlertsMissing { server, .. } | What::UnknownStart { server, .. } => server.clone(),
            What::Hole { program, .. } => program.clone(),
            What::Back { .. }
            | What::Refused { .. }
            | What::Touched { .. }
            | What::NotLooked { .. }
            | What::Weak { .. }
            | What::Left { .. }
            | What::LeftNoMore { .. }
            | What::LeftNotRead { .. }
            | What::BeganAgain { .. }
            | What::Ends
            | What::LeftOut { .. }
            | What::HearsNobody { .. }
            | What::NotKnown => String::new(),
        }
    }

    /// A short stable name.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            What::Added { .. } => "added",
            What::Changed { .. } => "changed",
            What::PortsOfJob { .. } => "ports-of-job",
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
            What::SignInNotRead { .. } => "sign-in-not-read",
            What::BeganAgain { .. } => "began-again",
            What::Ends => "ends",
            What::NotAll { .. } => "not-all",
            What::LeftOut { .. } => "left-out",
            What::Silent { .. } => "silent",
            What::HeardAgain { .. } => "heard-again",
            What::HearsNobody { .. } => "hears-nobody",
            What::OtherBaseline { .. } => "other-baseline",
            What::AlertsMissing { .. } => "alerts-missing",
            What::UnknownStart { .. } => "unknown-start",
            What::NotKnown => "not-known",
        }
    }

    /// One sentence. Names in it may be the words of an attacker: [`crate::prompt::plain`] before it is shown.
    #[must_use]
    pub fn sentence(&self) -> String {
        match self {
            What::Added { item, cause, .. } => format!("new {}: {}{}", item.kind.word(), item.name, of(cause)),
            What::Changed { item, cause, .. } => format!("{} changed: {}{}", item.kind.word(), item.name, of(cause)),
            What::PortsOfJob { name } => format!("{} opened ports", job(name)),
            What::Removed { item, cause, .. } => format!("{} gone: {}{}", item.kind.word(), item.name, of(cause)),
            What::Back { item } => format!("{} is as signed again: {}", item.kind.word(), item.name),
            What::Child { service, program, process } => format!("{service} started a program it never starts: {program} (process {process})"),
            What::Refused { wall, count } => format!("{} refused {count} calls to the kernel", wall.word()),
            What::Hole { program, version, id, is_sure, fixed } => {
                let touches = if *is_sure { "touches" } else { "may touch" };
                format!("{id} {touches} {program} {version}{}", fixed.as_ref().map_or_else(String::new, |fixed| format!("; fixed in {fixed}")))
            }
            What::NotLooked { source, .. } => format!("{source} does not answer: a new hole would not be known"),
            What::Weak { finding } => format!("the server is not in order: {}", finding.words()),
            What::Left { left } => left.sentence(),
            What::LeftNoMore { left } => format!("{} {} is open again, or a person decided", left.kind.word(), left.part),
            What::LeftNotRead { files } => format!("an update left {files} files that cannot be read: a part may be closed"),
            What::Touched { canary } => format!("somebody opened a file that only looks like a key: {canary}"),
            What::Connected { service, address, port } => format!("{service} never connects to other servers, and is connected to {address}:{port}"),
            What::SignIn { user, has_shell: true, from } => format!("sign-in: {user} {}", from.words()),
            What::SignIn { user, has_shell: false, from } => format!("sign-in of an account that is not for people: {user} {}", from.words()),
            What::SignInNotRead { user, from, by, .. } if is_ssh(by) => format!("{user} is signed in {} through {by}, and no process of ssh said so: other sign-ins may be missed", from.words()),
            What::SignInNotRead { user, from, by, .. } => format!("{user} is signed in {}, not over ssh but through {by}", from.words()),
            What::BeganAgain { ended, cause } => match ended {
                Ending::Asked => format!("the watch was stopped and started again{}", of(cause)),
                Ending::Killed | Ending::NotKnown => format!("the watch was killed and started again{}", of(cause)),
            },
            What::Ends => "the watch was stopped".to_string(),
            What::NotAll { left } => left.sentence(),
            What::LeftOut { count } => format!("{count} alerts were left out: too many at once"),
            What::Silent { server, .. } => format!("{server} is silent"),
            What::HeardAgain { server } => format!("{server} is heard again"),
            What::HearsNobody { .. } => "this server hears none of the others".to_string(),
            What::OtherBaseline { server } => format!("{server} goes by a state that the owner did not sign"),
            What::AlertsMissing { server, count } => format!("{count} alerts of {server} never came"),
            What::UnknownStart { server, count } => format!("{count} alerts of {server} come from a start that is no longer known: somebody else may sign with its key"),
            What::NotKnown => "something that this version has no word for".to_string(),
        }
    }

    /// The other server that this is about, when it is not the one that tells it.
    #[must_use]
    pub fn about(&self) -> Option<&str> {
        match self {
            What::Silent { server, .. } | What::HeardAgain { server } | What::OtherBaseline { server } | What::AlertsMissing { server, .. } | What::UnknownStart { server, .. } => Some(server),
            What::Added { .. }
            | What::Changed { .. }
            | What::PortsOfJob { .. }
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
            | What::SignInNotRead { .. }
            | What::BeganAgain { .. }
            | What::Ends
            | What::NotAll { .. }
            | What::LeftOut { .. }
            | What::HearsNobody { .. }
            | What::NotKnown => None,
        }
    }
}

const fn explained(cause: &Cause) -> Option<Weight> {
    match cause {
        Cause::Release { .. } | Cause::Expected { .. } | Cause::WentBack | Cause::Package { .. } | Cause::Job { .. } => Some(Weight::Note),
        Cause::NotSaid | Cause::NotKnown => None,
    }
}

fn job(name: &str) -> String {
    if name.is_empty() { "a job of azci".to_string() } else { format!("job {name} of azci") }
}

fn of(cause: &Cause) -> String {
    match cause {
        Cause::NotSaid | Cause::NotKnown => String::new(),
        Cause::Release { version } => format!(" (release {version})"),
        Cause::Expected { number } => format!(" (announced by the owner, number {number})"),
        Cause::Package { name } => format!(" (package {name})"),
        Cause::WentBack => " (the update went back)".to_string(),
        Cause::Job { name } => format!(" ({})", job(name)),
    }
}

/// Whether the item is a port that only this server reaches.
pub(crate) fn is_loopback(item: &Item) -> bool {
    item.kind == Kind::Port && item.name.split_once(' ').is_some_and(|(_, address)| address.starts_with("127.") || address.starts_with("[::1]"))
}

/// One alert of one server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alert {
    /// The server that saw it.
    pub server: String,
    pub network: String,
    /// The start of the watch, in milliseconds since 1970 or one more than the start before. The alerts of one start are numbered from 1 without a gap,
    /// so start and number together only rise ([`crate::numbers`]).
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
    /// The line that a note belongs to: notes about the same thing are one line. Every alert that weighs more stands alone.
    ///
    /// Examples: the ordinary sign-ins of one account from one address; a port that only this server reaches and that opens and closes all day; the ports of
    /// one job. A sign-in from another address begins a line of its own, so somebody who uses a stolen key elsewhere is seen beside the owner of the account.
    #[must_use]
    pub fn line(&self) -> Option<Line> {
        if self.weight() > Weight::Note {
            return None;
        }
        let about = match &self.what {
            What::Added { item, .. } | What::Changed { item, .. } | What::Removed { item, .. } | What::Back { item } => serde_json::to_vec(item),
            What::NotAll { left } => serde_json::to_vec(&(&left.list, left.whose)),
            What::PortsOfJob { .. }
            | What::Child { .. }
            | What::Refused { .. }
            | What::Touched { .. }
            | What::Connected { .. }
            | What::Hole { .. }
            | What::NotLooked { .. }
            | What::Weak { .. }
            | What::Left { .. }
            | What::LeftNoMore { .. }
            | What::LeftNotRead { .. }
            | What::SignIn { .. }
            | What::SignInNotRead { .. }
            | What::BeganAgain { .. }
            | What::Ends
            | What::LeftOut { .. }
            | What::Silent { .. }
            | What::HeardAgain { .. }
            | What::HearsNobody { .. }
            | What::OtherBaseline { .. }
            | What::AlertsMissing { .. }
            | What::UnknownStart { .. }
            | What::NotKnown => serde_json::to_vec(&self.what),
        };
        let name = crate::digest(&serde_json::to_vec(&(&self.server, Room::of(&self.what), about.ok()?)).ok()?);
        Some(Line { name, first_ms: self.at_ms, last_ms: self.at_ms, times: u64::from(self.times.max(1)) })
    }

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
