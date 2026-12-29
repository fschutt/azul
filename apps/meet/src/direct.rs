//! Direct calls: one AzMeet reaches another by its iroh address, with no meetings service at any
//! point (ARCHITECTURE.md, "Direct calls").
//!
//! The caller dials the other computer's address (its full ticket, its ticket with the relay and no
//! IP addresses, or its bare endpoint id, which is found in the same network only) and, once
//! connected, says hello: its name and its own ticket. The callee
//! never takes the call by itself: it shows a prompt with the caller's name and sixteen safety
//! words made from both endpoint ids, which the two people read to each other, and answers Accept
//! or Decline. iroh's connection is end-to-end encrypted and authenticated by both endpoint ids, so
//! the call needs no room key and nothing from a server.
//!
//! More than two: whoever takes a newcomer into a call hands it the roster (everyone else's id,
//! name and ticket) and tells the others to expect it. Each side is asked about each person that
//! somebody else brings in ([`Newcomer`]): the newcomer dials nobody, and nobody lets the newcomer
//! in, before the person at that computer said yes.
//!
//! On the wire every direct-call message is a reliable message of kind [`KIND_DIRECT`]: the kind
//! byte, a version byte, then JSON. This module is the pure part: the messages, the safety words,
//! the address forms and the recent calls. `lib.rs` wires them to the endpoint and the window.

use azul_appkit::l10n::Text;
use serde::{Deserialize, Serialize};

/// Kind byte of a direct-call message (1 is the audio state, 2 to 5 video, 6 the sync, 7 the
/// relay envelope, 8 is kept for chat records).
pub const KIND_DIRECT: u8 = 9;
/// Version byte of a direct-call message. Both sides of a call have the same one: a message of
/// another version ends the call ([`Decoded::OtherVersion`]), so nobody can talk this side into a
/// weaker check of who is calling.
pub const DIRECT_VERSION: u8 = 2;
/// How many others a direct call has at most.
pub const MOST_PEOPLE: usize = 8;
/// How many people the others may ask this side about in one call. Those who were turned down
/// count too, so a program in the call cannot go on asking.
pub const MOST_NEWCOMERS: usize = 8;
/// The longest ticket of a roster that is dialed. One of an endpoint with a relay and five
/// addresses has about 250 characters; a longer one is a list of addresses to knock at.
pub const MOST_TICKET_CHARS: usize = 1024;
/// How many recent direct calls are kept.
pub const RECENTS: usize = 10;
/// How long an outgoing call rings before it is given up, ms.
pub const RING_MS: u64 = 45_000;

/// One person of a direct call as the roster names them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterPeer {
    /// The endpoint id: how a connection is recognised.
    pub id: String,
    /// The name they gave.
    pub name: String,
    /// Their ticket: how a newcomer dials them.
    pub ticket: String,
}

/// How many safety words a call shows: 16 words of 8 bits, 128 bits of the digest of both ids.
pub const SAFETY_WORDS: usize = 16;

/// A direct-call message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum DirectMsg {
    /// The caller's first message on the connection it dialed: its name and its ticket.
    Hello { name: String, ticket: String },
    /// The callee took the call: its name and its ticket.
    Accept { name: String, ticket: String },
    /// The callee said no; `busy`: it is in a meeting.
    Decline { busy: bool },
    /// To a newcomer: everyone else in the call. It asks its person about each, and dials those
    /// who may come.
    Roster { peers: Vec<RosterPeer> },
    /// To everyone else: a newcomer to expect. Its connection waits until the person said yes.
    Expect { peer: RosterPeer },
}

/// The bytes of `msg` on the wire.
#[must_use]
pub fn encode(msg: &DirectMsg) -> Vec<u8> {
    let mut bytes = vec![KIND_DIRECT, DIRECT_VERSION];
    bytes.extend(serde_json::to_vec(msg).unwrap_or_default());
    bytes
}

/// What bytes from a connection are to a direct call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decoded {
    /// Another kind of message.
    NotDirect,
    /// A direct-call message.
    Message(DirectMsg),
    /// A direct-call message of an AzMeet with another version of these messages.
    OtherVersion,
    /// A direct-call message that does not read.
    Damaged,
}

/// Reads a direct-call message.
#[must_use]
pub fn decode(bytes: &[u8]) -> Decoded {
    match bytes {
        [KIND_DIRECT, DIRECT_VERSION, json @ ..] => serde_json::from_slice(json).map_or(Decoded::Damaged, Decoded::Message),
        [KIND_DIRECT, _, ..] => Decoded::OtherVersion,
        [KIND_DIRECT] => Decoded::Damaged,
        _ => Decoded::NotDirect,
    }
}

/// The words the safety words are taken from: 256, one per byte, short and easy to say.
pub const WORDS: [&str; 256] = [
    "acorn", "actor", "adobe", "agent", "alarm", "album", "alder", "alpha", "amber", "anchor",
    "angle", "apple", "apron", "arch", "arena", "arrow", "aspen", "atlas", "attic", "autumn",
    "badge", "bagel", "baker", "bamboo", "banjo", "barley", "barn", "basil", "basket", "beach",
    "beacon", "bean", "bear", "beaver", "bell", "berry", "birch", "bison", "blade", "blanket",
    "bloom", "blue", "board", "boat", "bonnet", "bottle", "boulder", "bow", "bread", "brick",
    "bridge", "brook", "broom", "bubble", "bucket", "buffalo", "bugle", "butter", "button",
    "cabin", "cable", "cactus", "cake", "camel", "camera", "canal", "candle", "canoe", "canyon",
    "cape", "carbon", "cargo", "carpet", "carrot", "castle", "cedar", "cello", "chalk", "chapel",
    "cherry", "chess", "chimney", "cider", "cinema", "circus", "citrus", "clay", "cliff", "clock",
    "cloud", "clover", "coast", "cobalt", "cocoa", "comet", "compass", "copper", "coral", "cotton",
    "cougar", "crane", "crater", "crayon", "cricket", "crown", "crystal", "cup", "daisy", "delta",
    "desert", "diamond", "dolphin", "domino", "donkey", "dove", "dragon", "drum", "eagle", "easel",
    "echo", "eclipse", "elbow", "ember", "emerald", "engine", "falcon", "feather", "fern",
    "fiddle", "field", "fig", "flag", "flame", "flint", "flute", "forest", "fossil", "fountain",
    "fox", "galaxy", "garden", "garlic", "gazelle", "geyser", "ginger", "glacier", "globe",
    "goose", "granite", "grape", "gravel", "guitar", "hammer", "harbor", "harp", "hazel", "heron",
    "hill", "honey", "horizon", "hornet", "iceberg", "igloo", "island", "ivory", "jacket", "jade",
    "jaguar", "jasmine", "jelly", "jungle", "kayak", "kettle", "kite", "koala", "ladder", "lagoon",
    "lake", "lantern", "lemon", "lily", "linen", "lion", "lizard", "llama", "lotus", "magnet",
    "mango", "maple", "marble", "meadow", "melon", "meteor", "mint", "mirror", "moose", "mosaic",
    "moss", "motor", "mountain", "mule", "nectar", "needle", "nest", "nickel", "nutmeg", "oak",
    "oasis", "ocean", "olive", "onion", "opal", "orange", "orbit", "orchid", "otter", "owl",
    "paddle", "palm", "panda", "paper", "parrot", "peach", "pearl", "pebble", "pelican", "pepper",
    "piano", "pigeon", "pillow", "pine", "planet", "plum", "pony", "poppy", "prism", "pumpkin",
    "puzzle", "quail", "quartz", "quill", "rabbit", "radar", "radish", "raft", "rain", "raven",
    "reef", "ribbon", "ridge", "river", "robin", "rocket", "rose", "ruby", "saddle",
];

/// The safety words of a direct call between endpoints `a` and `b`, in one line, the words apart
/// by one space: sixteen words, one for each of the first 16 bytes of the SHA-384 digest of both
/// ids, the same on both sides whoever called. A person reads them out in four groups of four.
///
/// Every call shows all sixteen. What the other side says has no part in it: whoever stands
/// between two callers would else say to both "I show four words only", and four words are found
/// again with 65,000 tries.
#[must_use]
pub fn safety_words(a: &str, b: &str) -> String {
    let digest = azul_room_core::strong::direct_call_digest(a, b);
    let words: Vec<&str> = digest.iter().take(SAFETY_WORDS).map(|byte| WORDS[usize::from(*byte)]).collect();
    words.join(" ")
}

/// Which form of this computer's address the dialog shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddressForm {
    /// The full ticket: the endpoint id, the relay and the direct addresses. Faster to reach,
    /// but it shows this computer's IP addresses to whoever has it.
    #[default]
    WithAddresses,
    /// The endpoint id and the relay: no IP address in it.
    WithoutAddresses,
}

/// How a caller gets to this computer by the address shown, which the dialog says under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reach {
    /// By its IP addresses, and from elsewhere through the relay.
    #[default]
    Direct,
    /// Through the relay, from anywhere.
    ThroughRelay,
    /// The address is the bare endpoint id, as this computer has no relay: the other side finds it by looking on the local network,
    /// and only there.
    SameNetwork,
}

/// This computer's address as the dialog shows it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OwnAddress {
    pub text: String,
    pub reach: Reach,
}

/// This computer's address in `form`, from its `ticket`, its ticket without IP addresses (`relay_ticket`, empty without a relay)
/// and its endpoint `id`.
#[must_use]
pub fn address(form: AddressForm, ticket: &str, relay_ticket: &str, id: &str) -> OwnAddress {
    let (text, reach) = match form {
        AddressForm::WithAddresses if ticket.is_empty() => (id, Reach::Direct),
        AddressForm::WithAddresses => (ticket, Reach::Direct),
        AddressForm::WithoutAddresses if relay_ticket.is_empty() => (id, Reach::SameNetwork),
        AddressForm::WithoutAddresses => (relay_ticket, Reach::ThroughRelay),
    };
    OwnAddress { text: text.to_string(), reach }
}

/// Whether `text` is a bare endpoint id (64 hex digits), which names the endpoint a connection
/// will come from.
#[must_use]
pub fn is_bare_id(text: &str) -> bool {
    let text = text.trim();
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// A direct call kept in the list of recent calls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recent {
    /// The other person's name.
    pub name: String,
    /// The address to call them again: their ticket.
    pub address: String,
    /// When, seconds since 1970.
    pub at: i64,
    /// This side called (else it was called).
    pub outgoing: bool,
}

/// Puts `call` first in `recents`: an earlier call to the same address goes, at most
/// [`RECENTS`] stay.
pub fn remember(recents: &mut Vec<Recent>, call: Recent) {
    recents.retain(|r| r.address != call.address);
    recents.insert(0, call);
    recents.truncate(RECENTS);
}

/// The recent calls as the settings keep them (JSON).
#[must_use]
pub fn recents_to_text(recents: &[Recent]) -> String {
    serde_json::to_string(recents).unwrap_or_default()
}

/// The recent calls read back; nothing for text that does not read.
#[must_use]
pub fn recents_from_text(text: &str) -> Vec<Recent> {
    serde_json::from_str(text).unwrap_or_default()
}

/// How long a connection that came in may wait for its hello before it is dropped, ms.
pub const HELLO_MS: u64 = 10_000;

/// A call this side is making: dialed, not taken yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outgoing {
    /// What was dialed: a ticket, or a bare endpoint id.
    pub address: String,
    /// The connection it came up on, once it did.
    pub handle: Option<u64>,
    /// The callee's endpoint id, which the address names. Only a connection that comes from there is this call: somebody else who
    /// connects while it is being dialed is not the one called.
    pub id: String,
    /// The safety words, once connected; empty before.
    pub words: String,
    /// When it was dialed (the window's clock, ms): it rings [`RING_MS`] at most.
    pub since_ms: u64,
    /// The endpoint ids of those whose own call was accepted here meanwhile.
    pub accepted_meanwhile: Vec<String>,
}

/// Which of two connections stays when two people called each other and both accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stays {
    /// The one this side dialed.
    Mine,
    /// The one the other side dialed.
    Theirs,
}

impl Stays {
    /// The one that the smaller endpoint id dialed, so that both sides say the same.
    #[must_use]
    pub fn of(own_id: &str, their_id: &str) -> Self {
        if own_id.to_ascii_lowercase() < their_id.to_ascii_lowercase() { Self::Mine } else { Self::Theirs }
    }
}

impl Outgoing {
    /// Whether `id` called this side while this call rang, and was accepted here.
    #[must_use]
    pub fn crosses(&self, id: &str) -> bool {
        self.accepted_meanwhile.iter().any(|accepted| accepted.eq_ignore_ascii_case(id))
    }
}

/// A call coming in, shown as a prompt until Accept or Decline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incoming {
    /// The connection it came on.
    pub handle: u64,
    /// The caller's endpoint id.
    pub id: String,
    /// The name the caller gave.
    pub name: String,
    /// The caller's address, which names nobody else: how a newcomer to the call dials them, and the recent call's address.
    pub ticket: String,
    /// The safety words of both ids.
    pub words: String,
}

/// Somebody whom a person in the call wants to bring in. Until this side's person said yes nothing
/// is dialed, and a connection of theirs hears nothing and is not heard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Newcomer {
    /// Who it is, as the one who brings them says.
    pub person: RosterPeer,
    /// The name of the one in the call who brings them.
    pub by: String,
    /// Who dials.
    pub way: Way,
    /// What this side's person said.
    pub answer: Answer,
    /// Their connection, when it came before the answer.
    pub waits_on: Option<u64>,
}

/// Which side dials a newcomer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// They dial this side ([`DirectMsg::Expect`]).
    TheyDial,
    /// This side dials them ([`DirectMsg::Roster`]).
    WeDial,
}

/// What this side's person said about a newcomer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// Nothing yet: the dialog asks.
    Open,
    /// They may join.
    LetIn,
    /// They may not. They are not asked about again in this call.
    TurnedDown,
}

/// What became of a person that somebody in the call named ([`DirectState::brings`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Named {
    /// The dialog asks about them.
    Asked,
    /// They are in the call, or were asked about before.
    Known,
    /// The call is full, or the others asked about too many.
    TooMany,
    /// No endpoint id, or a ticket that is no address of one computer.
    NoAddress,
}

/// Which question the dialog asks. Its buttons answer this one, also when another came up while
/// the person was about to click.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// Somebody calls on this connection.
    Call(u64),
    /// Somebody in the call brings in the person with this endpoint id.
    Newcomer(String),
}

/// A connection that came in while this side was in no meeting: a caller once it says hello,
/// dropped after [`HELLO_MS`] without one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Knock {
    pub handle: u64,
    pub id: String,
    pub since_ms: u64,
}

/// This device's direct calls.
#[derive(Debug, Clone, Default)]
pub struct DirectState {
    /// The direct-call screen shows (Settings > Meetings > "Direct call...").
    pub open: bool,
    /// Which form of this computer's address the screen shows.
    pub form: AddressForm,
    /// The Call field as typed.
    pub call_text: String,
    /// "Copy" was clicked for the address shown.
    pub copied: bool,
    /// The call this side is making.
    pub outgoing: Option<Outgoing>,
    /// The call coming in, prompting.
    pub incoming: Option<Incoming>,
    /// Connections waiting for their hello.
    pub knocks: Vec<Knock>,
    /// In a direct call (the call screen shows it).
    pub in_call: bool,
    /// The others in the call: their connection and who they are.
    pub people: Vec<(u64, RosterPeer)>,
    /// Whom the others in the call want to bring in, and what this side's person said to it.
    pub newcomers: Vec<Newcomer>,
    /// The safety words of the call with the first person in it, for the header.
    pub words: String,
    /// What the last call came to, under the Call field; empty for nothing. It is said in the language of the layout pass.
    pub note: Text,
    /// The recent calls, newest first.
    pub recents: Vec<Recent>,
}

impl DirectState {
    /// No call, the recent calls `recents` (what the tests build one with).
    #[cfg(test)]
    #[must_use]
    pub fn new(recents: Vec<Recent>) -> Self {
        DirectState {
            recents,
            ..DirectState::default()
        }
    }

    /// The call of endpoint `id` on connection `handle` was accepted here, perhaps while this side calls too.
    pub fn accepted_here(&mut self, handle: u64, id: &str) {
        // Who dials while the other one's call is on its way sees that one come up first: both sides take it for their own call, and
        // the accepted one is this side's own as well. It rings no more.
        if self.outgoing.as_ref().is_some_and(|out| out.handle == Some(handle)) {
            self.outgoing = None;
        }
        if let Some(out) = self.outgoing.as_mut() {
            out.accepted_meanwhile.push(id.to_string());
        }
    }

    /// The name of the person with endpoint id `id` in the call, or of one who is brought into it.
    #[must_use]
    pub fn name_of(&self, id: &str) -> Option<String> {
        self.people
            .iter()
            .map(|(_, p)| p)
            .chain(self.newcomers.iter().map(|n| &n.person))
            .find(|p| p.id.eq_ignore_ascii_case(id))
            .map(|p| p.name.clone())
    }

    /// Whether nobody else can come into the call.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.people.len() >= MOST_PEOPLE
    }

    /// Somebody in the call, `by`, names `person` as one more: the person at this computer is
    /// asked, once for each newcomer.
    pub fn brings(&mut self, by: &str, person: RosterPeer, way: Way) -> Named {
        let dialable = match way {
            Way::TheyDial => true,
            Way::WeDial => !person.ticket.is_empty() && person.ticket.len() <= MOST_TICKET_CHARS,
        };
        if !is_bare_id(&person.id) || !dialable {
            return Named::NoAddress;
        }
        if self.name_of(&person.id).is_some() {
            return Named::Known;
        }
        if self.is_full() || self.newcomers.len() >= MOST_NEWCOMERS {
            return Named::TooMany;
        }
        let by = by.to_string();
        self.newcomers.push(Newcomer { person, by, way, answer: Answer::Open, waits_on: None });
        Named::Asked
    }

    /// The newcomer with endpoint id `id`.
    pub fn newcomer_mut(&mut self, id: &str) -> Option<&mut Newcomer> {
        self.newcomers.iter_mut().find(|n| n.person.id.eq_ignore_ascii_case(id))
    }

    /// The newcomer the dialog asks about: the first without an answer.
    #[must_use]
    pub fn asks_about(&self) -> Option<&Newcomer> {
        self.newcomers.iter().find(|n| n.answer == Answer::Open)
    }

    /// Whether connection `handle` belongs to someone in the call.
    #[must_use]
    pub fn in_call_with(&self, handle: u64) -> bool {
        self.people.iter().any(|(h, _)| *h == handle)
    }

    /// The call is over: nobody in it, nobody on the way into it.
    pub fn end_call(&mut self) {
        self.in_call = false;
        self.people.clear();
        self.newcomers.clear();
        self.words.clear();
    }
}

#[cfg(test)]
#[path = "direct_safety_test.rs"]
mod direct_safety_test;

#[cfg(test)]
mod tests {
    use super::*;

    const ADA: &str = "1f2e3d4c5b6a79881f2e3d4c5b6a79881f2e3d4c5b6a79881f2e3d4c5b6a7988";
    const BEN: &str = "a0b1c2d3e4f5a6b7a0b1c2d3e4f5a6b7a0b1c2d3e4f5a6b7a0b1c2d3e4f5a6b7";

    #[test]
    fn the_safety_words_are_256_different_plain_words() {
        let mut seen = std::collections::BTreeSet::new();
        for w in WORDS {
            assert!(!w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase()), "{w}");
            assert!(seen.insert(w), "{w} twice");
        }
    }

    #[test]
    fn the_address_without_ip_addresses_has_the_relay_or_says_that_it_is_for_the_same_network() {
        let shown = |form, ticket: &str, relay_ticket: &str| {
            let own = address(form, ticket, relay_ticket, ADA);
            (own.text, own.reach)
        };
        assert_eq!(shown(AddressForm::WithAddresses, "endpointxyz", "endpointrelay"), ("endpointxyz".into(), Reach::Direct));
        assert_eq!(shown(AddressForm::WithoutAddresses, "endpointxyz", "endpointrelay"), ("endpointrelay".into(), Reach::ThroughRelay));
        assert_eq!(shown(AddressForm::WithoutAddresses, "endpointxyz", ""), (ADA.into(), Reach::SameNetwork));
        assert_eq!(shown(AddressForm::WithAddresses, "", ""), (ADA.into(), Reach::Direct), "no ticket yet: the id");
        assert!(is_bare_id(ADA) && !is_bare_id("endpointxyz"));
    }

    #[test]
    fn a_direct_call_knows_its_people_by_id_and_forgets_them_when_it_ends() {
        let mut state = DirectState::new(Vec::new());
        state.in_call = true;
        state.people.push((7, RosterPeer { id: BEN.into(), name: "Ben".into(), ticket: "b".into() }));
        let ada = RosterPeer { id: ADA.into(), name: "Ada".into(), ticket: "a".into() };
        assert_eq!(state.brings("Ben", ada, Way::TheyDial), Named::Asked);
        assert_eq!(state.name_of(&BEN.to_uppercase()).as_deref(), Some("Ben"));
        assert_eq!(state.name_of(ADA).as_deref(), Some("Ada"), "a newcomer's name is known");
        assert!(state.in_call_with(7) && !state.in_call_with(8));
        state.end_call();
        assert!(!state.in_call && state.people.is_empty() && state.newcomers.is_empty());
        assert_eq!(state.name_of(BEN), None);
    }

    #[test]
    fn a_recent_call_goes_first_once_and_the_list_stays_short() {
        let call = |name: &str, address: &str, at: i64| Recent { name: name.into(), address: address.into(), at, outgoing: true };
        let mut recents = Vec::new();
        remember(&mut recents, call("Ben", "b", 1));
        remember(&mut recents, call("Cleo", "c", 2));
        remember(&mut recents, call("Ben", "b", 3));
        assert_eq!(recents.iter().map(|r| (r.name.as_str(), r.at)).collect::<Vec<_>>(), vec![("Ben", 3), ("Cleo", 2)]);
        for i in 0..20 {
            remember(&mut recents, call("X", &format!("x{i}"), 10 + i));
        }
        assert_eq!(recents.len(), RECENTS);
        assert_eq!(recents_from_text(&recents_to_text(&recents)), recents);
        assert!(recents_from_text("not json").is_empty());
    }
}
