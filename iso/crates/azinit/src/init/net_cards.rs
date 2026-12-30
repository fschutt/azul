//! Which card of this server the settings mean.
//!
//! The settings name a card by the number that is built into it, `96:00:03:a1:b2:c3`, because the rescue system of a provider can say `enp1s0` where this
//! kernel says `eth0`. Everything after this works with the name of the kernel, so it is put in the place of the number once.
//!
//! A server must not stay dark because of a wrong number: a virtual server that was restored from a copy has a new card with a new number. When none of
//! the numbers is here and the server has one card, that card gets the first addresses that lead out.

use std::{
    fmt,
    path::Path,
    time::{Duration, Instant},
};

use azlin_proto::{
    node_json::{Card, Fixed, Mac, NodeJson},
    node_toml::Net,
};

use super::net::{interfaces, NET_CLASS};
use crate::{initwarn, util::present::present};

/// How long a card is waited for. The kernel looks for its cards beside the start of this program, and one can be found a moment later.
const PATIENCE: Duration = Duration::from_secs(10);
const LOOK_AGAIN: Duration = Duration::from_millis(250);

/// A card that the kernel has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Here {
    pub name: String,
    /// `None`: it could not be read.
    pub mac: Option<Mac>,
}

/// What a person has to know about a card of the settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Note {
    /// The server has no card with this number, and one card at all. It is taken.
    OnlyCard { wanted: String, name: String },
    /// The server has no card with this number, and its addresses are not set.
    NoCard { wanted: String },
}

impl fmt::Display for Note {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Note::OnlyCard { wanted, name } => write!(
                f,
                "there is no network card {wanted}; its addresses go to {name}, the only card"
            ),
            Note::NoCard { wanted } => {
                write!(f, "there is no network card {wanted}; it is passed over")
            }
        }
    }
}

/// The settings with the names of the kernel.
#[derive(Clone, Debug, Default)]
pub struct Matched {
    pub nets: Vec<Net>,
    pub notes: Vec<Note>,
}

/// The cards of a `node.json` as `node.toml` writes them.
#[must_use]
pub fn nets_of(node: &NodeJson) -> Vec<Net> {
    let router = |fixed: &[Fixed], is_v4: bool| {
        let mut routers = fixed.iter().filter_map(|fixed| fixed.gw);
        routers
            .find(|gw| gw.is_ipv4() == is_v4)
            .map(|gw| gw.to_string())
    };
    let net = |Card { card, dhcp, fixed }: &Card| Net {
        iface: card.to_string(),
        dhcp: (*dhcp).into(),
        addr: fixed.iter().map(|fixed| fixed.addr.into()).collect(),
        gateway4: router(fixed, true),
        gateway6: router(fixed, false),
    };
    node.net.iter().map(net).collect()
}

/// The number of the card, when the settings name it by that.
fn number(net: &Net) -> Option<Mac> {
    Mac::try_from(net.iface.clone()).ok()
}

/// Puts the names of the kernel in the place of the numbers. A card that is named by its name stays as it is.
#[must_use]
pub fn matched(wanted: &[Net], here: &[Here]) -> Matched {
    let mut found = Matched::default();
    let mut missing: Vec<&Net> = Vec::new();
    for net in wanted {
        let Some(mac) = number(net) else {
            found.nets.push(net.clone());
            continue;
        };
        match here.iter().find(|card| card.mac == Some(mac)) {
            Some(card) => found.nets.push(named(net, card)),
            None => missing.push(net),
        }
    }
    if let ([only], true) = (here, found.nets.is_empty()) {
        // the network without a router is the one between the servers: with its address alone nobody would reach this one
        let leads_out = |net: &&Net| net.dhcp || net.gateway4.is_some() || net.gateway6.is_some();
        let first = missing.iter().position(|net| leads_out(net)).unwrap_or(0);
        if first < missing.len() {
            let net = missing.remove(first);
            found.nets.push(named(net, only));
            found.notes.push(Note::OnlyCard {
                wanted: net.iface.clone(),
                name: only.name.clone(),
            });
        }
    }
    found
        .notes
        .extend(missing.into_iter().map(|net| Note::NoCard {
            wanted: net.iface.clone(),
        }));
    found
}

fn named(net: &Net, card: &Here) -> Net {
    Net {
        iface: card.name.clone(),
        ..net.clone()
    }
}

/// The cards of the server, without bridges and tunnels.
fn cards(class: &Path, names: Vec<String>) -> Vec<Here> {
    let is_card = |name: &String| {
        // policy: one that could not be looked at counts as a card, so its number is compared
        present(&class.join(name).join("device")).unwrap_or(true)
    };
    let here = |name: String| {
        let text = std::fs::read_to_string(class.join(&name).join("address"));
        let mac = text
            .ok()
            .and_then(|text| Mac::try_from(text.trim().to_string()).ok());
        Here { name, mac }
    };
    names.into_iter().filter(is_card).map(here).collect()
}

/// `wanted` with the names that the kernel of this server has, and a line in the log for each card that is not here. An empty answer to settings that are
/// not empty: no card of them is here, and the server asks all its cards for an address (DHCP).
#[must_use]
pub fn at_this_server(wanted: &[Net]) -> Vec<Net> {
    let numbers: Vec<Mac> = wanted.iter().filter_map(number).collect();
    let began = Instant::now();
    let here = loop {
        let here = cards(Path::new(NET_CLASS), interfaces());
        let is_whole = numbers
            .iter()
            .all(|mac| here.iter().any(|card| card.mac == Some(*mac)));
        if is_whole || began.elapsed() >= PATIENCE {
            break here;
        }
        std::thread::sleep(LOOK_AGAIN);
    };
    let Matched { nets, notes } = matched(wanted, &here);
    for note in notes {
        initwarn!("{note}");
    }
    nets
}

#[cfg(test)]
#[path = "net_cards_test.rs"]
mod net_cards_test;
