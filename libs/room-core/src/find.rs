//! Finding the others of a room, a conversation or a document, and who dials whom.
//!
//! There are three ways, and none of them says what somebody may do: that is asked of the room's members or
//! of the signed list of the document, by whoever is dialed, before anything goes out.
//!
//! - **On the drive** the document lies on: each device that has it open leaves a signed, sealed word with its
//!   place (`azlin_space_kit::documents`), and reads the words of the others.
//! - **Through a person**: the link they gave names the place of their device ([`Place`]).
//! - **Through the meeting service**, which AzMeet and AzChat use: it lists the places the members signed.
//!
//! What a way finds is a [`Finder`]'s list of [`Verified`] places; [`plan_dials`] is the rule for all of them.

use std::collections::{BTreeMap, BTreeSet};

/// How long a dial may go unanswered before the same device is dialed again (ms).
pub const REDIAL_MS: u64 = 15_000;
/// How long a listed device with a lower node id has to dial before this one does (ms).
pub const LET_DIAL_MS: u64 = 3_000;
/// The longest place on the wire: an id of 64 letters and a relay's address.
const PLACE_MAX: usize = 512;

/// Where a device can be dialed: its endpoint id, which its connections prove, and the relay that knows it. Never an
/// ip address: those get old, and they tell where somebody lives.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Place {
    /// 64 hex digits.
    pub node: String,
    pub relay: Option<String>,
}

impl Place {
    /// The place in one word: `<id>` or `<id>@<relay>`.
    #[must_use]
    pub fn word(&self) -> String {
        match &self.relay {
            Some(relay) => format!("{}@{relay}", self.node),
            None => self.node.clone(),
        }
    }

    /// `None` for anything that is no place.
    #[must_use]
    pub fn read(word: &str) -> Option<Place> {
        if word.len() > PLACE_MAX {
            return None;
        }
        let (node, relay) = word.split_once('@').map_or((word, None), |(node, relay)| (node, Some(relay)));
        let is_id = node.len() == 64 && node.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        let is_relay = relay.is_none_or(|r| r.starts_with("https://") && !r.chars().any(|c| c.is_whitespace() || c.is_control()));
        (is_id && is_relay).then(|| Place { node: node.to_string(), relay: relay.map(str::to_string) })
    }
}

/// A listed device whose announcement a member signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    pub node_id: String,
    /// What the endpoint dials: a [`Place`] or an iroh ticket.
    pub ticket: String,
    /// The member's device key, or who the document's list says it is.
    pub device: String,
}

/// A way to find the others.
pub trait Finder {
    /// This device can be reached at `place` from now on.
    fn announce(&mut self, place: &Place, now: u64);
    /// The others, as far as they are known now. Whoever is dialed asks for a proof all the same.
    fn others(&mut self, now: u64) -> Vec<Verified>;
}

/// A device that was dialed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dialed {
    pub ticket: String,
    pub at: u64,
    /// How often in a row it did not answer.
    pub tries: u32,
}

/// Whether the device `me` dials `other` at once: the lower node id does, the higher one waits a moment.
pub fn dials(me: &str, other: &str) -> bool {
    !me.is_empty() && me < other
}

/// The devices to dial now: those that are not connected, and that were never dialed, moved to a new ticket since, or have not answered
/// for [`REDIAL_MS`] (twice as long after every try). `listed_at`: since when a device is listed and not connected.
pub fn plan_dials(
    me: &str,
    peers: &[Verified],
    connected: &BTreeSet<String>,
    dialed: &BTreeMap<String, Dialed>,
    listed_at: &BTreeMap<String, u64>,
    now: u64,
) -> Vec<Verified> {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut plan = Vec::new();
    for p in peers {
        let mine = dials(me, &p.node_id) || listed_at.get(&p.node_id).is_some_and(|at| now.saturating_sub(*at) >= LET_DIAL_MS);
        if me.is_empty() || p.node_id == me || !mine || !seen.insert(p.node_id.as_str()) || connected.contains(&p.node_id) {
            continue;
        }
        let due = match dialed.get(&p.node_id) {
            None => true,
            Some(d) => d.ticket != p.ticket || now.saturating_sub(d.at) >= REDIAL_MS << d.tries.min(6),
        };
        if due {
            plan.push(p.clone());
        }
    }
    plan
}

#[cfg(test)]
#[path = "find_test.rs"]
mod find_test;
