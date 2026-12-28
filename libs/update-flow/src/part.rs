//! What can be updated: the model behind the list in the windows and on the command lines.

use serde::{Deserialize, Serialize};

/// What kind of part it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// One of our apps.
    App,
    /// azci on a machine.
    Azci,
    /// azproxy on a server, with the programs that belong to it.
    Azproxy,
    Mail,
    /// The packages of the system of a server.
    System,
    /// What a site is made with.
    Framework,
    Plugin,
    Theme,
    /// What runs the code of a site.
    Runtime,
}

impl Kind {
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Kind::App => "app",
            Kind::Azci => "azci",
            Kind::Azproxy => "azproxy",
            Kind::Mail => "mail",
            Kind::System => "system",
            Kind::Framework => "framework",
            Kind::Plugin => "plugin",
            Kind::Theme => "theme",
            Kind::Runtime => "runtime",
        }
    }
}

/// Where a part runs. The order is the order of the groups.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Where {
    ThisComputer,
    Machine(String),
    Site(String),
}

impl std::fmt::Display for Where {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Where::ThisComputer => write!(f, "this computer"),
            Where::Machine(name) | Where::Site(name) => write!(f, "{name}"),
        }
    }
}

/// What is there now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Have {
    NotInstalled,
    Version(String),
    /// It is there and gave no version.
    NotKnown,
}

/// How much a new version matters.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Weight {
    /// It closes holes that the installed version has: their names (`GHSA-...`).
    Security { holes: Vec<String> },
    Ordinary,
}

/// A version that can be put in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Newer {
    pub version: String,
    pub weight: Weight,
    /// What is new, in one line; empty when the maker wrote none.
    pub news: String,
    /// The bytes to fetch, when they are known.
    pub bytes: Option<u64>,
    /// How long it is away, when it was measured before.
    pub away_seconds: Option<u64>,
}

/// What is offered for a part.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Offer {
    /// Before the first look.
    NotLooked,
    /// It is the newest.
    None,
    Newer(Newer),
    /// The source or the machine gave no answer: why. It is not known whether there is a newer one.
    NoAnswer(String),
    /// Somebody else updates it (the packages of the system, Homebrew): who.
    Elsewhere(String),
}

/// Who puts a newer version in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Way {
    /// The program that shows the list, or the one that it asks, in the order of [`crate::flow`].
    Flow,
    /// A person, with this command.
    ByHand { command: String },
    /// The machine itself, where azci has root: through the small set-up program, in the same order ([`crate::flow`]). Whether it starts again for
    /// it: then no job may run, and the tests after run when it is back ([`crate::flow::resume`]).
    Machine { restarts: bool },
}

/// One part.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    /// The same for the same part at every look, and different for every other: `azci@build-1`, `plugin:forms@shop.example`.
    pub id: String,
    pub kind: Kind,
    /// Its name for a person.
    pub name: String,
    pub place: Where,
    pub have: Have,
    pub offer: Offer,
    pub way: Way,
    /// The version that is kept, to which it can go back.
    pub kept: Option<String>,
}

/// In which part of the list it stands. The order is the order of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Shelf {
    /// A hole is open.
    Security,
    Newer,
    /// The look failed, so its state is unknown.
    Unclear,
    UpToDate,
    /// It can be put on.
    NotInstalled,
}

impl Part {
    #[must_use]
    pub fn shelf(&self) -> Shelf {
        match (&self.have, &self.offer) {
            (Have::NotInstalled, _) => Shelf::NotInstalled,
            (_, Offer::Newer(newer)) => match newer.weight {
                Weight::Security { .. } => Shelf::Security,
                Weight::Ordinary => Shelf::Newer,
            },
            (_, Offer::NotLooked | Offer::NoAnswer(_)) => Shelf::Unclear,
            (_, Offer::None | Offer::Elsewhere(_)) => Shelf::UpToDate,
        }
    }

    #[must_use]
    pub fn newer(&self) -> Option<&Newer> {
        match (&self.have, &self.offer) {
            (Have::Version(_) | Have::NotKnown, Offer::Newer(newer)) => Some(newer),
            (Have::NotInstalled, _) | (_, Offer::NotLooked | Offer::None | Offer::NoAnswer(_) | Offer::Elsewhere(_)) => None,
        }
    }
}

/// Orders the parts for the list: holes first, then what is newer, then the rest; in each by the place, the kind and the name.
pub fn sort(parts: &mut [Part]) {
    parts.sort_by(|a, b| (a.shelf(), &a.place, a.kind, &a.name, &a.id).cmp(&(b.shelf(), &b.place, b.kind, &b.name, &b.id)));
}

/// The order of "Update all", without what a person does with a command: holes first; in each the machines before what runs on them, and what a site runs with before what it is made with.
#[must_use]
pub fn all_in_order(parts: &[Part]) -> Vec<&Part> {
    const fn turn(kind: Kind) -> u8 {
        match kind {
            Kind::System => 0,
            Kind::Azci => 1,
            Kind::Azproxy => 2,
            Kind::Mail => 3,
            Kind::Runtime => 4,
            Kind::Framework => 5,
            Kind::Plugin => 6,
            Kind::Theme => 7,
            // the app that shows the list comes last: it ends itself
            Kind::App => 8,
        }
    }
    let mut out: Vec<&Part> = parts
        .iter()
        .filter(|part| part.newer().is_some())
        .filter(|part| match part.way {
            Way::Flow | Way::Machine { .. } => true,
            Way::ByHand { .. } => false,
        })
        .collect();
    out.sort_by(|a, b| (a.shelf(), turn(a.kind), &a.place, &a.id).cmp(&(b.shelf(), turn(b.kind), &b.place, &b.id)));
    out
}

#[cfg(test)]
#[path = "part_test.rs"]
mod tests;
