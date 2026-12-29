//! Which relays this computer connects to.
//!
//! An iroh endpoint connects to every relay that an address names, and whoever runs a relay sees the IP address of everybody who
//! connects to it. An address is a text from somebody else: Carl can give out one with a relay of his own, and Ben can bring Carl in
//! with Carl's id and a relay of Ben's. With "Without IP addresses" chosen (`through_relays_only`), AzMeet therefore connects through the
//! relays it knows ([`known`]) and through no other. [`dial`] is the only place where AzMeet dials, and it looks at the address first.
//! For a relay that is not known it sends nothing and says which one it is. In a direct call the window then asks, and "Connect once"
//! dials with [`Leave::Once`]. In a meeting the person stands as not connected, and the call goes on for the others.
//!
//! Without that switch the other side sees the IP addresses of this computer anyway, and every address is dialed as it is.

use azul::vec::StringVec;

use super::*;

/// A relay that this AzMeet does not know, as an address names it. Two spellings of one relay are the same one here
/// (`IrohEndpoint::unknown_relays_in_ticket`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownRelay(String);

/// The longest host that a sentence shows whole, in characters. Names are shorter.
const HOST_CHARS: usize = 60;

impl UnknownRelay {
    /// The relay at `url`, for a scenario (`e2e_ops.rs`) that shows the question about it.
    #[must_use]
    pub fn shown(url: &str) -> Self {
        Self(url.to_string())
    }

    /// Its host, and the port when it has one of its own: "relay.example.com:8443". A very long one is cut in front, because its end
    /// says whose it is.
    #[must_use]
    pub fn host(&self) -> String {
        let rest = self.0.split_once("://").map_or(self.0.as_str(), |(_, rest)| rest);
        let place = rest.split(['/', '?', '#']).next().unwrap_or(rest);
        let host = place.rsplit('@').next().unwrap_or(place);
        let chars = host.chars().count();
        if chars <= HOST_CHARS {
            return host.to_string();
        }
        std::iter::once('…').chain(host.chars().skip(chars - HOST_CHARS + 1)).collect()
    }
}

/// To which relays an address leads.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Leads {
    /// To known ones, or to none.
    ToKnown,
    /// To this one, which is not known.
    To(UnknownRelay),
    /// To several that are not known: this one and others. A computer has one relay, so nobody is asked about such an address.
    ToSeveral(UnknownRelay),
}

/// What the person at this computer said about the relay in an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Leave {
    /// Nothing: only known relays.
    KnownOnly,
    /// This one too, for one dial.
    Once(UnknownRelay),
}

/// What became of an address that was to be dialed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Dial {
    /// The connection is on its way.
    Started,
    /// Nothing was sent: the address names this relay, which is not known here.
    Unknown(UnknownRelay),
    /// Nothing was sent: it is no address, it names several relays that are not known, or there is no endpoint.
    Impossible,
}

/// The relays that need no question: Azlin's, the one that this computer uses itself, and the one of the shared Azlin config, where a
/// team names its own. iroh's public ones are known to the endpoint. Nothing that somebody else sends adds one.
fn known(s: &MeetState) -> StringVec {
    let used = s.room.as_ref().map(|room| room.relay.clone());
    let teams = shared_relay_setting().map(|setting| rooms::relay_choice(Some(setting), ""));
    let urls = used.into_iter().chain(teams).filter_map(|relay| match relay {
        Relay::Custom(url) => Some(url),
        Relay::Off | Relay::Default => None,
    });
    let known = std::iter::once(rooms::AZLIN_RELAY.to_string()).chain(urls);
    StringVec::from_vec(known.map(|url| AzString::from(url.as_str())).collect())
}

/// To which relays `address` leads; every address leads to known ones while this computer shows its IP addresses anyway.
fn leads(s: &MeetState, reader: &IrohEndpoint, address: &str) -> Leads {
    if !through_relays_only(s) {
        return Leads::ToKnown;
    }
    let unknown = reader.unknown_relays_in_ticket(address, known(s));
    let mut unknown = unknown.iter().map(|url| UnknownRelay(url.as_str().to_string()));
    match (unknown.next(), unknown.next()) {
        (None, None | Some(_)) => Leads::ToKnown,
        (Some(relay), None) => Leads::To(relay),
        (Some(relay), Some(_)) => Leads::ToSeveral(relay),
    }
}

/// Dials `address`, if it leads to known relays only or to the one that `leave` names. The only place where AzMeet connects to anybody.
pub(crate) fn dial(s: &MeetState, address: &str, leave: &Leave) -> Dial {
    let Some(endpoint) = s.endpoint.as_ref() else {
        return Dial::Impossible;
    };
    match leads(s, endpoint, address) {
        Leads::ToKnown => {}
        Leads::To(relay) => match leave {
            Leave::Once(allowed) if *allowed == relay => {}
            Leave::Once(_) | Leave::KnownOnly => return Dial::Unknown(relay),
        },
        Leads::ToSeveral(_) => return Dial::Impossible,
    }
    if endpoint.connect(address) {
        Dial::Started
    } else {
        Dial::Impossible
    }
}

/// Dials the devices in `plan`, whose addresses a meeting's list of participants gives (`purpose`, for the line on stderr: "" or " for
/// the chat"). Nobody is asked about a relay here: a device behind one that is not known stays out, and the others are dialed.
pub(crate) fn dial_listed(s: &MeetState, plan: &[PeerRecord], purpose: &str) {
    if s.endpoint.is_none() {
        return;
    }
    for p in plan {
        let (me, name, id) = (&s.name, &p.name, short_id(&p.node_id));
        match dial(s, &p.ticket, &Leave::KnownOnly) {
            Dial::Started => eprintln!("[azmeet] {me}: dialing {name}{purpose} ({id})"),
            Dial::Unknown(relay) => eprintln!("[azmeet] {me}: not dialing {name}{purpose} ({id}): the relay {} is not known here", relay.host()),
            Dial::Impossible => eprintln!("[azmeet] {me}: cannot dial {name}{purpose} ({id})"),
        }
    }
}

/// The relay because of which this computer does not dial `address`; `None` when it does.
pub(crate) fn in_the_way(s: &MeetState, address: &str) -> Option<UnknownRelay> {
    match leads(s, s.endpoint.as_ref()?, address) {
        Leads::ToKnown => None,
        Leads::To(relay) | Leads::ToSeveral(relay) => Some(relay),
    }
}

#[cfg(test)]
#[path = "relays_test.rs"]
pub(crate) mod relays_test;
