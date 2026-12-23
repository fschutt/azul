//! Whether the relay that this machine names can be used.
//!
//! The connections to a relay are HTTPS, and this machine offers a hybrid key exchange and nothing else there, as everywhere. The server of `iroh-relay`
//! does its TLS with classical groups only, so a relay that runs it as it comes is not reached: a person who named one reads that here instead of
//! machines that stay offline without a word. A relay of our own is reached when a server with a hybrid key exchange stands in front of it.

use serde_json::{json, Value};

use crate::{
    https::{Client, Reached},
    mesh::settings,
    job::Store,
};

/// The path where a server of `iroh-relay` says that it is there.
static PING: &str = "/ping";
/// The seconds that the relay has for its answer.
const SECONDS: u64 = 4;

/// How the relay of this machine is.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelayState {
    /// The settings name none: the machines find each other on the local network.
    NotNamed,
    /// It answered over a hybrid key exchange.
    Reachable,
    /// It has no hybrid key exchange, so nothing goes to it.
    NoHybrid,
    /// It did not answer, for another reason.
    NoAnswer(String),
}

impl RelayState {
    /// The word in the JSON.
    pub const fn word(&self) -> &'static str {
        match self {
            RelayState::NotNamed => "not-named",
            RelayState::Reachable => "reachable",
            RelayState::NoHybrid => "no-hybrid",
            RelayState::NoAnswer(_) => "no-answer",
        }
    }

    /// What a person reads behind the address; `None` when there is nothing to say.
    pub fn text(&self) -> Option<String> {
        match self {
            RelayState::NotNamed => None,
            RelayState::Reachable => Some("reachable".to_string()),
            RelayState::NoHybrid => Some("relay not reachable: it offers no hybrid key exchange".to_string()),
            RelayState::NoAnswer(why) => Some(format!("relay not reachable: {why}")),
        }
    }

    pub fn json(&self) -> Value {
        json!({"state": self.word(), "text": self.text()})
    }
}

/// Asks the relay `named` whether it is there.
pub fn look(named: Option<&str>) -> RelayState {
    let Some(address) = named else { return RelayState::NotNamed };
    match Client::new(0).reach(&format!("{}{PING}", address.trim_end_matches('/')), SECONDS) {
        Reached::Answered => RelayState::Reachable,
        Reached::NoHybrid => RelayState::NoHybrid,
        Reached::NoAnswer(why) => RelayState::NoAnswer(why),
    }
}

/// The relay of the settings of this machine, and how it is. Asks it, so it takes up to some seconds.
pub fn of_this_machine(store: &Store) -> (Option<String>, RelayState) {
    let named = settings::load(store).relay;
    let state = look(named.as_deref());
    (named, state)
}

#[cfg(test)]
#[path = "relay_test.rs"]
mod tests;
