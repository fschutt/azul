//! Who has a record of this device: the members that are connected get it over their connections and say so ([`ChatGot`]); the service
//! gets it only for a member who is not connected, or who does not say so in time ([`CONFIRM_MS`]).
//!
//! The rule is one-sided on purpose. A member counts as having a record only when its device said so, never because a connection looked
//! alive: a phone that sleeps, a connection that died a moment ago or an app that knows no [`ChatGot`] ends with the record on the
//! service. A record that is on both ways is listed once.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// Kind byte of the word that records arrived, between peers.
pub const KIND_CHAT_GOT: u8 = 13;
const GOT_VERSION: u8 = 1;
/// The most records one word names.
const MAX_GOT: usize = 200;
/// How long a connected member has to say that it got a record (ms). Then the service gets it as well.
pub const CONFIRM_MS: u64 = 4_000;

/// "I have these records of the room": from a device that stored them, to the device that wrote them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatGot {
    pub room: String,
    pub ids: Vec<String>,
}

impl ChatGot {
    /// The word on the wire: the kind byte, the version byte, the JSON.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = vec![KIND_CHAT_GOT, GOT_VERSION];
        bytes.extend(serde_json::to_vec(self).unwrap_or_default());
        bytes
    }

    /// A word read back; `None` for any other kind, another version, bad JSON, or more records than one word names.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<ChatGot> {
        match bytes {
            [KIND_CHAT_GOT, GOT_VERSION, json @ ..] => serde_json::from_slice(json).ok().filter(|got: &ChatGot| got.ids.len() <= MAX_GOT),
            _ => None,
        }
    }
}

/// A record on its way.
#[derive(Debug, Default)]
struct Sent {
    /// Since when it can have arrived at the members that are connected.
    since: Option<u64>,
    got: BTreeSet<String>,
}

/// What is known about the records of this device that are not everywhere yet.
#[derive(Debug, Default)]
pub(crate) struct Delivery {
    /// The members that are connected. None: this app has no connections of its own, and the service gets every record.
    linked: Option<BTreeSet<String>>,
    sent: BTreeMap<String, Sent>,
}

/// What a record still needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// The members that lack it are connected and have a moment to say that they got it.
    Wait,
    /// The service keeps it for somebody.
    Service,
    /// Every member has it.
    Done,
}

impl Delivery {
    pub(crate) fn set_linked(&mut self, linked: BTreeSet<String>) {
        self.linked = Some(linked);
    }

    /// Whether the app says who is connected: then who has a record is known from the devices themselves.
    pub(crate) fn is_told(&self) -> bool {
        self.linked.is_some()
    }

    /// Whether some device said that it has record `id`.
    pub(crate) fn somebody_has(&self, id: &str) -> bool {
        self.sent.get(id).is_some_and(|sent| !sent.got.is_empty())
    }

    /// `device` has these records.
    pub(crate) fn got(&mut self, device: &str, ids: &[String]) {
        for id in ids {
            if let Some(sent) = self.sent.get_mut(id) {
                sent.got.insert(device.to_string());
            }
        }
    }

    /// What record `id` needs now. `others`: the members it is for. `handed_out`: it went out over the connections, and how
    /// long it may travel (ms) before [`CONFIRM_MS`] counts.
    /// Without `now` the time does not run.
    pub(crate) fn way<'a>(&mut self, id: &str, others: impl Iterator<Item = &'a str>, handed_out: Option<u64>, now: Option<u64>) -> Way {
        let Some(linked) = &self.linked else {
            return Way::Service;
        };
        let sent = self.sent.entry(id.to_string()).or_default();
        if let (Some(travels), None) = (handed_out, sent.since) {
            sent.since = now.map(|now| now + travels);
        }
        let late = sent.since.zip(now).is_some_and(|(since, now)| now.saturating_sub(since) >= CONFIRM_MS);
        let mut way = Way::Done;
        let mut nobody = true;
        for device in others {
            nobody = false;
            if sent.got.contains(device) {
                continue;
            }
            if late || !linked.contains(device) {
                return Way::Service;
            }
            way = Way::Wait;
        }
        // Nobody else is known in the room: the service keeps the record, as it always did, for somebody who came in a moment ago.
        if nobody {
            Way::Service
        } else {
            way
        }
    }

    /// Record `id` is where it has to be.
    pub(crate) fn forget(&mut self, id: &str) {
        self.sent.remove(id);
    }
}

#[cfg(test)]
#[path = "delivery_test.rs"]
mod delivery_test;
