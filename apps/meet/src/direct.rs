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
//! in, before the person at that computer said yes. The two say to each other who they are, on their
//! own connection, once their person said yes ([`DirectMsg::Joins`]): the name in the roster is a
//! hint of the one who brings them, and nobody is in the call by it. The address in the roster is what
//! the first connection is made with; from then on the one that they say themselves counts.
//!
//! A name is what a person claims, wherever it comes from. The safety words belong to two people: this
//! side has other words with each person in the call. The same words on both screens show that nobody
//! stands between the two. They do not show who the other one is: that is heard by the voice.
//!
//! On the wire every direct-call message is a reliable message of kind [`KIND_DIRECT`]: the kind
//! byte, a version byte, then JSON. This module is the pure part: the messages, the safety words,
//! the address forms and the recent calls. `lib.rs` wires them to the endpoint and the window.

use azlin_lookalike::NameAsRead;
use azul_appkit::l10n::Text;
use serde::{Deserialize, Serialize};

use crate::reachable::{Claim, Reachable};
use crate::relays::UnknownRelay;

/// Kind byte of a direct-call message (1 is the audio state, 2 to 5 video, 6 the sync, 7 the
/// relay envelope, 8 is kept for chat records).
pub const KIND_DIRECT: u8 = 9;
/// Version byte of a direct-call message. Both sides of a call have the same one: a message of
/// another version ends the call ([`Decoded::OtherVersion`]), so nobody can talk this side into a
/// weaker check of who is calling.
pub const DIRECT_VERSION: u8 = 3;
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

/// One person of a direct call as a message names them. The three are what the sender says: a [`Person`] is made of them when id and
/// ticket fit each other ([`Reachable::claimed`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RosterPeer {
    /// The endpoint id: how a connection is recognised.
    pub id: String,
    /// The name that the sender knows them by: a hint, until they say their own ([`DirectMsg::Joins`]).
    pub name: String,
    /// Their ticket: how a newcomer dials them.
    pub ticket: String,
}

/// Somebody in a direct call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    /// Their endpoint and the address that leads to it.
    pub who: Reachable,
    /// Their name, as they said it themselves on their own connection. Two people can say the same one ([`same_name`]).
    pub name: String,
}

impl From<&Person> for RosterPeer {
    fn from(person: &Person) -> Self {
        RosterPeer { id: person.who.id().to_string(), name: person.name.clone(), ticket: person.who.address().to_string() }
    }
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
    /// Between two people whom a third one brought together, on their own connection: the person here lets you in, and this is
    /// their name and their ticket. Both say it, and the two are in the call with each other once both did.
    Joins { name: String, ticket: String },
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

/// Whether `c` is a bracket of any kind (the opening and closing punctuation of Unicode 17 without the quotation marks, and what
/// is called a bracket among the other signs).
fn is_bracket(c: char) -> bool {
    matches!(u32::from(c),
        0x28 | 0x29 | 0x3C | 0x3E | 0x5B | 0x5D | 0x7B | 0x7D | 0x0F3A..=0x0F3D | 0x169B | 0x169C | 0x2045 | 0x2046
        | 0x207D | 0x207E | 0x208D | 0x208E | 0x2308..=0x230B | 0x2329 | 0x232A | 0x239B..=0x23B6 | 0x23DC..=0x23E1
        | 0x2768..=0x2775 | 0x27C5 | 0x27C6 | 0x27E6..=0x27EF | 0x2983..=0x2998 | 0x29D8..=0x29DB | 0x29FC | 0x29FD
        | 0x2E02..=0x2E05 | 0x2E09 | 0x2E0A | 0x2E0C | 0x2E0D | 0x2E1C | 0x2E1D | 0x2E22..=0x2E29 | 0x2E55..=0x2E5C
        | 0x3008..=0x3011 | 0x3014..=0x301B | 0xFD3E | 0xFD3F | 0xFE17 | 0xFE18 | 0xFE35..=0xFE44 | 0xFE47 | 0xFE48
        | 0xFE59..=0xFE5E | 0xFF08 | 0xFF09 | 0xFF3B | 0xFF3D | 0xFF5B | 0xFF5D | 0xFF5F | 0xFF60 | 0xFF62 | 0xFF63)
}

/// Whether nobody sees anything of `text`.
fn shows_nothing(text: &str) -> bool {
    text.chars().all(|c| c.is_whitespace() || c.is_control() || azlin_lookalike::is_invisible(c) || azlin_lookalike::is_blank(c))
}

/// What stands before the first bracket in `name`; all of it when there is none.
#[must_use]
pub fn before_brackets(name: &str) -> &str {
    name.split(is_bracket).next().unwrap_or_default()
}

/// What a name is compared by: what a person reads in it, without what stands in brackets behind it.
fn compared(name: &str) -> NameAsRead {
    let front = before_brackets(name);
    NameAsRead::of(if shows_nothing(front) { name } else { front })
}

/// How many characters of an endpoint id stand for it where a person reads it.
pub const ID_CHARS: usize = 10;
/// How many characters of a name show when the beginning of the id stands behind it.
const CHARS_BEFORE_ID: usize = 24;

/// The beginning of `name`, as it shows before an id.
fn beginning(name: &str) -> &str {
    name.char_indices().nth(CHARS_BEFORE_ID).map_or(name, |(end, _)| &name[..end])
}

/// Whether a person takes `one` and `other` for the same name. Everybody chooses their own: "Carl", "carl.", "Carl (1398f62c6d)" and
/// "Carl" with a Cyrillic letter in it are one name here, else somebody would call themselves so. "Zoë" and "Zoe" are one as well, in
/// a call that has both. Two that differ only far behind are one: a narrow place shows no more than their beginning.
#[must_use]
pub fn same_name(one: &str, other: &str) -> bool {
    if compared(one).is(&compared(other)) {
        return true;
    }
    let (front, others) = (beginning(one), beginning(other));
    // (two short names are their own beginnings)
    let cut = front.len() < one.len() || others.len() < other.len();
    cut && compared(front).is(&compared(others))
}

/// `name` with the beginning of the endpoint id `id` behind it: "Carl (1398f62c6d)". A long name is shortened for it.
#[must_use]
pub fn with_id(name: &str, id: &str) -> String {
    let id = id.get(..ID_CHARS).unwrap_or(id);
    let front = beginning(name);
    let more = if front.len() < name.len() { "\u{2026}" } else { "" };
    format!("{}{more} ({id})", front.trim_end())
}

/// What stands behind a person's name in a direct call, and in the list of recent calls from then on. In the list it is the id as well
/// where somebody else with this name is in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    /// The name stands alone: nobody else had the same one, and it needs no id ([`needs_id`]).
    Nothing,
    /// The beginning of this endpoint id ([`with_id`]).
    Id(String),
}

impl Mark {
    /// `name` as it stands with this mark.
    #[must_use]
    pub fn behind(&self, name: &str) -> String {
        match self {
            Self::Nothing => name.to_string(),
            Self::Id(id) => with_id(name, id),
        }
    }
}

/// Words with a name in two parts: before the id that [`with_id`] put behind the name, and from the id on ("Carl", "(1398f62c6d)'s
/// screen"). A narrow place cuts the first part off and never the second.
#[must_use]
pub fn split_at_id(words: &str) -> Option<(&str, &str)> {
    // (the last one: what stands before it is the person's own text)
    words.rmatch_indices(" (").map(|(at, _)| (&words[..at], &words[at + 1..])).find(|(_, rest)| {
        let id = rest[1..].split(')').next().unwrap_or_default();
        id.len() == ID_CHARS && id.len() + 1 < rest.len() && id.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

/// Whether `name` stands with a part of the id behind it even when nobody else has the same one: it has a bracket, so it could end like a
/// name that AzMeet put an id behind ("Carl (1398f62c6d)"); it has signs that show nothing and take up room, which push what comes
/// behind them out of a tile ("Carl", 19 of them, "x"); or it shows nothing.
#[must_use]
pub fn needs_id(name: &str) -> bool {
    name.chars().any(|c| is_bracket(c) || azlin_lookalike::is_blank(c)) || shows_nothing(beginning(name))
}

/// Which form of this computer's address the dialog shows, and with it how this computer is connected to everybody.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddressForm {
    /// The full ticket: the endpoint id, the relay and the direct addresses. Faster to reach,
    /// but it shows this computer's IP addresses to whoever has it.
    #[default]
    WithAddresses,
    /// The endpoint id and the relay. The endpoint has no IP transport then: everything goes through relays, in both directions,
    /// and neither the address nor a connection tells the other side an IP address of this computer. The meeting server and the
    /// relays see it. An address can name a relay that its owner runs: that one is asked about first ([`crate::relays`]).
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
    /// Through the relay, once this computer has reached it. There is no address before that.
    RelayAwaited,
    /// Not at all: an address without IP addresses needs a relay, and this computer uses none.
    NoRelay,
}

/// This computer's address as the dialog shows it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OwnAddress {
    pub text: String,
    pub reach: Reach,
}

/// This computer's address in `form`, from its `ticket`, its ticket with the relay alone (`relay_ticket`, empty before the relay is
/// reached) and its endpoint `id`.
#[must_use]
pub fn address(form: AddressForm, ticket: &str, relay_ticket: &str, id: &str) -> OwnAddress {
    let (text, reach) = match form {
        AddressForm::WithAddresses if ticket.is_empty() => (id, Reach::Direct),
        AddressForm::WithAddresses => (ticket, Reach::Direct),
        AddressForm::WithoutAddresses if relay_ticket.is_empty() => ("", Reach::RelayAwaited),
        AddressForm::WithoutAddresses => (relay_ticket, Reach::ThroughRelay),
    };
    OwnAddress { text: text.to_string(), reach }
}

/// A direct call kept in the list of recent calls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recent {
    /// The other person's name.
    pub name: String,
    /// What stood behind it in the call: who else was there is not known any more when the list shows. Or the id, since a call with
    /// somebody else of this name.
    pub mark: Mark,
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
    /// Whom the address leads to that was dialed. Only a connection that comes from there is this call: somebody else who connects
    /// while it is being dialed is not the one called.
    pub who: Reachable,
    /// The connection it came up on, once it did.
    pub handle: Option<u64>,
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
    /// The caller. A newcomer to the call dials them at this address, and so does the recent call.
    pub who: Reachable,
    /// The name the caller gave.
    pub name: String,
    /// The safety words of both ids.
    pub words: String,
}

/// The name of somebody whom a third one brings in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoesBy {
    /// What the one who brings them calls them. It can be any name.
    Hint(String),
    /// What they call themselves, said on their own connection. This one counts.
    Own(String),
}

impl GoesBy {
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Hint(name) | Self::Own(name) => name,
        }
    }
}

/// Somebody whom a person in the call wants to bring in. Until this side's person said yes nothing
/// is dialed, and a connection of theirs hears nothing and is not heard. They are in the call once
/// both sides said yes ([`Newcomer::comes_in`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Newcomer {
    /// Their endpoint, as the one who brings them says.
    pub who: Reachable,
    /// Their name.
    pub name: GoesBy,
    /// The one in the call who brings them.
    pub by: Person,
    /// Who dials.
    pub way: Way,
    /// What this side's person said.
    pub answer: Answer,
    /// Their connection, once it stands.
    pub connection: Option<u64>,
    /// Whether the relay in their address needs a word of its own.
    pub relay: RelayWord,
}

/// Whether this side may connect to the relay in the address of a newcomer whom it is to dial.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelayWord {
    /// Nothing to ask: they are not dialed yet, or were dialed.
    NoQuestion,
    /// They are not dialed: this relay is not known here, and the dialog asks about it.
    Asks(UnknownRelay),
}

/// A call that this side did not dial, because the relay in the address is not known here: the dialog asks about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub who: Reachable,
    pub relay: UnknownRelay,
}

impl Newcomer {
    /// They say their own name and address. The first name counts: it does not change any more while the person here reads it. A yes was
    /// for the name in the question. If this is another one, the dialog asks again. Their own address takes the place of the one that
    /// the person who brings them gave, which can have a relay of that person in it: whoever comes into the call later gets this one.
    pub fn says(&mut self, name: String, address: Claim) {
        let GoesBy::Hint(hint) = &self.name else {
            return;
        };
        if self.answer == Answer::LetIn && *hint != name {
            self.answer = Answer::Open;
        }
        self.who = address.or(self.who.clone());
        self.name = GoesBy::Own(name);
    }

    /// Who comes into the call, and on which connection, once both sides said yes: this side's person, and theirs with the name.
    #[must_use]
    pub fn comes_in(&self) -> Option<(u64, Person)> {
        match (self.answer, &self.name) {
            (Answer::LetIn, GoesBy::Own(name)) => {
                self.connection.map(|handle| (handle, Person { who: self.who.clone(), name: name.clone() }))
            }
            (Answer::LetIn, GoesBy::Hint(_)) | (Answer::Open | Answer::TurnedDown, _) => None,
        }
    }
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
    /// The address to dial is a list of more addresses than one computer has.
    NoAddress,
}

/// Which question the dialog asks. Its buttons answer this one, also when another came up while
/// the person was about to click.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// Somebody calls on this connection.
    Call(u64),
    /// Somebody in the call brings in the person with this endpoint id. `name` is the one that the question shows.
    Newcomer { id: String, name: String },
    /// This relay is in the address of the person with this endpoint id, whom this side calls or let in, and it is not known here.
    Relay { id: String, relay: UnknownRelay },
}

/// A connection that came in while this side was in no meeting: a caller once it says hello,
/// dropped after [`HELLO_MS`] without one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Knock {
    pub handle: u64,
    pub id: String,
    pub since_ms: u64,
    /// What a newcomer to the call said ([`DirectMsg::Joins`]) before the word of the one who brings them was here.
    pub joins_as: Option<Introduction>,
}

/// What somebody whom a third one brings in says about themselves ([`DirectMsg::Joins`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Introduction {
    pub name: String,
    /// Their ticket, as they say it.
    pub ticket: String,
}

/// What the person said to "Let the others transcribe your voice?".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum VoiceAnswer {
    #[default]
    NotAsked,
    Allowed,
    /// "Not now".
    Refused,
}

/// The transcript of the direct calls before this one: its lines come first in the file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EarlierText {
    #[default]
    NotRead,
    /// It is being read, or was.
    Asked,
}

/// This device's direct calls.
#[derive(Debug, Clone, Default)]
pub struct DirectState {
    /// The direct-call screen shows (Settings > Meetings > "Direct call...").
    pub open: bool,
    /// Which form of this computer's address the screen shows ([`AddressForm`]: the endpoint is bound for it).
    pub form: AddressForm,
    /// The Call field as typed.
    pub call_text: String,
    /// "Copy" was clicked for the address shown.
    pub copied: bool,
    /// The call this side is making.
    pub outgoing: Option<Outgoing>,
    /// The call that waits for a word about its relay.
    pub held: Option<Held>,
    /// The call coming in, prompting.
    pub incoming: Option<Incoming>,
    /// Connections waiting for their hello.
    pub knocks: Vec<Knock>,
    /// In a direct call (the call screen shows it).
    pub in_call: bool,
    /// Whether the others in this call may transcribe this side's voice. A room's answer is kept with the settings, this one ends with the
    /// call.
    pub voice: VoiceAnswer,
    /// Whether this call has asked for the transcript of the ones before.
    pub earlier_text: EarlierText,
    /// The others in the call: their connection and who they are.
    pub people: Vec<(u64, Person)>,
    /// Whom the others in the call want to bring in, and what this side's person said to it.
    pub newcomers: Vec<Newcomer>,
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

    /// Whom the window can show with a name, and that name: those in the call, those on the way into it and the one who calls.
    fn names(&self) -> impl Iterator<Item = (&Reachable, &str)> {
        let inside = self.people.iter().map(|(_, person)| (&person.who, person.name.as_str()));
        let coming = self.newcomers.iter().filter(|n| n.answer != Answer::TurnedDown).map(|n| (&n.who, n.name.name()));
        let calling = self.incoming.iter().map(|call| (&call.who, call.name.as_str()));
        inside.chain(coming).chain(calling)
    }

    /// The name of the person with endpoint id `id` in the call, or of one who is brought into it.
    #[must_use]
    pub fn name_of(&self, id: &str) -> Option<&str> {
        self.names().find(|(who, _)| who.is(id)).map(|(_, name)| name)
    }

    /// The names of all but the person with endpoint id `id`.
    pub fn names_beside<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a str> {
        self.names().filter(move |(who, _)| !who.is(id)).map(|(_, name)| name)
    }

    /// Whether the person with endpoint id `id` is in the call, or was asked about in it.
    fn knows(&self, id: &str) -> bool {
        self.people.iter().any(|(_, person)| person.who.is(id)) || self.newcomers.iter().any(|n| n.who.is(id))
    }

    /// Whether nobody else can come into the call.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.people.len() >= MOST_PEOPLE
    }

    /// Somebody in the call, `by`, brings in `who` and calls them `hint`: the person at this computer is
    /// asked, once for each newcomer.
    pub fn brings(&mut self, by: &Person, who: Reachable, hint: String, way: Way) -> Named {
        let dialable = match way {
            Way::TheyDial => true,
            Way::WeDial => who.address().len() <= MOST_TICKET_CHARS,
        };
        if !dialable {
            return Named::NoAddress;
        }
        if self.knows(who.id()) {
            return Named::Known;
        }
        if self.is_full() || self.newcomers.len() >= MOST_NEWCOMERS {
            return Named::TooMany;
        }
        let (name, by) = (GoesBy::Hint(hint), by.clone());
        self.newcomers.push(Newcomer { who, name, by, way, answer: Answer::Open, connection: None, relay: RelayWord::NoQuestion });
        Named::Asked
    }

    /// The newcomer with endpoint id `id`.
    pub fn newcomer_mut(&mut self, id: &str) -> Option<&mut Newcomer> {
        self.newcomers.iter_mut().find(|n| n.who.is(id))
    }

    /// The newcomer the dialog asks about: the first without an answer.
    #[must_use]
    pub fn asks_about(&self) -> Option<&Newcomer> {
        self.newcomers.iter().find(|n| n.answer == Answer::Open)
    }

    /// The newcomer about whose relay the dialog asks. Once their own connection stands there is nothing to ask: nobody dials them.
    #[must_use]
    pub fn asks_about_relay(&self) -> Option<(&Newcomer, &UnknownRelay)> {
        self.newcomers.iter().filter(|n| n.answer == Answer::LetIn && n.connection.is_none()).find_map(|n| match &n.relay {
            RelayWord::Asks(relay) => Some((n, relay)),
            RelayWord::NoQuestion => None,
        })
    }

    /// Whether connection `handle` belongs to someone in the call.
    #[must_use]
    pub fn in_call_with(&self, handle: u64) -> bool {
        self.people.iter().any(|(h, _)| *h == handle)
    }

    /// The call is over: nobody in it, nobody on the way into it.
    pub fn end_call(&mut self) {
        self.in_call = false;
        self.voice = VoiceAnswer::NotAsked;
        self.earlier_text = EarlierText::NotRead;
        self.people.clear();
        self.newcomers.clear();
    }
}

#[cfg(test)]
#[path = "direct_safety_test.rs"]
mod direct_safety_test;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reachable::reachable_test::{at, ADA, BEN};

    #[test]
    fn the_safety_words_are_256_different_plain_words() {
        let mut seen = std::collections::BTreeSet::new();
        for w in WORDS {
            assert!(!w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase()), "{w}");
            assert!(seen.insert(w), "{w} twice");
        }
    }

    #[test]
    fn the_address_without_ip_addresses_is_the_relays_and_there_is_none_before_it_is_reached() {
        let shown = |form, ticket: &str, relay_ticket: &str| {
            let own = address(form, ticket, relay_ticket, ADA);
            (own.text, own.reach)
        };
        assert_eq!(shown(AddressForm::WithAddresses, "endpointxyz", "endpointrelay"), ("endpointxyz".into(), Reach::Direct));
        assert_eq!(shown(AddressForm::WithoutAddresses, "endpointxyz", "endpointrelay"), ("endpointrelay".into(), Reach::ThroughRelay));
        assert_eq!(shown(AddressForm::WithoutAddresses, "endpointxyz", ""), (String::new(), Reach::RelayAwaited));
        assert_eq!(shown(AddressForm::WithAddresses, "", ""), (ADA.into(), Reach::Direct), "no ticket yet: the id");
    }

    #[test]
    fn a_direct_call_knows_its_people_by_id_and_forgets_them_when_it_ends() {
        let mut state = DirectState::new(Vec::new());
        state.in_call = true;
        let ben = Person { who: at(BEN), name: "Ben".into() };
        state.people.push((7, ben.clone()));
        assert_eq!(state.brings(&ben, at(ADA), "Ada".into(), Way::TheyDial), Named::Asked);
        assert_eq!(state.name_of(&BEN.to_uppercase()), Some("Ben"));
        assert_eq!(state.name_of(ADA), Some("Ada"), "a newcomer's name is known");
        assert!(state.in_call_with(7) && !state.in_call_with(8));
        state.end_call();
        assert!(!state.in_call && state.people.is_empty() && state.newcomers.is_empty());
        assert_eq!(state.name_of(BEN), None);
    }

    #[test]
    fn a_recent_call_goes_first_once_and_the_list_stays_short() {
        let call = |name: &str, address: &str, at: i64| Recent { name: name.into(), mark: Mark::Nothing, address: address.into(), at, outgoing: true };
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
