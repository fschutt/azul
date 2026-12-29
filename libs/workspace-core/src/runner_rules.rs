//! What the runners of the network may do, as azci keeps it: the owner of the network signs one rule for each machine, and every machine
//! holds each job against its own. Nothing of it is saved in the workspace; the window asks the network and shows what each machine says
//! that it follows ([`crate::mesh::MeshBackend::rules`]).
//!
//! `None` is "the default": the machine decides then, by its size, by `azci.json` and by what was approved on it.

use std::collections::BTreeSet;

/// What one runner may do. The fields are the ones of azci.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rules {
    pub builds: bool,
    pub tests: bool,
    /// Heavy runs of other machines. `None`: with 4 processors and 8 GB.
    pub heavy: Option<bool>,
    pub compute: bool,
    /// Confidential compute only while nothing else runs there.
    pub compute_idle: bool,
    /// Native runs of other machines, when the person at the machine allowed them there too.
    pub native: bool,
    /// The names of the secrets its jobs may have. `None`: the ones that `azci.json` names and the machine approved.
    pub names: Option<BTreeSet<String>>,
    /// The ids of the members and agents that may send runs. `None`: every one of the network.
    pub senders: Option<BTreeSet<String>>,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules { builds: true, tests: true, heavy: None, compute: false, compute_idle: true, native: false, names: None, senders: None }
    }
}

impl Rules {
    /// How many settings differ from the defaults.
    #[must_use]
    pub fn changed(&self) -> usize {
        let d = Rules::default();
        [
            self.builds != d.builds,
            self.tests != d.tests,
            self.heavy.is_some(),
            // the second switch belongs to the first
            self.compute != d.compute || self.compute_idle != d.compute_idle,
            self.native != d.native,
            self.names.is_some(),
            self.senders.is_some(),
        ]
        .into_iter()
        .filter(|changed| *changed)
        .count()
    }
}

/// The settings that a runner works by, as it said itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Follows {
    /// Version 0 are the defaults; `since` counts from 1970, 0 when nobody knows.
    Version { version: u64, since: u64 },
    /// It answers and takes no job, because it has no settings that it can follow.
    Stopped(Stop),
    /// It did not answer.
    Silent,
}

/// Why a machine has no settings that it can follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    NoNetwork,
    Gone,
    Older,
    Signature,
    OtherNetwork,
    /// They say something that its azci does not know.
    Update,
    Damaged,
    /// Its disk or its keychain gave an error.
    System,
    /// It gave a reason that this app does not know.
    Unknown,
}

impl Stop {
    /// The words for the person.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Stop::NoNetwork => "azworkspace-runner-stop-no-network",
            Stop::Gone => "azworkspace-runner-stop-gone",
            Stop::Older => "azworkspace-runner-stop-older",
            Stop::Signature => "azworkspace-runner-stop-signature",
            Stop::OtherNetwork => "azworkspace-runner-stop-other-network",
            Stop::Update => "azworkspace-runner-stop-update",
            Stop::Damaged => "azworkspace-runner-stop-damaged",
            Stop::System => "azworkspace-runner-stop-system",
            Stop::Unknown => "azworkspace-runner-stop-unknown",
        }
    }
}

/// Whether a machine takes heavy runs of others, as it said itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heavy {
    Taken,
    /// Its settings say no.
    Off,
    /// Nobody decided, and it is too small.
    Small,
    NotSaid,
}

/// Whether the hardware of a machine has confidential compute, as it said itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hardware {
    Possible,
    Missing,
    NotSaid,
}

/// Whether a machine takes native runs of others, as it said itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Native {
    Taken,
    /// The settings of the network say no.
    Off,
    /// The person at the machine did not say yes.
    OffThere,
    NotSaid,
}

/// One machine of the network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Runner {
    /// The id of the member: the one of its [`crate::mesh::Machine`].
    pub id: String,
    pub name: String,
    /// It is this computer.
    pub this: bool,
    /// It holds the key of the owner, so its own runs are always taken.
    pub keeper: bool,
    /// It is an agent: it sends runs and takes none.
    pub agent: bool,
    pub rules: Rules,
    pub follows: Follows,
    pub heavy: Heavy,
    pub compute: Hardware,
    pub native: Native,
}

/// The network with the settings of its machines.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunnerList {
    /// The number of the newest settings.
    pub version: u64,
    /// This computer holds the key of the owner: it can change them.
    pub may_sign: bool,
    pub list: Vec<Runner>,
}

impl RunnerList {
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Runner> {
        self.list.iter().find(|r| r.id == id)
    }

    /// The rules as the owner's computer signs them: a sender that left the network is none.
    #[must_use]
    pub fn without_gone(&self, rules: &Rules) -> Rules {
        let senders = rules.senders.as_ref().map(|all| all.iter().filter(|id| self.get(id).is_some()).cloned().collect());
        Rules { senders, ..rules.clone() }
    }

    /// The names of the runners whose settings name this secret.
    #[must_use]
    pub fn naming(&self, secret: &str) -> Vec<String> {
        self.list.iter().filter(|r| r.rules.names.as_ref().is_some_and(|names| names.contains(secret))).map(|r| r.name.clone()).collect()
    }
}

#[cfg(test)]
#[path = "runner_rules_test.rs"]
mod runner_rules_test;
