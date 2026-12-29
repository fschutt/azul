//! What a server consists of, as a list of names with digests. Two equal lists mean that the server is unchanged.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::share::Whose;

/// The most bytes of a name.
pub const MOST_NAME: usize = 1_024;

/// What an item is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// A program of ours.
    Program,
    Service,
    Timer,
    /// A listening port.
    Port,
    User,
    /// A group whose members have rights (sudo, wheel, docker, adm, root).
    Group,
    /// A key that may sign in.
    Key,
    /// The settings of the ssh service.
    Sshd,
    /// Who may become root.
    Sudo,
    Cron,
    /// What runs or decides at a sign-in.
    Login,
    /// A program that runs with the rights of its owner, whoever starts it.
    Setuid,
    /// A word of a newer version.
    #[serde(other)]
    NotKnown,
}

impl Kind {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Kind::Program => "program",
            Kind::Service => "service",
            Kind::Timer => "timer",
            Kind::Port => "port",
            Kind::User => "account",
            Kind::Group => "group",
            Kind::Key => "ssh key",
            Kind::Sshd => "ssh setting",
            Kind::Sudo => "sudo rule",
            Kind::Cron => "cron job",
            Kind::Login => "sign-in file",
            Kind::Setuid => "setuid program",
            Kind::NotKnown => "unknown item",
        }
    }
}

/// How an item is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Mark {
    /// A file that was read.
    File { digest: String, mode: u32, owner: u32 },
    /// A file or folder that this account may not read: only that it changed can be seen. `changed` is in nanoseconds.
    Closed { size: u64, changed: i64, mode: u32, owner: u32 },
    Link { to: String },
    /// A listening port, and the number of the account that opened it.
    Open { by: u32 },
    Account { number: u32, group: u32, home: String, shell: String },
    Members { names: Vec<String> },
    /// One line of a file.
    Line { digest: String },
    #[serde(other)]
    NotKnown,
}

impl Mark {
    /// The digest of what was read.
    #[must_use]
    pub fn digest(&self) -> Option<&str> {
        match self {
            Mark::File { digest, .. } | Mark::Line { digest } => Some(digest),
            Mark::Closed { .. } | Mark::Link { .. } | Mark::Open { .. } | Mark::Account { .. } | Mark::Members { .. } | Mark::NotKnown => None,
        }
    }

    /// One line for a person. It may hold words of an attacker.
    #[must_use]
    pub fn line(&self) -> String {
        match self {
            Mark::File { digest, mode, owner } => format!("sha384 {} mode {mode:o} owner {owner}", crate::cut(digest, 16)),
            Mark::Closed { size, mode, owner, .. } => format!("{size} bytes, not readable for the watch, mode {mode:o} owner {owner}"),
            Mark::Link { to } => format!("link to {to}"),
            Mark::Open { by } => format!("opened by account {by}"),
            Mark::Account { number, group, home, shell } => format!("number {number} group {group} home {home} shell {shell}"),
            Mark::Members { names } => format!("members {}", names.join(" ")),
            Mark::Line { digest } => format!("sha384 {}", crate::cut(digest, 16)),
            Mark::NotKnown => "not known to this version".to_string(),
        }
    }
}

/// The name of an item.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Item {
    pub kind: Kind,
    pub name: String,
}

impl Item {
    #[must_use]
    pub fn new(kind: Kind, name: impl Into<String>) -> Item {
        let name: String = name.into();
        Item { kind, name: crate::cut(&name, MOST_NAME).to_string() }
    }

    /// Whose it is, for the limits. Every account can open ports and make setuid files of its own. Everything else is a thing of root, or of the account of
    /// the watch.
    #[must_use]
    pub const fn whose(&self, mark: &Mark) -> Whose {
        match (self.kind, mark) {
            (Kind::Port, Mark::Open { by: owner }) | (Kind::Setuid, Mark::File { owner, .. } | Mark::Closed { owner, .. }) => Whose::of(*owner),
            (Kind::Program | Kind::Service | Kind::Timer | Kind::Port | Kind::User | Kind::Group | Kind::Key | Kind::Sshd | Kind::Sudo | Kind::Cron | Kind::Login | Kind::Setuid | Kind::NotKnown, _) => Whose::Root,
        }
    }
}

/// All items of a server.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<(Item, Mark)>", into = "Vec<(Item, Mark)>")]
pub struct Items(pub BTreeMap<Item, Mark>);

impl From<Vec<(Item, Mark)>> for Items {
    fn from(list: Vec<(Item, Mark)>) -> Items {
        Items(list.into_iter().collect())
    }
}

impl From<Items> for Vec<(Item, Mark)> {
    fn from(items: Items) -> Vec<(Item, Mark)> {
        items.0.into_iter().collect()
    }
}

impl Items {
    /// Adds an item. The limits are where a list is made ([`crate::share`]): an account that has too much there takes no place from another one here.
    pub fn put(&mut self, item: Item, mark: Mark) {
        self.0.insert(item, mark);
    }

    /// What differs from `wanted`: the item, how it was meant to be, and how it is.
    #[must_use]
    pub fn against<'a>(&'a self, wanted: &'a Items) -> Vec<(&'a Item, Option<&'a Mark>, Option<&'a Mark>)> {
        let mut out: Vec<_> = self.0.iter().filter(|(item, mark)| wanted.0.get(item) != Some(mark)).map(|(item, mark)| (item, wanted.0.get(item), Some(mark))).collect();
        out.extend(wanted.0.iter().filter(|(item, _)| !self.0.contains_key(item)).map(|(item, mark)| (item, Some(mark), None)));
        out
    }

    /// The digest of the whole list.
    #[must_use]
    pub fn digest(&self) -> String {
        crate::digest(&serde_json::to_vec(self).unwrap_or_default())
    }
}
