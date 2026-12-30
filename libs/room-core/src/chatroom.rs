//! A room's end-to-end encrypted chat as this device sees it (`CRYPTO.md`, sections 5 to 8): who
//! is in it (each member's signed record checked: the link's proof, or the admission of a member
//! who has one), the room keys this device holds (its sealed copies opened, their senders and
//! records checked), the messages (signed, sealed, opened in the order the meet Worker numbered
//! them), and what this device sends: its record, a new room key whenever the members changed (the
//! rotation rule), its messages, an admission, its leave.
//!
//! It never touches the network: [`ChatRoom::next_call`] says the next request (one at a time per
//! room) and [`ChatRoom::on_answer`] takes the Worker's answer; the app signs and sends them on an
//! azul Thread. Pure: no azul types; the tests run three devices through an in-memory meet Worker
//! that keeps the rules of the real one (azul-apps `cf-workers/meet/src/handler.js`) and can play a
//! dishonest one.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::json;

use azul_appkit::phrase::{Phrase, Text};

use zeroize::Zeroizing;

use crate::crypto::{self, Identity, Invite, RoomKey};
use crate::delivery::{Delivery, Way};
#[cfg(test)]
use crate::crypto::Plain;
use crate::entry::{Entry, Kind};
use crate::limits::{self, ServiceLimits};
use crate::new_key::{Due, NewKey};
use crate::posting::{MessageRule, NotAccepted, NotSent, NotTaken, OwnRecord, PostEnd, Refusal, RoomLine, Sight, Standing, Tries, Unopened, WayOut};
use crate::strong;

/// How long a request may go unanswered before it is given up (ms).
pub const STUCK_MS: u64 = 20_000;
/// How many messages one sync asks for.
pub const SYNC_LIMIT: u32 = 100;
/// The members a new key is sealed to must have been read this recently (ms).
const FRESH_MEMBERS_MS: u64 = 10_000;
/// The longest name, in characters (the Worker's rule for a knock's name).
pub const MAX_NAME_CHARS: usize = 64;
/// The messages kept listed, the newest.
pub const MAX_LISTED: usize = 2000;
/// Messages and keys that wait (for their key, for their sender's record), at most.
const MAX_WAITING: usize = 500;

/// How far above the highest epoch it has the service lets a new key be.
const MAX_EPOCH_STEP: u64 = 1000;
/// Up-to-date reads a message waits for its key before it counts as written before this device
/// could read it.
const WAIT_READS: u32 = 3;

/// What a room is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomKind {
    /// A meeting: a call (maybe with times), and its chat.
    Meeting,
    /// A chat room: kept between calls (the Worker keeps it longer).
    Chat,
}

impl RoomKind {
    /// The kind the Worker names: `chat`, else a meeting.
    #[must_use]
    pub fn parse(text: Option<&str>) -> RoomKind {
        match text {
            Some("chat") => RoomKind::Chat,
            _ => RoomKind::Meeting,
        }
    }

    /// The Worker's name of the kind.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            RoomKind::Meeting => "meeting",
            RoomKind::Chat => "chat",
        }
    }
}

/// Where this device stands in the room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Membership {
    /// Not in it: only reading who is (a waiting room before "Join now").
    Outside,
    /// Its record goes out next: as a member with the link, or as a knock without it.
    Joining,
    /// Knocking: waiting for a member to let this device in.
    Knocking,
    /// A member.
    Member,
    /// Its leave goes out next.
    Leaving,
    /// Left: nothing more is sent.
    Left,
    /// The room is gone, or refused (it does not match the link, it is not encrypted).
    Closed,
}

/// A member (or a knock) as its signed record says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub device: String,
    /// The X25519 key of a member of version 1 (hex); empty for a member of version 2.
    pub dh: String,
    /// The KEM public bundle of a member of version 2 (base64, 1,665 bytes before the base64);
    /// empty for a member of version 1.
    pub kem: String,
    /// The signature key bundle of a member of version 2 (base64, Ed25519 32 + ML-DSA-87 2,592
    /// bytes before the base64); empty for a member of version 1.
    pub sig_pk: String,
    /// Its name (opened with the link's key; a knock's plain name); empty when it does not open.
    pub name: String,
    pub safety_code: String,
    /// When it made its record (ms, as it signed it).
    pub ts: u64,
    /// The member who let it in, when it knocked.
    pub admitted_by: Option<String>,
}

/// One message of the room, opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomMessage {
    pub id: String,
    /// The Worker's number; `None` while this device's own message is on its way.
    pub seq: Option<u64>,
    pub sender: String,
    /// The sender's name when it wrote.
    pub name: String,
    pub text: String,
    /// When the sender wrote it (ms, its clock).
    pub ts: u64,
    pub mine: bool,
}

/// One record of the room, opened, whatever kind it is (AzChat reads these; AzMeet lists only the messages among them).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomEntry {
    pub id: String,
    /// The Worker's number; `None` for a record that came from a peer, or that is on its way.
    pub seq: Option<u64>,
    pub sender: String,
    pub mine: bool,
    /// What it says; its name is cleaned.
    pub entry: Entry,
}

impl RoomEntry {
    /// The message AzMeet lists for a record of the kind message.
    pub fn to_message(&self) -> RoomMessage {
        RoomMessage {
            id: self.id.clone(),
            seq: self.seq,
            sender: self.sender.clone(),
            name: self.entry.name.clone(),
            text: self.entry.text.clone(),
            ts: self.entry.ts,
            mine: self.mine,
        }
    }
}

/// A room key this device holds.
#[derive(Debug, Clone)]
struct HeldKey {
    key: RoomKey,
    epoch: u64,
    sender: String,
    members: BTreeSet<String>,
}

/// A message written here, until the Worker took it.
#[derive(Debug, Clone)]
struct Outgoing {
    id: String,
    entry: Entry,
}

/// One request to the meet Worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub method: &'static str,
    /// From `/rooms` on: what a signed request signs.
    pub path: String,
    /// After the `?`, or empty.
    pub query: String,
    pub body: Vec<u8>,
    /// Sent with the signed-request headers (`Identity::request_headers`).
    pub signed: bool,
    pub what: CallKind,
}

impl Call {
    fn signed(
        method: &'static str,
        path: String,
        body: &serde_json::Value,
        what: CallKind,
    ) -> Call {
        Call {
            method,
            path,
            query: String::new(),
            body: body.to_string().into_bytes(),
            signed: true,
            what,
        }
    }

    /// The request as it is signed for the meeting server `server`.
    #[must_use]
    pub fn to_sign<'a>(&'a self, server: &'a str, ts: u64) -> crypto::SignedRequest<'a> {
        crypto::SignedRequest { server, method: self.method, path: &self.path, ts, body: &self.body }
    }

    /// The request's address on the meeting server `server`.
    #[must_use]
    pub fn url(&self, server: &str) -> String {
        if self.query.is_empty() {
            format!("{server}{}", self.path)
        } else {
            format!("{server}{}?{}", self.path, self.query)
        }
    }
}

/// What a request is for; its answer goes back with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallKind {
    Join,
    Sync,
    /// A new room key, by its id.
    PostKey(String),
    /// A message, by its id.
    PostMessage(String),
    /// Letting this device in.
    Admit(String),
    Leave,
}

/// One member a new room key is sealed to: the keys of its record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyRecipient {
    pub device: String,
    /// The KEM bundle (base64) of a member of version 2; empty for one of version 1.
    pub kem: String,
    /// The X25519 key (hex) of a member of version 1; empty for one of version 2.
    pub dh: String,
}

/// A new room key whose copies are not sealed yet (CRYPTO-43c). Sealing one copy to a member
/// of suite 3 takes a few milliseconds (P-384 and ML-KEM-1024), so a room of 100 members takes
/// a few hundred. The room makes this job on the caller's thread: it draws the key, takes what
/// it needs of the members, signs the key's record and notes the key as the one in flight. The
/// job holds no reference into the room. [`KeyJob::build`] seals the copies and makes the
/// request, on any thread.
#[derive(Clone)]
pub struct KeyJob {
    room: String,
    key: RoomKey,
    epoch: u64,
    sender: String,
    recipients: Vec<KeyRecipient>,
    invite_secret: Zeroizing<String>,
    v2: bool,
    /// The signature of the key's record, made when the job was.
    sig: String,
    /// What the request is: `POST` of the keys of the room.
    pub path: String,
    pub what: CallKind,
}

impl fmt::Debug for KeyJob {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "KeyJob({} {}, {} members)", self.room, self.key.id(), self.recipients.len())
    }
}

impl KeyJob {
    /// A new room key for `recipients` (sorted by device id, as the room lists its members), in
    /// room `room` at `epoch`, made by the device `me`, which holds the link with `invite_secret`.
    /// `path` is where the request goes. This draws the key and signs the record of the key. It
    /// does not seal a copy: that is [`KeyJob::build`].
    ///
    /// # Errors
    ///
    /// The random source failed.
    pub fn new(
        room: &str,
        me: &Identity,
        invite_secret: &str,
        epoch: u64,
        recipients: Vec<KeyRecipient>,
        path: String,
    ) -> Result<KeyJob, crypto::CryptoError> {
        let key = RoomKey::generate()?;
        let members: Vec<String> = recipients.iter().map(|to| to.device.clone()).collect();
        let v2 = me.is_v2();
        let sig = if v2 {
            me.sign_text(&strong::key_input(room, key.id(), epoch, &members))
        } else {
            me.sign(&crypto::key_input(room, key.id(), epoch, &members))
        };
        let what = CallKind::PostKey(key.id().to_string());
        Ok(KeyJob {
            room: room.to_string(),
            key,
            epoch,
            sender: me.device().to_string(),
            recipients,
            invite_secret: Zeroizing::new(invite_secret.to_string()),
            v2,
            sig,
            path,
            what,
        })
    }

    /// How many members the key is sealed to.
    #[must_use]
    pub fn members(&self) -> usize {
        self.recipients.len()
    }

    /// Seals the key and the invite secret to every member, one copy each, and makes the request.
    /// This is the slow part of a new key: call it off the thread that draws the window.
    ///
    /// # Errors
    ///
    /// The random source failed, or a member's key is not valid.
    pub fn build(&self) -> Result<Call, crypto::CryptoError> {
        let mut envelopes = Vec::with_capacity(self.recipients.len());
        for to in &self.recipients {
            let sealed = if self.v2 {
                crypto::seal_key_v2(&self.room, &self.key, self.epoch, &self.sender, &to.device, &to.kem, &self.invite_secret)
            } else {
                crypto::seal_key(&self.room, &self.key, self.epoch, &self.sender, &to.device, &to.dh, &self.invite_secret)
            }?;
            envelopes.push(json!({ "recipient": to.device, "sealed": sealed }));
        }
        let members: Vec<&str> = self.recipients.iter().map(|to| to.device.as_str()).collect();
        let body = json!({
            "key_id": self.key.id(),
            "epoch": self.epoch,
            "members": members,
            "sig": self.sig,
            "envelopes": envelopes,
        });
        Ok(Call::signed("POST", self.path.clone(), &body, self.what.clone()))
    }
}

/// What a room has to send next: a request that is ready, or a new key that still has to be
/// sealed ([`ChatRoom::next_work`]).
#[derive(Debug)]
pub enum Work {
    Call(Call),
    Key(KeyJob),
}

impl Work {
    /// What the request is for.
    #[must_use]
    pub fn what(&self) -> &CallKind {
        match self {
            Work::Call(call) => &call.what,
            Work::Key(job) => &job.what,
        }
    }
}

/// A room key made here or taken in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEvent {
    pub epoch: u64,
    pub key_id: String,
    /// How many devices hold it.
    pub members: usize,
    pub made_here: bool,
    pub sender: String,
}

/// What an answer changed: for the window, stdout and the files.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Changes {
    /// Something the window shows changed.
    pub shown: bool,
    /// Messages of others that arrived, oldest first.
    pub arrived: Vec<RoomMessage>,
    /// Every record that was opened, of every kind, oldest first (also this device's own, read again from the history).
    pub entries: Vec<RoomEntry>,
    pub joined: Vec<Member>,
    pub left: Vec<Member>,
    pub knocking: Vec<Member>,
    pub keys: Vec<KeyEvent>,
    /// The first read of the room is complete: how many messages it lists.
    pub history: Option<usize>,
    /// This device was let in (it knocked): it holds the link now.
    pub admitted: bool,
    /// Why the room stopped, or why a request failed (a notice).
    pub problem: Option<Text>,
}

impl Changes {
    /// Adds `other` (a later answer's changes) to these (the tests' driver sums a run's).
    #[cfg(test)]
    pub fn absorb(&mut self, other: Changes) {
        self.shown |= other.shown;
        self.arrived.extend(other.arrived);
        self.joined.extend(other.joined);
        self.left.extend(other.left);
        self.knocking.extend(other.knocking);
        self.keys.extend(other.keys);
        self.history = other.history.or(self.history);
        self.admitted |= other.admitted;
        if other.problem.is_some() {
            self.problem = other.problem;
        }
    }
}

// ==== What the Worker answers (`cf-workers/meet/src/handler.js`) ====

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct WireMember {
    pub device: String,
    /// Version 1: the X25519 key (hex).
    #[serde(default)]
    pub dh: String,
    /// Version 2: the KEM bundle (base64).
    #[serde(default)]
    pub kem: String,
    /// Version 2: the signature key bundle (base64).
    #[serde(default)]
    pub sig_pk: String,
    #[serde(default)]
    pub sealed_name: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    pub ts: u64,
    pub sig: String,
    #[serde(default)]
    pub proof: Option<String>,
    #[serde(default)]
    pub admitted_by: Option<String>,
    #[serde(default)]
    pub admission: Option<String>,
    #[serde(default)]
    pub state: String,
}

impl WireMember {
    /// Whether this is a record of version 2 (it carries a KEM bundle).
    fn is_v2(&self) -> bool {
        !self.kem.is_empty()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct WireKey {
    pub seq: u64,
    pub key_id: String,
    pub epoch: u64,
    pub sender: String,
    pub members: Vec<String>,
    pub sig: String,
    pub sealed: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct WireMessage {
    pub seq: u64,
    pub id: String,
    pub sender: String,
    pub key_id: String,
    pub body: String,
    pub sig: String,
}

/// The number a message from a peer carries until the Worker's copy numbers it: none (the
/// Worker numbers from 1).
const UNNUMBERED: u64 = 0;

/// The `sync_every_ms` of a room that the one request for all rooms reads ([`crate::watch`]): it reads itself only when it must, before
/// it makes a key, or when that request's answer could not be read.
pub const WATCHED: u64 = u64::MAX;

/// Kind byte of a chat record between peers (`ARCHITECTURE.md`, "Chat over the peers").
pub const KIND_CHAT: u8 = 8;
/// Version byte of a chat record between peers.
pub const CHAT_VERSION: u8 = 1;
/// The wire version this build speaks (the iroh ALPN `azmeet/5` too), told to the service when
/// a device registers: once every client speaks it the service stops carrying messages, and the
/// chat travels over the peers alone, listed by when each message was written.
pub const WIRE_VERSION: u64 = 5;
/// The wire version of a device of version 2 (the sealed records of `strong.rs`, the iroh ALPN
/// `azmeet/6`). A device of this version says it when it registers. The service counts every
/// version from 5 up as speaking the chat's history lists.
pub const WIRE_VERSION_V2: u64 = 6;
/// What a room's `chat` says when the service no longer carries its messages.
const CHAT_OVER_PEERS: &str = "peers";
/// Kind byte of the list of records a peer holds (`ChatHave`), sent when two peers meet.
pub const KIND_CHAT_HAVE: u8 = 9;
/// The most sealed records a room keeps to hand on (the newest).
const HELD_RECORDS: usize = 500;
/// The most record ids a `ChatHave` lists (the newest).
const HISTORY_IDS: usize = 200;
/// The most records sent to a peer for one `ChatHave`.
const HISTORY_SEND: usize = 100;

/// A message as it travels between the peers: exactly the signed, sealed record the meet Worker
/// gets, with its room and its sender. Checked as a synced message is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatRecord {
    pub room: String,
    pub id: String,
    pub sender: String,
    pub key_id: String,
    pub body: String,
    pub sig: String,
    /// Not signed: the word of the device that hands it over.
    #[serde(default, skip_serializing_if = "Handed::is_new")]
    pub handed: Handed,
}

/// Why a device hands a record over.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Handed {
    /// It was just written, or was new to that device.
    #[default]
    New,
    /// The other device lacks it ([`ChatHave`]). It may be from before that one joined: then nothing is said of it.
    History,
}

impl Handed {
    fn is_new(&self) -> bool {
        match self {
            Handed::New => true,
            Handed::History => false,
        }
    }
}

impl ChatRecord {
    /// The same record, handed over as one from before: nothing is said of it where it does not open.
    fn as_history(mut self) -> ChatRecord {
        self.handed = Handed::History;
        self
    }

    /// The record on the wire: the kind byte, the version byte, the JSON.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = vec![KIND_CHAT, CHAT_VERSION];
        bytes.extend(serde_json::to_vec(self).unwrap_or_default());
        bytes
    }

    /// A record read back; `None` for any other kind, another version, or bad JSON.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<ChatRecord> {
        match bytes {
            [KIND_CHAT, CHAT_VERSION, json @ ..] => serde_json::from_slice(json).ok(),
            _ => None,
        }
    }
}

/// Which records of a room a peer holds, sent when two peers meet: the ids of its newest ones,
/// and the time they start at when it holds more than a list carries (0: it listed them all).
/// The other sends what it holds of the room that is not listed and not older than that.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatHave {
    pub room: String,
    pub ids: Vec<String>,
    pub since_ts: u64,
}

impl ChatHave {
    /// The list on the wire: the kind byte, the version byte, the JSON.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = vec![KIND_CHAT_HAVE, CHAT_VERSION];
        bytes.extend(serde_json::to_vec(self).unwrap_or_default());
        bytes
    }

    /// A list read back; `None` for any other kind, another version, or bad JSON.
    #[must_use]
    pub fn decode(bytes: &[u8]) -> Option<ChatHave> {
        match bytes {
            [KIND_CHAT_HAVE, CHAT_VERSION, json @ ..] => serde_json::from_slice(json).ok(),
            _ => None,
        }
    }
}

/// A room as `POST /rooms`, `GET /rooms/<key>` and `/sync` answer it.
#[derive(Debug, Clone, Deserialize)]
pub struct WireRoom {
    pub room: String,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub invite_key: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub starts_at: Option<String>,
    #[serde(default)]
    pub ends_at: Option<String>,
    /// `"peers"` once the service no longer carries the room's messages.
    #[serde(default)]
    pub chat: Option<String>,
}

#[derive(Debug, Deserialize)]
struct SyncAnswer {
    room: WireRoom,
    /// The numbers the service holds the request bodies and the room to (`limits.rs`).
    #[serde(default)]
    limits: Option<serde_json::Value>,
    /// The versions of the signed message text the service checks (`[2, 3]`); none for a service
    /// from before version 3.
    #[serde(default)]
    message_texts: Vec<u8>,
    /// By which rule the service takes messages (`key_for_members`); none for one from before the rule.
    #[serde(default)]
    message_rule: Option<String>,
    now: u64,
    members_rev: u64,
    #[serde(default)]
    members: Option<Vec<WireMember>>,
    #[serde(default)]
    left: Option<Vec<WireMember>>,
    #[serde(default)]
    keys: Vec<WireKey>,
    #[serde(default)]
    keys_next: u64,
    #[serde(default)]
    epoch: u64,
    #[serde(default)]
    messages: Vec<WireMessage>,
    #[serde(default)]
    next: u64,
    #[serde(default)]
    more: bool,
}

#[derive(Debug, Default, Deserialize)]
struct WireError {
    #[serde(default)]
    error: String,
    #[serde(default)]
    now: Option<u64>,
    /// The number a refusal for size or count names (`body_too_large`, `room_full`).
    #[serde(default)]
    limit: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct JoinAnswer {
    #[serde(default)]
    state: String,
    #[serde(default)]
    members_rev: u64,
}

/// Who asked for a read of the room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// The room itself, after everything it knows.
    Alone,
    /// The one request for all rooms ([`ChatRoom::on_watched`]). It can be older than what the room learned meanwhile.
    Together,
}

/// What a read said about the members.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
enum ListRead {
    Taken,
    /// They are the ones listed here.
    Same,
    /// It is from before what this room knows already.
    Overtaken,
    /// The list was asked for and is not in the answer.
    Missing,
}

/// The name a person without one goes by on the wire: the Worker's word, the same in every
/// language. The window shows it in its own (`ui::person_name`).
pub const GUEST: &str = "Guest";

/// The id a record of `sender` is listed under when another member's record has the id `id` already.
#[must_use]
pub fn other_id(id: &str, sender: &str) -> String {
    let mut own = crypto::sha256_hex(format!("azmeet/v1/listed\n{sender}\n{id}").as_bytes());
    own.truncate(32);
    own
}

/// A name for record `id` of `sender`, as the devices tell each other of it ([`crate::duty`]): a record of somebody else with the same id
/// has another one.
#[must_use]
pub fn record_name(id: &str, sender: &str) -> String {
    crypto::sha256_hex(format!("azmeet/v1/record\n{sender}\n{id}").as_bytes())[..16].to_string()
}

/// The messages the service had for this device since the last look ([`ChatRoom::take_brought`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Brought {
    /// Their names ([`record_name`]), also of those that were here already or that this device cannot open.
    pub names: Vec<String>,
    /// One of them was new here: no connection had brought it.
    pub new: bool,
}

/// `raw` on one line: without control characters, line breaks, marks that turn the direction of a text and letters without a width, its
/// spaces single.
pub(crate) fn one_line(raw: &str) -> String {
    let forbidden = |c: char| {
        matches!(c, '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    let replaced: String = raw.chars().map(|c| if forbidden(c) { ' ' } else { c }).collect();
    replaced.split_whitespace().collect::<Vec<&str>>().join(" ")
}

/// A name as the Worker keeps a knock's: control, zero-width and bidi-override characters out,
/// whitespace runs one space, at most [`MAX_NAME_CHARS`] characters, [`GUEST`] when nothing is
/// left (the Worker's `cleanName`, so its `validName` takes it unchanged).
#[must_use]
pub fn clean_name(raw: &str) -> String {
    let clipped: String = one_line(raw).chars().take(MAX_NAME_CHARS).collect();
    let clipped = clipped.trim();
    if clipped.is_empty() {
        String::from(GUEST)
    } else {
        clipped.to_string()
    }
}

/// One room's chat on this device.
#[derive(Debug)]
pub struct ChatRoom {
    pub room: String,
    pub code: String,
    pub kind: RoomKind,
    /// The meet Worker this room lives on.
    pub server: String,
    /// The meeting's times (seconds since 1970), when it has them.
    pub starts_at: Option<u64>,
    pub ends_at: Option<u64>,
    pub state: Membership,
    /// The newest message read here (the unread count is what came after it).
    pub read_seq: u64,
    invite: Option<Invite>,
    invite_key: Option<String>,
    name: String,
    members: BTreeMap<String, Member>,
    knocks: BTreeMap<String, Member>,
    /// Every device accepted as a member here at some time, current or departed: what a departed
    /// member signed still verifies.
    known: BTreeMap<String, Member>,
    /// Devices accepted with the link's proof at some time (who may have admitted someone).
    linked: BTreeSet<String>,
    /// Devices seen leaving, with the time of the last record of theirs accepted here: an older
    /// record of theirs is refused (CRYPTO.md section 7).
    departed: BTreeMap<String, u64>,
    members_rev: Option<u64>,
    /// The highest number of a list of members read here: a lower one was overtaken on its way.
    newest_rev: u64,
    /// The number of the list of members this device went by last, kept also while the list is read anew.
    taken_rev: u64,
    members_read_at: Option<u64>,
    keys: BTreeMap<String, HeldKey>,
    waiting_keys: Vec<WireKey>,
    max_epoch: u64,
    key_cursor: u64,
    cursor: u64,
    more: bool,
    messages: Vec<RoomMessage>,
    /// Messages waiting for their key, with how many up-to-date reads they waited.
    waiting: Vec<(WireMessage, u32)>,
    seen: BTreeMap<String, String>,
    /// The names of the records that were here ([`record_name`]), and what the service brought since the last look.
    named: BTreeSet<String>,
    brought: Brought,
    /// This device's records whose id another member used at the service: it does not take them, the members get them directly.
    taken: BTreeSet<String>,
    /// The sealed records of the newest messages opened here (this device's own once sealed),
    /// by `(time, id)`: what it can hand a peer that lacks them - it cannot seal another
    /// device's message itself.
    held: BTreeMap<(u64, String), ChatRecord>,
    /// Messages that failed a check (a signature, a sender, a seal).
    unreadable: u32,
    /// Keys that failed one.
    bad_keys: u32,
    /// The epoch of each key a member made for this device too whose copy for it does not open. A message under one is lost here, and this
    /// device makes a new key for everybody, which ends it.
    bad_copies: BTreeMap<String, u64>,
    /// Messages written before this device could read them (no copy of their key for it): for the tests, no window shows it.
    before_join: u32,
    /// Their names ([`record_name`]): several members may hand the same one over, and each time a connection comes up.
    sealed_before: BTreeSet<String>,
    /// The names of the records a member handed over as new that wait for their key.
    on_their_way: BTreeSet<String>,
    outbox: VecDeque<Outgoing>,
    /// This device's records the service did not take, by id, until a connected device has them.
    refused: BTreeMap<String, NotSent>,
    /// The records of the outbox the service refused because the members had changed.
    tries: BTreeMap<String, Tries>,
    /// Records of the outbox that may be in the service's log already: posted without an answer, or written in an earlier run. The
    /// service is asked with the same id before anybody gets another copy: one sealed now would open for whoever joined meanwhile.
    maybe_there: BTreeSet<String>,
    /// The service said that the members are others than this device knows: they are read before anything is posted.
    list_changed: bool,
    /// The devices the service lists as members and this app does not accept, by device.
    not_accepted: BTreeMap<String, Refusal>,
    own_record: OwnRecord,
    /// Who made no key for this device, with the number of the last such message ([`OwnRecord::LeftOut`]).
    left_out_by: BTreeMap<String, u64>,
    /// The number of the last message of each member that this device could read.
    readable_up_to: BTreeMap<String, u64>,
    message_rule: MessageRule,
    /// Up to which number the log was read when this device first saw itself among the members: what stands after it was written
    /// for this device too.
    member_since: Option<u64>,
    /// Whether the service no longer carries this room's messages: the peers alone do (nothing
    /// goes into the outbox any more).
    peers_only: bool,
    /// Messages written here not handed to the peers yet: sealed for them as soon as a key for
    /// the current members is held ([`ChatRoom::peer_records`]). Once the peers alone carry the
    /// chat, a message waiting here is what makes this device ask for that key.
    peer_out: VecDeque<Outgoing>,
    /// The record each of this device's messages left as the first time it left (the service
    /// took it, or a peer got it), by id, while the outbox or `peer_out` still holds it: both
    /// get that one record, readable by the members of that moment. Sealed again when handed on
    /// later, a message would open for whoever was let in meanwhile.
    sealed: BTreeMap<String, ChatRecord>,
    /// Which members have the records of the outbox: the service gets only what somebody lacks.
    delivery: Delivery,
    /// Up to which number of the service this device has the messages on its own disk ([`ChatRoom::mark_stored`]).
    stored_seq: u64,
    /// The next read is the room's own, whatever the one request for all rooms says.
    read_alone: bool,
    /// The record of the message post in flight: kept in `sealed` once the service takes it, and when no answer comes (it may
    /// have taken it). A refused one is sealed again for its retry, for the members as listed then.
    posting: Option<ChatRecord>,
    /// The newest time of an unnumbered message read here: a peer's record is unread until the
    /// chat is read, as a numbered one is until `read_seq`.
    read_ts: u64,
    admit_queue: VecDeque<String>,
    /// Whether a new key is to be made although there is one for the members of now.
    new_key: NewKey,
    /// The keys made or held here that the service has no record of: no message goes under them any more.
    not_kept: BTreeSet<String>,
    /// The highest epoch of a key the service named with its last answer.
    service_epoch: u64,
    /// Register again: with the link's proof (a knock that got the link), or a new name.
    rejoin: bool,
    pending_key: Option<HeldKey>,
    in_flight: Option<(CallKind, u64)>,
    last_sync: Option<u64>,
    synced_once: bool,
    retry_at: u64,
    failures: u32,
    clock_offset: i64,
    /// This device's clock when the room was last given the time (ms); none before that.
    device_now: Option<u64>,
    /// The date that the last record got here that was dated ahead of time ([`ChatRoom::date_of`]).
    last_arrival: u64,
    last_record_ts: u64,
    /// The sizes the service holds a request to; the defaults until its answer lists its own.
    limits: ServiceLimits,
    /// Whether the service lists version 3 of the signed message text (`message_texts` in its
    /// sync answer): then a message is signed over the SHA-384 text (CRYPTO-D1-7). Until it does,
    /// a message is signed over the text of version 2, which every service reads.
    message_v3: bool,
    /// A notice for a request this device did not send because the service would refuse it (too
    /// many members, a body past its limit): shown with the next answer.
    pending_problem: Option<Text>,
    /// Whether no room key can be made: the room has more members than the service allows, or a
    /// key for them would not fit its limit.
    key_blocked: bool,
}

impl ChatRoom {
    /// Room `room` (its `code`) on the meet Worker `server`, with the link's `invite` (`None`:
    /// joined with the code, a knock), this device showing `name`. Nothing is sent until the
    /// first [`ChatRoom::next_call`].
    #[must_use]
    pub fn new(
        server: &str,
        room: &str,
        code: &str,
        kind: RoomKind,
        invite: Option<Invite>,
        name: &str,
    ) -> ChatRoom {
        ChatRoom {
            room: room.to_string(),
            code: code.to_string(),
            kind,
            server: server.to_string(),
            starts_at: None,
            ends_at: None,
            state: Membership::Outside,
            read_seq: 0,
            invite,
            invite_key: None,
            name: clean_name(name),
            members: BTreeMap::new(),
            knocks: BTreeMap::new(),
            known: BTreeMap::new(),
            linked: BTreeSet::new(),
            departed: BTreeMap::new(),
            members_rev: None,
            newest_rev: 0,
            taken_rev: 0,
            members_read_at: None,
            keys: BTreeMap::new(),
            waiting_keys: Vec::new(),
            max_epoch: 0,
            key_cursor: 0,
            cursor: 0,
            more: false,
            messages: Vec::new(),
            waiting: Vec::new(),
            seen: BTreeMap::new(),
            named: BTreeSet::new(),
            brought: Brought::default(),
            taken: BTreeSet::new(),
            held: BTreeMap::new(),
            unreadable: 0,
            bad_keys: 0,
            bad_copies: BTreeMap::new(),
            before_join: 0,
            sealed_before: BTreeSet::new(),
            on_their_way: BTreeSet::new(),
            outbox: VecDeque::new(),
            peers_only: false,
            peer_out: VecDeque::new(),
            refused: BTreeMap::new(),
            tries: BTreeMap::new(),
            maybe_there: BTreeSet::new(),
            list_changed: false,
            not_accepted: BTreeMap::new(),
            own_record: OwnRecord::Fine,
            left_out_by: BTreeMap::new(),
            readable_up_to: BTreeMap::new(),
            message_rule: MessageRule::AnyKey,
            member_since: None,
            sealed: BTreeMap::new(),
            posting: None,
            delivery: Delivery::default(),
            stored_seq: 0,
            read_alone: false,
            read_ts: 0,
            admit_queue: VecDeque::new(),
            new_key: NewKey::NotAsked,
            not_kept: BTreeSet::new(),
            service_epoch: 0,
            rejoin: false,
            pending_key: None,
            in_flight: None,
            last_sync: None,
            synced_once: false,
            retry_at: 0,
            failures: 0,
            clock_offset: 0,
            device_now: None,
            last_arrival: 0,
            last_record_ts: 0,
            limits: ServiceLimits::default(),
            message_v3: false,
            pending_problem: None,
            key_blocked: false,
        }
    }

    /// A room as the scenario files and the pictures show one (`e2e_ops`): `members` are (device,
    /// name) pairs of whom `me` is one, `lines` are (index of the member who wrote it, text), the last
    /// `unread` messages of the others are unread. It holds no key and asks no server (its `retry_at`
    /// never comes), so nothing leaves the device: a way to look at the window, not a room.
    #[must_use]
    pub fn sample(
        room: &str,
        code: &str,
        kind: RoomKind,
        me: &str,
        members: &[(&str, &str)],
        lines: &[(usize, &str)],
        unread: usize,
    ) -> ChatRoom {
        let my_name = members.iter().find(|(device, _)| *device == me).map_or("Me", |(_, name)| name);
        let mut chat = ChatRoom::new("", room, code, kind, None, my_name);
        chat.state = Membership::Member;
        chat.retry_at = u64::MAX;
        for (i, (device, name)) in members.iter().enumerate() {
            let group = |n: usize| format!("{:05}", (5_881 + 1_111 * i + 7_919 * n) % 100_000);
            chat.members.insert(
                (*device).to_string(),
                Member {
                    device: (*device).to_string(),
                    dh: String::new(),
                    kem: String::new(),
                    sig_pk: String::new(),
                    name: (*name).to_string(),
                    safety_code: format!("{} {} {} {}", group(0), group(1), group(2), group(3)),
                    ts: 0,
                    admitted_by: None,
                },
            );
        }
        let start_ms = 1_700_000_000_000_u64;
        for (n, (who, text)) in lines.iter().enumerate() {
            let Some((device, name)) = members.get(*who) else {
                continue;
            };
            chat.messages.push(RoomMessage {
                id: format!("sample-{n}"),
                seq: Some(n as u64 + 1),
                sender: (*device).to_string(),
                name: (*name).to_string(),
                text: (*text).to_string(),
                ts: start_ms + n as u64 * 60_000,
                mine: *device == me,
            });
        }
        // everything is read but the last `unread` messages of the others
        let mut read_seq = chat.messages.last().and_then(|m| m.seq).unwrap_or(0);
        let mut left = unread;
        for m in chat.messages.iter().rev() {
            if left == 0 {
                break;
            }
            if !m.mine {
                left -= 1;
                read_seq = m.seq.unwrap_or(0).saturating_sub(1);
            }
        }
        chat.read_seq = read_seq;
        chat
    }

    // ---- what the window reads ----

    /// Whether the service no longer carries this room's messages: they travel over the peers (what
    /// the tests read; the room's own code reads the field).
    #[cfg(test)]
    #[must_use]
    pub fn peers_only(&self) -> bool {
        self.peers_only
    }

    /// Whether `message` is this device's and still on its way: not confirmed by every member and not on the service (which carries it
    /// for a member who is not connected); once the peers alone carry messages: not handed to the peers (sealed for them once a key for the members is held).
    #[must_use]
    pub fn is_sending(&self, message: &RoomMessage) -> bool {
        message.mine && self.on_its_way().iter().any(|o| o.id == message.id)
    }

    /// Whether this device's record `id` (a message, an edit, a reaction, ...) has not left it yet. One the service refused (it is too
    /// large) waits until a connected device has it, and what waited when the room was closed never left.
    #[must_use]
    pub fn is_waiting(&self, id: &str) -> bool {
        match self.standing(id) {
            Standing::Sent => false,
            Standing::OnItsWay | Standing::NotSent(_) => true,
        }
    }

    /// Where this device's record `id` stands.
    pub fn standing(&self, id: &str) -> Standing {
        if let Some(why) = self.refused.get(id) {
            return Standing::NotSent(*why);
        }
        if !self.on_its_way().iter().any(|o| o.id == id) {
            return Standing::Sent;
        }
        match self.tries.get(id).filter(|t| t.is_over()) {
            Some(over) => Standing::NotSent(over.why().stands()),
            None => Standing::OnItsWay,
        }
    }

    /// What the window says over the message field, each with its way out: what was not sent, this device's record that the others do
    /// not accept, records that cannot be read.
    #[must_use]
    pub fn lines(&self) -> Vec<RoomLine> {
        let mut lines = Vec::new();
        for why in NotTaken::ALL {
            let stuck = self.tries.values().filter(|t| t.is_over() && t.why() == why).count();
            if stuck > 0 {
                lines.push(RoomLine { text: why.text(stuck), way_out: Some(WayOut::SendAgain) });
            }
        }
        let own = match self.own_record {
            OwnRecord::Fine => None,
            OwnRecord::NotAccepted(_) => Some(Text::key("azmeet-own-record-refused")),
            OwnRecord::NotListed => Some(Text::key("azmeet-own-record-missing")),
            // one member's word, which nobody can check: it is said whose
            OwnRecord::LeftOut => {
                let names: Vec<String> = self.left_out_by.keys().map(|device| self.shown_name(device)).collect();
                Some(Phrase::new("azmeet-left-out-by").arg("names", names.join(", ")).into())
            }
        };
        lines.extend(own.map(|text| RoomLine { text, way_out: Some(WayOut::RegisterAgain) }));
        lines.extend(self.unopened().texts().into_iter().map(|text| RoomLine { text, way_out: None }));
        lines
    }

    /// The person takes `way` out ([`ChatRoom::lines`]).
    pub fn take(&mut self, way: WayOut) {
        match way {
            WayOut::SendAgain => self.tries.retain(|_, t| !t.is_over()),
            WayOut::RegisterAgain => self.register_again(),
        }
    }

    /// The devices the service lists as members and this app does not accept: they get no key.
    pub fn not_accepted(&self) -> impl Iterator<Item = &Refusal> {
        self.not_accepted.values()
    }

    /// The name of `device` with the beginning of its id: anybody can take the name of somebody else.
    fn shown_name(&self, device: &str) -> String {
        let id: String = device.chars().take(8).collect();
        match self.known.get(device) {
            Some(member) if !member.name.is_empty() => format!("{} ({id})", member.name),
            Some(_) | None => id,
        }
    }

    /// How this device's own record stands with the others.
    pub fn own_record(&self) -> OwnRecord {
        self.own_record
    }

    /// Registers this device again with a new record: the way out when the others do not accept it.
    fn register_again(&mut self) {
        self.own_record = OwnRecord::Fine;
        self.left_out_by.clear();
        self.member_since = None;
        self.rejoin = true;
        self.retry_at = 0;
    }

    /// The records here that this device cannot read, as far as there is something to tell.
    #[must_use]
    pub fn unopened(&self) -> Unopened {
        // Only what a member handed over as new, from a sender that is known: one of the log, or of a member's history, may be from
        // before this device joined, and then not even its being there is told. One read is no wait: the key may come right after.
        let names: BTreeSet<String> = self
            .waiting
            .iter()
            .filter(|(m, waited)| *waited > 0 && m.seq == UNNUMBERED)
            .map(|(m, _)| record_name(&m.id, &m.sender))
            .filter(|name| self.on_their_way.contains(name) && self.named.contains(name))
            .collect();
        Unopened { on_their_way: u32::try_from(names.len()).unwrap_or(u32::MAX), damaged: self.unreadable }
    }

    /// Whether the room's messages were read from the service since this device entered it.
    #[must_use]
    pub fn was_read(&self) -> bool {
        self.synced_once
    }

    /// This device's messages that have not left it yet, in the queue that carries them now: the
    /// outbox while the service carries messages, else the one for the peers. What waits here,
    /// not sealed yet, needs a key for the members as listed now.
    fn on_its_way(&self) -> &VecDeque<Outgoing> {
        if self.peers_only {
            &self.peer_out
        } else {
            &self.outbox
        }
    }

    /// The room's link: with its invite secret in the fragment when this device holds it.
    #[must_use]
    pub fn link(&self, prefix: &str) -> String {
        match &self.invite {
            Some(invite) => format!("{prefix}{}#{}", self.room, invite.secret()),
            None => format!("{prefix}{}", self.room),
        }
    }

    #[must_use]
    pub fn invite(&self) -> Option<&Invite> {
        self.invite.as_ref()
    }

    /// The members, by device id.
    pub fn members(&self) -> impl Iterator<Item = &Member> {
        self.members.values()
    }

    /// Sets the times of a [`ChatRoom::sample`] room's messages, oldest first (ms since 1970).
    pub fn sample_times(&mut self, times: impl IntoIterator<Item = u64>) {
        for (message, ts) in self.messages.iter_mut().zip(times) {
            message.ts = ts;
        }
    }

    /// A device that asks to join a [`ChatRoom::sample`] room: a way to look at the window, no knock. With no `name` it is gone.
    pub fn sample_knock(&mut self, device: &str, name: &str) {
        if name.is_empty() {
            self.knocks.remove(device);
            return;
        }
        self.knocks.insert(
            device.to_string(),
            Member {
                device: device.to_string(),
                dh: String::new(),
                kem: String::new(),
                sig_pk: String::new(),
                name: name.to_string(),
                safety_code: String::from("31415 92653 58979 32384"),
                ts: 0,
                admitted_by: None,
            },
        );
    }

    /// The devices knocking, by device id.
    pub fn knocks(&self) -> impl Iterator<Item = &Member> {
        self.knocks.values()
    }

    #[must_use]
    pub fn member(&self, device: &str) -> Option<&Member> {
        self.members.get(device)
    }

    /// The messages, oldest first (this device's own on their way last).
    #[must_use]
    pub fn messages(&self) -> &[RoomMessage] {
        &self.messages
    }

    /// Messages of others after the last one read.
    #[must_use]
    pub fn unread(&self) -> usize {
        self.messages
            .iter()
            .filter(|m| !m.mine && m.seq.map_or(m.ts > self.read_ts, |s| s > self.read_seq))
            .count()
    }

    /// Everything listed is read. True when that changed the count.
    pub fn mark_read(&mut self) -> bool {
        let top = self
            .messages
            .iter()
            .filter_map(|m| m.seq)
            .max()
            .unwrap_or(0);
        let newest_unnumbered = self
            .messages
            .iter()
            .filter(|m| m.seq.is_none())
            .map(|m| m.ts)
            .max()
            .unwrap_or(0);
        let mut changed = false;
        if top > self.read_seq {
            self.read_seq = top;
            changed = true;
        }
        if newest_unnumbered > self.read_ts {
            self.read_ts = newest_unnumbered;
            changed = true;
        }
        changed
    }

    /// Messages and keys that failed a check.
    #[must_use]
    pub fn unreadable(&self) -> u32 {
        self.unreadable + self.bad_keys
    }

    /// Messages written before this device could read them. No window shows it: that they are there is nothing to tell.
    #[cfg(test)]
    #[must_use]
    pub fn before_join(&self) -> u32 {
        self.before_join
    }

    /// The key this device sends with now: (epoch, id, how many hold it).
    #[must_use]
    pub fn current_key(&self, me: &str) -> Option<(u64, &str, usize)> {
        self.usable_key(me)
            .map(|k| (k.epoch, k.key.id(), k.members.len()))
    }

    /// The departures this device saw (kept in its files: a replayed record stays refused).
    #[must_use]
    pub fn departed(&self) -> &BTreeMap<String, u64> {
        &self.departed
    }

    /// Departures seen in an earlier run.
    pub fn restore_departed(&mut self, departed: BTreeMap<String, u64>) {
        for (device, ts) in departed {
            let seen = self.departed.entry(device).or_insert(0);
            *seen = (*seen).max(ts);
        }
    }

    /// This device's estimate of the Worker's clock (ms), from its last answer.
    #[must_use]
    pub fn server_now(&self, now_ms: u64) -> u64 {
        (now_ms as i64).saturating_add(self.clock_offset).max(0) as u64
    }

    /// The date of a record whose writer dated it `written`: that one, unless it is still to come. Then the record is dated when it
    /// arrived here, each one after the one before it, so that several keep their order.
    ///
    /// "Now" is the later one of this device's clock and the service's: a service that names a wrong time does not date messages back.
    fn date_of(&mut self, written: u64) -> u64 {
        let Some(here) = self.device_now else {
            return written;
        };
        let now = here.max(self.server_now(here));
        match crate::limits::dated(written, now) {
            crate::limits::Dated::Honest => written,
            crate::limits::Dated::StillToCome => {
                self.last_arrival = now.max(self.last_arrival.saturating_add(1));
                self.last_arrival
            }
        }
    }

    /// The member whose device signed this iroh announcement, when one did.
    #[must_use]
    pub fn verify_peer(
        &self,
        node_id: &str,
        ticket: &str,
        device: Option<&str>,
        sig: Option<&str>,
    ) -> Option<&Member> {
        let (device, sig) = (device?, sig?);
        let member = self.members.get(device)?;
        // A member of version 2 signs with its signature set; one of version 1, bare.
        crypto::verify_member(device, &member.sig_pk, sig, &self.announcement(node_id, ticket).text()).then_some(member)
    }

    /// The announcement of an endpoint in this room, on its service.
    #[must_use]
    pub fn announcement<'a>(&'a self, node_id: &'a str, ticket: &'a str) -> crypto::Announcement<'a> {
        crypto::Announcement { server: &self.server, room: &self.room, node_id, ticket }
    }

    // ---- what the user does ----

    /// The messages an earlier visit kept in this device's files (`chat.jsonl`): listed in their
    /// places (one from before the numbers first), and a copy the Worker still has is not listed
    /// a second time. How many were new here.
    pub fn restore(&mut self, earlier: Vec<RoomMessage>) -> usize {
        let mut added = 0;
        for mut message in earlier {
            if self.seen.contains_key(&message.id) {
                continue;
            }
            self.seen.insert(message.id.clone(), message.sender.clone());
            self.named.insert(record_name(&message.id, &message.sender));
            if message.seq.is_none() {
                message.seq = Some(0);
            }
            self.insert_listed(message);
            added += 1;
        }
        added
    }

    /// Join: as a member with the link, or a knock without it.
    pub fn join(&mut self) {
        if matches!(self.state, Membership::Outside | Membership::Left) {
            self.state = Membership::Joining;
            self.retry_at = 0;
        }
    }

    /// Leave the room: the next request is the leave; what waited to be sent is dropped.
    pub fn leave(&mut self) {
        if matches!(
            self.state,
            Membership::Member | Membership::Knocking | Membership::Joining
        ) {
            self.state = Membership::Leaving;
            self.outbox.clear();
            self.tries.clear();
            self.maybe_there.clear();
            self.peer_out.clear();
            self.sealed.clear();
            self.retry_at = 0;
            self.failures = 0;
        }
    }

    /// Let the knocking device `device` in.
    pub fn admit(&mut self, device: &str) {
        if self.knocks.contains_key(device) && !self.admit_queue.iter().any(|d| d == device) {
            self.admit_queue.push_back(device.to_string());
        }
    }

    /// This device shows `name` from now on (its record goes out again).
    pub fn set_name(&mut self, name: &str) {
        let name = clean_name(name);
        if name != self.name {
            self.name = name;
            if self.state == Membership::Member {
                self.rejoin = true;
            }
        }
    }

    /// Writes `text`: listed at once (on its way), sent when a key for the current members is held.
    /// `None` for an empty message, or outside the room.
    pub fn send(&mut self, me: &Identity, text: &str, now_ms: u64) -> Option<RoomMessage> {
        let text = crate::chat::clean_text(text, crate::chat::MAX_CHAT_BYTES)?;
        self.send_entry(me, Entry::message(&text, None, 0), now_ms)
            .map(|e| e.to_message())
    }

    /// Writes `entry` (a message, an edit, a reaction, ...) as [`send`](Self::send) writes a text: held to the limits of
    /// [`Entry::limited`], dated by the room's clock, listed at once when it is a message, sent when a key for the
    /// current members is held. `None` for an empty one, or outside the room.
    pub fn send_entry(&mut self, me: &Identity, entry: Entry, now_ms: u64) -> Option<RoomEntry> {
        let mut entry = entry.limited()?;
        if !matches!(self.state, Membership::Member | Membership::Joining) {
            return None;
        }
        let id = crypto::new_message_id().ok()?;
        entry.ts = self.server_now(now_ms);
        entry.name = self.name.clone();
        let listed = RoomEntry {
            id: id.clone(),
            seq: None,
            sender: me.device().to_string(),
            mine: true,
            entry: entry.clone(),
        };
        self.seen.insert(id.clone(), me.device().to_string());
        self.named.insert(record_name(&id, me.device()));
        if entry.kind == Kind::Msg {
            self.messages.push(listed.to_message());
            self.trim_listed();
        }
        // Waiting for a peer to be online: the oldest go past MAX_WAITING (the service has them
        // while it carries messages; a peer that comes online gets the rest).
        if self.peer_out.len() >= MAX_WAITING {
            if let Some(oldest) = self.peer_out.pop_front() {
                self.release_sealed(&oldest.id);
            }
        }
        self.peer_out.push_back(Outgoing {
            id: id.clone(),
            entry: entry.clone(),
        });
        if !self.peers_only {
            self.outbox.push_back(Outgoing { id, entry });
        }
        Some(listed)
    }

    /// Puts a record an earlier visit wrote and could not send back on its way, under the id it has (a member that has it
    /// already does not list it twice). The service may have it: it is asked first. `false` outside the room, for one that waits
    /// already, and for an empty one.
    pub fn requeue(&mut self, id: &str, entry: Entry) -> bool {
        if !matches!(self.state, Membership::Member | Membership::Joining)
            || self.outbox.iter().chain(self.peer_out.iter()).any(|o| o.id == id)
        {
            return false;
        }
        let Some(entry) = entry.limited() else {
            return false;
        };
        self.seen.entry(id.to_string()).or_default();
        if self.peer_out.len() >= MAX_WAITING {
            if let Some(oldest) = self.peer_out.pop_front() {
                self.release_sealed(&oldest.id);
            }
        }
        self.peer_out.push_back(Outgoing {
            id: id.to_string(),
            entry: entry.clone(),
        });
        if !self.peers_only {
            self.maybe_there.insert(id.to_string());
            self.outbox.push_back(Outgoing {
                id: id.to_string(),
                entry,
            });
        }
        true
    }

    /// This device's messages for the peers, each once: the record the service got for one it
    /// took already, else sealed now, as soon as a key for the current members is held (while
    /// the service carries messages it gets them too, from the outbox). One the service may have
    /// waits for its word.
    pub fn peer_records(&mut self, me: &Identity) -> Vec<ChatRecord> {
        // Somebody may have been removed: nothing goes out until the list is read.
        if self.list_changed {
            return Vec::new();
        }
        let has_key = self.usable_key(me.device()).is_some();
        let mut records = Vec::new();
        let mut unsealed = VecDeque::new();
        for out in std::mem::take(&mut self.peer_out) {
            if (!has_key || self.maybe_there.contains(&out.id)) && !self.sealed.contains_key(&out.id) {
                unsealed.push_back(out);
                continue;
            }
            // One that cannot be sealed is not handed out; the Worker still gets it.
            if let Some(record) = self.record_of(me, &out) {
                if !self.delivery.is_told() {
                    self.refused.remove(&out.id);
                }
                self.hold(out.entry.ts, record.clone());
                // Kept while the outbox holds it: the service gets this same record.
                self.sealed.insert(out.id.clone(), record.clone());
                records.push(record);
            }
            self.release_sealed(&out.id);
        }
        self.peer_out = unsealed;
        records
    }

    /// The record `out` leaves this device as: the one it already left as (to the service or to
    /// the peers), else sealed now for the members as listed now. `None` while no key for them
    /// is held.
    fn record_of(&self, me: &Identity, out: &Outgoing) -> Option<ChatRecord> {
        if let Some(record) = self.sealed.get(&out.id) {
            return Some(record.clone());
        }
        let key = self.usable_key(me.device())?;
        self.seal_record(me, &key.key, out)
    }

    /// Forgets the record of message `id` once neither the outbox nor `peer_out` holds it.
    fn release_sealed(&mut self, id: &str) {
        let waits = |queue: &VecDeque<Outgoing>| queue.iter().any(|o| o.id == id);
        if !waits(&self.outbox) && !waits(&self.peer_out) {
            self.sealed.remove(id);
        }
    }

    /// A record from a peer, through the checks a synced message goes through: listed (unnumbered
    /// until the Worker's copy numbers it), waiting for its key, or counted unreadable. With
    /// whether it was new here (a peer passes on only what was new to it). `now_ms` is this device's clock.
    pub fn take_record_at(&mut self, me: &Identity, record: ChatRecord, now_ms: u64) -> (Changes, bool) {
        self.device_now = Some(now_ms);
        self.take_record(me, record)
    }

    fn take_record(&mut self, me: &Identity, record: ChatRecord) -> (Changes, bool) {
        let mut changes = Changes::default();
        if record.room != self.room || self.knows(&record.id, &record.sender, &record.key_id) {
            return (changes, false);
        }
        let before = self.unopened();
        let (id, sender, key_id, handed) = (record.id.clone(), record.sender.clone(), record.key_id.clone(), record.handed);
        let message = WireMessage {
            seq: UNNUMBERED,
            id: record.id,
            sender: record.sender,
            key_id: record.key_id,
            body: record.body,
            sig: record.sig,
        };
        let new = match self.take_message(me, message, &mut changes, 0) {
            Sight::Readable | Sight::OnItsWay => self.knows(&id, &sender, &key_id),
            Sight::ForOthers | Sight::Damaged => false,
        };
        if new && handed == Handed::New && self.holds(&id, &sender) {
            // Just written, and for this device too.
            self.is_let_in_by(&sender, &mut changes);
        }
        if new && handed == Handed::New && !self.holds(&id, &sender) {
            self.on_their_way.insert(record_name(&id, &sender));
        }
        changes.shown |= before != self.unopened();
        (changes, new)
    }

    /// The id a record of `sender` is listed under: its own, or one made of both when another member's record has it already. A member
    /// who copies the id of somebody's message does not hide that message.
    fn listed_id(&self, id: &str, sender: &str) -> String {
        match self.seen.get(id) {
            Some(other) if !other.is_empty() && other != sender => {
                other_id(id, sender)
            }
            _ => id.to_string(),
        }
    }

    /// Whether record `id` of `sender` is here: opened, or waiting for its key `key_id`. One that waits for another key does not
    /// count: the same message may come again, sealed for the members of the moment the service took it.
    fn knows(&self, id: &str, sender: &str, key_id: &str) -> bool {
        self.holds(id, sender) || self.waiting.iter().any(|(m, _)| m.id == id && m.sender == sender && m.key_id == key_id)
    }

    /// Which records of the room this device holds, for a peer it meets.
    #[must_use]
    pub fn have(&self) -> ChatHave {
        let newest: Vec<&(u64, String)> = self.held.keys().rev().take(HISTORY_IDS).collect();
        let since_ts = if self.held.len() > HISTORY_IDS {
            newest.last().map_or(0, |(ts, _)| *ts)
        } else {
            0
        };
        ChatHave {
            room: self.room.clone(),
            ids: newest.iter().map(|(_, id)| id.clone()).collect(),
            since_ts,
        }
    }

    /// The records a peer that holds `have` lacks, newest first, at most [`HISTORY_SEND`].
    #[must_use]
    pub fn missing_for(&self, have: &ChatHave) -> Vec<ChatRecord> {
        if have.room != self.room {
            return Vec::new();
        }
        let theirs: BTreeSet<&str> = have.ids.iter().map(String::as_str).collect();
        self.held
            .iter()
            .rev()
            .filter(|((ts, id), _)| *ts >= have.since_ts && !theirs.contains(id.as_str()))
            .take(HISTORY_SEND)
            .map(|(_, record)| record.clone().as_history())
            .collect()
    }

    /// Keeps `record`, written at `ts`, to hand on; the oldest go past [`HELD_RECORDS`].
    fn hold(&mut self, ts: u64, record: ChatRecord) {
        self.held.insert((ts, record.id.clone()), record);
        while self.held.len() > HELD_RECORDS {
            self.held.pop_first();
        }
    }

    // ---- who has a record ----

    /// The members that are connected now. An app that says so hands its records out itself ([`ChatRoom::peer_records`]) and passes on
    /// what comes back ([`ChatRoom::confirm`]): the service then gets a record only for a member who is not connected or does not
    /// confirm it in time. An app that never says it posts every record.
    pub fn set_linked(&mut self, devices: BTreeSet<String>) {
        self.delivery.set_linked(devices);
    }

    /// Member `device` has these records (its [`ChatGot`], or its list when it connected). True when one of them has arrived everywhere.
    pub fn confirm(&mut self, me: &Identity, device: &str, ids: &[String]) -> bool {
        self.delivery.got(device, ids);
        for id in ids.iter().filter(|_| device != me.device() && self.members.contains_key(device)) {
            self.refused.remove(id);
        }
        self.settle_delivered(me, None).0
    }

    /// The app has written everything it was given of this room to its disk. The service deletes a message once every member's device has
    /// said so ([`ChatRoom::stored`]): an app that keeps nothing must never call this.
    pub fn mark_stored(&mut self) {
        self.mark_stored_to(self.given());
    }

    /// Up to which number of the service the app was given the messages: what a file written from [`ChatRoom::messages`] now holds. An
    /// app that writes on another thread keeps the number and says it when the file is there ([`ChatRoom::mark_stored_to`]).
    #[must_use]
    pub fn given(&self) -> u64 {
        // A record that waits for its key was not given to the app yet.
        let waits = self.waiting.iter().map(|(m, _)| m.seq).filter(|seq| *seq != UNNUMBERED).min();
        waits.map_or(self.cursor, |seq| self.cursor.min(seq.saturating_sub(1)))
    }

    /// The messages up to `seq` are on the app's disk ([`ChatRoom::given`]).
    pub fn mark_stored_to(&mut self, seq: u64) {
        self.stored_seq = self.stored_seq.max(seq.min(self.cursor));
    }

    /// Up to which number of the service this device has the messages on its own disk.
    #[must_use]
    pub fn stored(&self) -> u64 {
        self.stored_seq
    }

    /// Whether the record of this name ([`record_name`]) was here: opened, waiting for its key, or not to be opened by this device.
    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        self.named.contains(name)
    }

    /// The messages the service had for this device since the last call, whichever request brought them.
    pub fn take_brought(&mut self) -> Brought {
        std::mem::take(&mut self.brought)
    }

    /// Whether record `id` of member `sender` was opened here: then it can be confirmed to its author.
    #[must_use]
    pub fn holds(&self, id: &str, sender: &str) -> bool {
        self.seen.contains_key(&self.listed_id(id, sender))
    }

    /// Takes the records every member has out of the outbox (true: there were some), and finds the oldest one the service must keep.
    fn settle_delivered(&mut self, me: &Identity, now_ms: Option<u64>) -> (bool, Option<usize>) {
        let mut arrived = Vec::new();
        let mut for_the_service = None;
        for (at, out) in self.outbox.iter().enumerate() {
            let travels = self.sealed.get(&out.id).map_or(0, |record| crate::limits::travel_secs(record.body.len()) * 1000);
            let handed_out = (!self.peer_out.iter().any(|o| o.id == out.id)).then_some(travels);
            let others = self.members.keys().map(String::as_str).filter(|device| *device != me.device());
            // One the service may have goes there first, whoever is connected.
            let ask_first = self.maybe_there.contains(&out.id) && !self.sealed.contains_key(&out.id);
            let way = if ask_first { Way::Service } else { self.delivery.way(&out.id, others, handed_out, now_ms) };
            // "Every member has it" is said of the members this device knows.
            let way = match way {
                // The service says that they are others: once they are read.
                Way::Done if self.list_changed => Way::Wait,
                // One is not accepted here: it sees in the log that it is left out. What the service would not take is there with
                // everybody it is for.
                Way::Done if !self.not_accepted.is_empty() && !self.taken.contains(&out.id) && self.fits_the_log(&out.id) => Way::Service,
                Way::Done | Way::Service | Way::Wait => way,
            };
            let may_go = self.tries.get(&out.id).is_none_or(|t| now_ms.is_none_or(|now| t.may_go(now)));
            match way {
                Way::Done => arrived.push(out.id.clone()),
                Way::Service if !may_go || self.taken.contains(&out.id) => {}
                Way::Service if for_the_service.is_none() => for_the_service = Some(at - arrived.len()),
                _ => {}
            }
        }
        for id in &arrived {
            self.leave_outbox(id);
        }
        (!arrived.is_empty(), for_the_service)
    }

    /// Whether the service takes a post of the sealed message `id`, by its size.
    fn fits_the_log(&self, id: &str) -> bool {
        self.sealed.get(id).is_none_or(|record| {
            record.body.len() <= limits::MESSAGE_CHARS && self.post_of(record).to_string().len() <= self.limits.message_body_bytes
        })
    }

    /// Record `id` needs nothing more from the service.
    fn leave_outbox(&mut self, id: &str) {
        self.outbox.retain(|o| o.id != id);
        self.delivery.forget(id);
        self.taken.remove(id);
        self.tries.remove(id);
        self.maybe_there.remove(id);
        self.release_sealed(id);
    }

    // ---- the requests ----

    /// The next request to send, if any: one at a time; a sync when the last one is
    /// `sync_every_ms` old. `now_ms` is this device's clock. A new room key is sealed here, on
    /// the caller's thread: an app that draws a window uses [`ChatRoom::next_work`] instead.
    pub fn next_call(&mut self, me: &Identity, now_ms: u64, sync_every_ms: u64) -> Option<Call> {
        match self.next_work(me, now_ms, sync_every_ms, false)? {
            Work::Call(call) => Some(call),
            // Asked not to defer, the room seals the key itself and gives a call: this arm only
            // keeps the match whole.
            Work::Key(job) => job.build().ok(),
        }
    }

    /// The next request to send, like [`ChatRoom::next_call`]. With `defer` a new room key is
    /// returned as a [`KeyJob`] whose copies are not sealed yet (CRYPTO-43c): the caller runs
    /// [`KeyJob::build`] on another thread and sends the request it makes. The room is in the same
    /// state as after `next_call`: the key is the one in flight, so no other request goes out
    /// until the answer comes or the request is given up on.
    pub fn next_work(&mut self, me: &Identity, now_ms: u64, sync_every_ms: u64, defer: bool) -> Option<Work> {
        self.device_now = Some(now_ms);
        if let Some(at) = self.in_flight.as_ref().map(|(_, at)| *at) {
            if now_ms.saturating_sub(at) < STUCK_MS {
                return None;
            }
            // Never answered: given up.
            self.in_flight = None;
            self.pending_key = None;
            self.keep_unanswered();
        }
        if now_ms < self.retry_at {
            return None;
        }
        let work = match self.state {
            Membership::Closed | Membership::Left => None,
            Membership::Leaving => Some(Work::Call(self.leave_call(me))),
            Membership::Joining => self.join_call(me, now_ms).map(Work::Call),
            Membership::Outside | Membership::Knocking => {
                self.sync_if_due(me, now_ms, sync_every_ms).map(Work::Call)
            }
            Membership::Member => self.member_call(me, now_ms, sync_every_ms, defer),
        }?;
        self.in_flight = Some((work.what().clone(), now_ms));
        Some(work)
    }

    fn path(&self, tail: &str) -> String {
        format!("/rooms/{}/{tail}", self.room)
    }

    fn member_call(&mut self, me: &Identity, now_ms: u64, every: u64, defer: bool) -> Option<Work> {
        if self.rejoin {
            return self.join_call(me, now_ms).map(Work::Call);
        }
        while let Some(device) = self.admit_queue.front().cloned() {
            if let Some(call) = self.admit_call(me, &device) {
                return Some(Work::Call(call));
            }
            self.admit_queue.pop_front();
        }
        // A message the service refused because the members had changed goes again under a key for the members read after that.
        let refused_since = |o: &Outgoing| {
            self.tries.get(&o.id).is_some_and(|t| t.may_go(now_ms) && self.members_read_at.is_none_or(|at| at < t.again_at()))
        };
        if self.list_changed || self.outbox.iter().any(refused_since) {
            return Some(Work::Call(self.sync_call(me)));
        }
        // The rotation rule: a message about to be sealed needs a key for the members as listed
        // now. Once the peers alone carry the chat the outbox stays empty, so the messages
        // waiting for the peers are the ones that ask for it. One sealed already keeps its key.
        let unsealed = self
            .on_its_way()
            .iter()
            .any(|o| !self.sealed.contains_key(&o.id) && self.tries.get(&o.id).is_none_or(|t| t.may_go(now_ms)));
        let newest = self.usable_key(me.device()).map(|key| key.epoch);
        let asked = self.new_key.look(me.device(), self.members.len(), newest, now_ms) == Due::Make && self.invite.is_some();
        let wants_key = asked || (unsealed && newest.is_none());
        if wants_key {
            let fresh = self
                .members_read_at
                .is_some_and(|at| now_ms.saturating_sub(at) < FRESH_MEMBERS_MS);
            if fresh {
                // (not listed itself: there is nobody to make a key as, and the window says so)
                if self.members.contains_key(me.device()) {
                    if let Some(work) = self.key_call(me, defer) {
                        return Some(work);
                    }
                }
            } else if self
                .last_sync
                .is_none_or(|at| now_ms.saturating_sub(at) >= 1000)
            {
                // A key is sealed to the members as the Worker lists them now: read them first.
                return Some(Work::Call(self.sync_call(me)));
            }
        }
        if let Some(at) = self.settle_delivered(me, Some(now_ms)).1 {
            if let Some(call) = self.message_call(me, at) {
                return Some(Work::Call(call));
            }
        }
        self.sync_if_due(me, now_ms, every).map(Work::Call)
    }

    fn sync_if_due(&self, me: &Identity, now_ms: u64, every: u64) -> Option<Call> {
        let due = self.more
            || self.read_alone
            || every != WATCHED
                && self
                    .last_sync
                    .is_none_or(|at| now_ms.saturating_sub(at) >= every);
        due.then(|| self.sync_call(me))
    }

    fn sync_call(&self, me: &Identity) -> Call {
        let mut query = format!(
            "for={}&after={}&keys_after={}&limit={SYNC_LIMIT}",
            me.device(),
            self.cursor,
            self.key_cursor
        );
        if let Some(rev) = self.members_rev {
            query.push_str(&format!("&members_rev={rev}"));
        }
        Call {
            method: "GET",
            path: self.path("sync"),
            query,
            body: Vec::new(),
            signed: false,
            what: CallKind::Sync,
        }
    }

    fn join_call(&mut self, me: &Identity, now_ms: u64) -> Option<Call> {
        let ts = self.server_now(now_ms).max(self.last_record_ts + 1);
        let v2 = me.is_v2();
        let (sealed, plain, proof) = match &self.invite {
            Some(invite) => (
                Some(invite.seal_name(me.device(), &self.name).ok()?),
                None,
                Some(if v2 {
                    invite.proof_v2(me.device(), me.kem(), me.sig_pk())
                } else {
                    invite.proof(me.device(), me.dh())
                }),
            ),
            None => (None, Some(clean_name(&self.name)), None),
        };
        let body = if v2 {
            let sig = me.sign_text(&strong::member_input(
                &self.room,
                me.device(),
                me.kem(),
                me.sig_pk(),
                sealed.as_deref(),
                plain.as_deref(),
                ts,
            ));
            json!({
                "kem": me.kem(),
                "sig_pk": me.sig_pk(),
                "sealed_name": sealed,
                "name": plain,
                "ts": ts,
                "sig": sig,
                "proof": proof,
                "wire": WIRE_VERSION_V2,
            })
        } else {
            let sig = me.sign(&crypto::member_input(
                &self.room,
                me.device(),
                me.dh(),
                sealed.as_deref(),
                plain.as_deref(),
                ts,
            ));
            json!({
                "dh": me.dh(),
                "sealed_name": sealed,
                "name": plain,
                "ts": ts,
                "sig": sig,
                "proof": proof,
                "wire": WIRE_VERSION,
            })
        };
        self.last_record_ts = ts;
        let call = Call::signed(
            "PUT",
            self.path(&format!("members/{}", me.device())),
            &body,
            CallKind::Join,
        );
        self.within_limit(call, self.limits.body_bytes)
    }

    /// `call` when its body is within `limit` bytes; else none is sent: the service would refuse
    /// it, and the next answer tells the person which number it was.
    fn within_limit(&mut self, call: Call, limit: usize) -> Option<Call> {
        if call.body.len() <= limit {
            return Some(call);
        }
        self.pending_problem = Some(
            Phrase::new("azmeet-request-too-large")
                .arg("size", call.body.len().to_string())
                .arg("limit", limit.to_string())
                .into(),
        );
        None
    }

    fn admit_call(&self, me: &Identity, device: &str) -> Option<Call> {
        let knock = self.knocks.get(device)?;
        let admission = if me.is_v2() {
            // A device of version 2 lets in a device of version 2 only.
            if knock.kem.is_empty() {
                return None;
            }
            me.sign_text(&strong::admit_input(&self.room, device, &knock.kem, &knock.sig_pk))
        } else {
            me.sign(&crypto::admit_input(&self.room, device, &knock.dh))
        };
        Some(Call::signed(
            "POST",
            self.path(&format!("members/{device}/admit")),
            &json!({ "admission": admission }),
            CallKind::Admit(device.to_string()),
        ))
    }

    /// A new room key sealed to every member as listed now (the rotation rule), with the invite
    /// secret in each copy. Only a member that holds the link makes one.
    fn key_call(&mut self, me: &Identity, defer: bool) -> Option<Work> {
        let invite = self.invite.as_ref()?;
        if self.key_blocked {
            return None;
        }
        let members: Vec<String> = self.members.keys().cloned().collect();
        // A key for more members than the service allows, or one that would not fit its body
        // limit, is not made: it would be refused after the work of sealing it.
        let copy_chars = strong::base64_chars(strong::sealed_copy_len());
        let estimate = limits::key_body_bytes(members.len(), copy_chars);
        if members.len() > self.limits.members {
            self.key_blocked = true;
            self.pending_problem = Some(
                Phrase::new("azmeet-room-too-many-members")
                    .arg("members", members.len().to_string())
                    .arg("limit", self.limits.members.to_string())
                    .into(),
            );
            return None;
        }
        if estimate > self.limits.key_body_bytes {
            self.key_blocked = true;
            self.pending_problem = Some(
                Phrase::new("azmeet-request-too-large")
                    .arg("size", estimate.to_string())
                    .arg("limit", self.limits.key_body_bytes.to_string())
                    .into(),
            );
            return None;
        }
        // (a service that was set back does not take an epoch far above the ones it has)
        let epoch = self.max_epoch.min(self.service_epoch + MAX_EPOCH_STEP - 1) + 1;
        let recipients: Vec<KeyRecipient> = members
            .iter()
            .map(|device| {
                let member = &self.members[device];
                KeyRecipient {
                    device: device.clone(),
                    kem: member.kem.clone(),
                    dh: member.dh.clone(),
                }
            })
            .collect();
        let job = KeyJob::new(&self.room, me, invite.secret(), epoch, recipients, self.path("keys")).ok()?;
        let held = HeldKey {
            key: job.key.clone(),
            epoch,
            sender: me.device().to_string(),
            members: members.iter().cloned().collect(),
        };
        if defer {
            // The copies are sealed by whoever runs the job. Until the answer the room holds the
            // key as the one in flight, as it does when it seals the copies itself.
            self.pending_key = Some(held);
            return Some(Work::Key(job));
        }
        let call = job.build().ok()?;
        let Some(call) = self.within_limit(call, self.limits.key_body_bytes) else {
            self.key_blocked = true;
            return None;
        };
        self.pending_key = Some(held);
        Some(Work::Call(call))
    }

    /// `out` sealed with `key` and signed, as the Worker and the peers get it.
    fn seal_record(&self, me: &Identity, key: &RoomKey, out: &Outgoing) -> Option<ChatRecord> {
        let entry = Entry {
            name: self.name.clone(),
            ..out.entry.clone()
        };
        let body = crypto::seal_entry(key, &self.room, &out.id, me.device(), &entry).ok()?;
        let sig = if me.is_v2() {
            let text = if self.message_v3 {
                strong::message_input_v3(&self.room, &out.id, key.id(), &body)
            } else {
                strong::message_input(&self.room, &out.id, key.id(), &body)
            };
            me.sign_text(&text)
        } else {
            me.sign(&crypto::message_input(&self.room, &out.id, key.id(), &body))
        };
        Some(ChatRecord {
            room: self.room.clone(),
            id: out.id.clone(),
            sender: me.device().to_string(),
            key_id: key.id().to_string(),
            body,
            sig,
            handed: Handed::New,
        })
    }

    /// What the service gets of a message.
    fn post_of(&self, record: &ChatRecord) -> serde_json::Value {
        let mut body = json!({
            "id": record.id,
            "key_id": record.key_id,
            "body": record.body,
            "sig": record.sig,
        });
        // Who is listed and gets no key, and why: every member the service lists is in the key or named here.
        if !self.not_accepted.is_empty() {
            let refused: Vec<serde_json::Value> =
                self.not_accepted.values().map(|r| json!({ "device": r.device, "reason": r.why.word() })).collect();
            body["refused"] = json!(refused);
        }
        body
    }

    fn message_call(&mut self, me: &Identity, at: usize) -> Option<Call> {
        let out = self.outbox.get(at)?;
        let record = self.record_of(me, out)?;
        let body = self.post_of(&record);
        let call = Call::signed(
            "POST",
            self.path("messages"),
            &body,
            CallKind::PostMessage(record.id.clone()),
        );
        if call.body.len() > self.limits.message_body_bytes {
            // The service would answer 413: the message is not sent, as it is not after that answer.
            let id = record.id;
            self.refuse(&id);
            let _refused = self.within_limit(call, self.limits.message_body_bytes);
            return None;
        }
        self.posting = Some(record);
        Some(call)
    }

    fn leave_call(&self, me: &Identity) -> Call {
        Call {
            method: "DELETE",
            path: self.path(&format!("members/{}", me.device())),
            query: String::new(),
            body: Vec::new(),
            signed: true,
            what: CallKind::Leave,
        }
    }

    /// The key to send with: the newest held key sealed to exactly the members as listed now; none
    /// while this device is not listed itself, and none while the service says that the members are
    /// others than the ones listed here. One the service has no record of is not used.
    fn usable_key(&self, me: &str) -> Option<&HeldKey> {
        if self.list_changed || !self.members.contains_key(me) {
            return None;
        }
        let current: BTreeSet<String> = self.members.keys().cloned().collect();
        self.keys
            .values()
            .filter(|k| k.members == current && !self.not_kept.contains(k.key.id()))
            .max_by(|a, b| (a.epoch, a.key.id()).cmp(&(b.epoch, b.key.id())))
    }

    // ---- the answers ----

    /// The Worker's answer to the request `what` (`status` `None`: no answer at all), at this
    /// device's time `now_ms`. An answer to a request given up on is ignored.
    pub fn on_answer(
        &mut self,
        me: &Identity,
        what: &CallKind,
        status: Option<u16>,
        body: &str,
        now_ms: u64,
    ) -> Changes {
        let mut changes = Changes::default();
        if self.in_flight.as_ref().map(|(kind, _)| kind) != Some(what) {
            return changes;
        }
        self.in_flight = None;
        let error: WireError = serde_json::from_str(body).unwrap_or_default();
        if let Some(server_now) = error.now {
            self.set_clock(server_now, now_ms);
        }
        let Some(status) = status else {
            self.pending_key = None;
            self.keep_unanswered();
            self.failed(now_ms, &mut changes, Text::key("azmeet-server-silent-short"));
            return changes;
        };
        match what {
            CallKind::Sync => match (status, serde_json::from_str::<SyncAnswer>(body)) {
                (200, Ok(answer)) => {
                    let failures = self.failures;
                    match self.apply_sync(me, answer, Asked::Alone, now_ms, &mut changes) {
                        ListRead::Taken | ListRead::Same => {}
                        // A newer answer overtook this one, or the service was set back to an earlier day: the next list counts,
                        // whatever its number.
                        ListRead::Overtaken => {
                            self.newest_rev = 0;
                            self.read_members_again();
                            self.retry_at = now_ms + 1000;
                        }
                        // Again after a pause that grows.
                        ListRead::Missing => {
                            self.failures = failures;
                            self.failed(now_ms, &mut changes, Text::key("azmeet-answer-unreadable"));
                        }
                    }
                }
                (200, Err(_)) => self.failed(now_ms, &mut changes, Text::key("azmeet-answer-unreadable")),
                (404, _) => self.close(&mut changes, Text::key("azmeet-room-ended")),
                _ => self.failed(now_ms, &mut changes, refused_error(status, &error)),
            },
            CallKind::Join => self.joined(status, body, &error, now_ms, &mut changes),
            CallKind::PostKey(id) => {
                let pending = self.pending_key.take();
                if matches!(status, 200 | 201) {
                    if let Some(held) = pending.filter(|k| k.key.id() == id) {
                        self.max_epoch = self.max_epoch.max(held.epoch);
                        self.service_epoch = self.service_epoch.max(held.epoch);
                        changes.keys.push(KeyEvent {
                            epoch: held.epoch,
                            key_id: id.clone(),
                            members: held.members.len(),
                            made_here: true,
                            sender: held.sender.clone(),
                        });
                        self.keys.insert(id.clone(), held);
                    }
                    self.new_key = NewKey::NotAsked;
                    self.failures = 0;
                    changes.shown = true;
                } else {
                    if matches!(status, 400 | 403) {
                        // Someone's record moved, or this device's.
                        self.read_members_again();
                    }
                    if status == 403 {
                        self.state = Membership::Joining;
                    }
                    if status == 429 {
                        let has_one = self.usable_key(me.device()).is_some();
                        self.new_key = self.new_key.after_too_many(has_one, now_ms);
                    }
                    self.failed(now_ms, &mut changes, refused_error(status, &error));
                }
            }
            CallKind::PostMessage(id) => {
                let end = PostEnd::read(Some(status), &error.error, body);
                self.post_ended(id, end, status, &error, now_ms, &mut changes);
            }
            CallKind::Admit(device) => {
                self.admit_queue.retain(|d| d != device);
                if status == 200 {
                    // The newcomer gets a key at once, and with it the link.
                    self.new_key = NewKey::Now;
                    self.read_members_again();
                    changes.shown = true;
                } else if status != 409 {
                    changes.problem = Some(refused_error(status, &error));
                    changes.shown = true;
                }
            }
            CallKind::Leave => {
                if matches!(status, 200 | 404) {
                    self.state = Membership::Left;
                    changes.shown = true;
                } else {
                    self.failures += 1;
                    if self.failures >= 3 {
                        // The record ends with the room.
                        self.state = Membership::Left;
                        changes.shown = true;
                    } else {
                        self.failed(now_ms, &mut changes, refused_error(status, &error));
                    }
                }
            }
        }
        if changes.problem.is_none() {
            // A request this device did not send (the service would refuse it): said now.
            if let Some(problem) = self.pending_problem.take() {
                changes.problem = Some(problem);
                changes.shown = true;
            }
        }
        changes
    }

    /// No answer came to the post in flight: the service may have taken it. The same record goes again.
    fn keep_unanswered(&mut self) {
        if let Some(record) = self.posting.take().filter(|r| self.outbox.iter().any(|o| o.id == r.id)) {
            self.maybe_there.insert(record.id.clone());
            self.sealed.insert(record.id.clone(), record.as_history());
        }
    }

    /// The post of message `id` ended.
    fn post_ended(&mut self, id: &str, end: PostEnd, status: u16, error: &WireError, now_ms: u64, changes: &mut Changes) {
        match end {
            PostEnd::Taken { seq } => {
                let posted = self.posting.take().filter(|r| r.id == id);
                self.is_in_the_log(id, seq, posted, changes);
            }
            PostEnd::There { seq, key_id } => {
                // What was posted now is what the log has only when it has the same key.
                let posted = self.posting.take().filter(|r| r.id == id && key_id.as_ref() == Some(&r.key_id));
                self.is_in_the_log(id, seq, posted.map(ChatRecord::as_history), changes);
            }
            PostEnd::MembersChanged => {
                // Nobody gets it under the key of the members of before any more.
                if let Some(refused) = self.posting.take() {
                    self.held.retain(|_, held| held.id != refused.id || held.sender != refused.sender);
                }
                self.maybe_there.remove(id);
                self.sealed.remove(id);
                self.read_members_again();
                self.failures = 0;
                let tries = self.tries.entry(id.to_string()).or_default();
                tries.refuse(now_ms, NotTaken::MembersChanged);
                // it stands as not sent now
                changes.shown |= tries.is_over();
            }
            PostEnd::KeyMissing => {
                // The key is not there: make another, and seal the message again with it.
                self.not_kept.extend(self.posting.take().map(|record| record.key_id));
                self.maybe_there.remove(id);
                self.sealed.remove(id);
                self.new_key = NewKey::Now;
                self.tries.entry(id.to_string()).or_default().refuse(now_ms, NotTaken::KeyMissing);
                self.failed(now_ms, changes, refused_error(status, error));
            }
            // Another member's message has this id: this one is not at the service. It stays unsent until every member has it.
            PostEnd::IdTaken => {
                self.posting = None;
                self.maybe_there.remove(id);
                self.taken.insert(id.to_string());
                self.failures = 0;
            }
            PostEnd::NotAMember => {
                self.posting = None;
                self.state = Membership::Joining;
                self.failed(now_ms, changes, refused_error(status, error));
            }
            // The next read says so too, and closes it.
            PostEnd::RoomClosed => {
                self.posting = None;
                self.read_alone = true;
                self.failed(now_ms, changes, refused_error(status, error));
            }
            // The service carries no messages any more: the peers do.
            PostEnd::MovedToPeers => {
                self.posting = None;
                self.chat_over_peers(changes);
            }
            PostEnd::TooLarge => {
                self.posting = None;
                self.refuse(id);
                changes.problem = Some(match error.limit {
                    Some(_) => refused_error(status, error),
                    None => Text::key("azmeet-message-too-long"),
                });
                changes.shown = true;
            }
            PostEnd::NoAnswer => {
                self.keep_unanswered();
                self.failed(now_ms, changes, refused_error(status, error));
            }
            PostEnd::Refused => {
                self.posting = None;
                self.failed(now_ms, changes, refused_error(status, error));
            }
        }
    }

    /// Message `id` is in the service's log under the number `seq`, as `record`; `None`: as an earlier post of it, sealed for the
    /// members of that time. Then nobody gets another copy from here: who may read it has it from the log.
    fn is_in_the_log(&mut self, id: &str, seq: u64, record: Option<ChatRecord>, changes: &mut Changes) {
        match record {
            Some(record) => {
                // A peer that got it under another key keeps that one; whoever asks from now on gets the one of the log.
                if let Some(ts) = self.outbox.iter().find(|o| o.id == id).map(|o| o.entry.ts) {
                    self.hold(ts, record.clone());
                }
                self.sealed.insert(id.to_string(), record);
            }
            None => {
                self.peer_out.retain(|o| o.id != id);
                self.sealed.remove(id);
            }
        }
        self.leave_outbox(id);
        if let Some(own) = self.messages.iter_mut().find(|m| m.id == id) {
            own.seq = Some(seq);
        }
        self.reorder();
        self.failures = 0;
        changes.shown = true;
    }

    /// The members may be others than the ones listed here: until the whole list is read nothing is sealed, and nothing counts as
    /// delivered to everybody.
    fn read_members_again(&mut self) {
        self.list_changed = true;
        self.members_rev = None;
        self.members_read_at = None;
        self.last_sync = None;
    }

    /// Whether the one request for all rooms ([`crate::watch`]) speaks for this room: the device is in it, or waits to be let in.
    #[must_use]
    pub fn is_watchable(&self) -> bool {
        matches!(self.state, Membership::Member | Membership::Knocking | Membership::Outside)
    }

    /// What this room has read, for that request.
    #[must_use]
    pub fn seen(&self) -> crate::watch::Seen {
        crate::watch::Seen { after: self.cursor, keys_after: self.key_cursor, members_rev: self.members_rev }
    }

    /// Whether the room is to be read again in a moment: more follows, or a record waits for its key.
    #[must_use]
    pub fn reads_again(&self) -> bool {
        self.more || !self.waiting.is_empty()
    }

    /// What that request's answer says about this room: `status` and `sync` of its entry (200 and none: nothing new). It takes no
    /// turn of the room's own requests ([`ChatRoom::next_call`]): one of them may be on its way.
    pub fn on_watched(&mut self, me: &Identity, status: u16, sync: Option<serde_json::Value>, now_ms: u64) -> Changes {
        let mut changes = Changes::default();
        match (status, sync) {
            (404, _) => self.close(&mut changes, Text::key("azmeet-room-ended")),
            (200, Some(answer)) => match serde_json::from_value::<SyncAnswer>(answer) {
                Ok(answer) => match self.apply_sync(me, answer, Asked::Together, now_ms, &mut changes) {
                    ListRead::Taken | ListRead::Same => {}
                    // The room asks itself, and goes by what comes then.
                    ListRead::Overtaken | ListRead::Missing => self.read_alone = true,
                },
                // Read alone next, which says what is wrong with it.
                Err(_) => self.read_alone = true,
            },
            // Nothing new: a record that waits for its key has waited for one more read.
            (200, None) if !self.waiting.is_empty() => {
                let before = self.unopened();
                for (_, waited) in &mut self.waiting {
                    *waited += 1;
                }
                self.drop_unreadable(me, &mut changes);
                changes.shown |= before != self.unopened();
            }
            _ => {}
        }
        changes
    }

    fn joined(
        &mut self,
        status: u16,
        body: &str,
        error: &WireError,
        now_ms: u64,
        changes: &mut Changes,
    ) {
        match (status, error.error.as_str()) {
            (200, _) => {
                let (state, members_rev) = serde_json::from_str::<JoinAnswer>(body)
                    .map(|a| (a.state, a.members_rev))
                    .unwrap_or_default();
                self.failures = 0;
                self.rejoin = false;
                self.state = if state == "member" {
                    Membership::Member
                } else {
                    Membership::Knocking
                };
                // Read the members again at once: this device's record is among them now, and what stands in the log until then may
                // be from before it was.
                self.member_since = None;
                self.newest_rev = members_rev;
                self.read_members_again();
                changes.shown = true;
            }
            (404, _) => self.close(changes, Text::key("azmeet-room-ended")),
            (403, "bad_proof") => self.close(changes, Text::key("azmeet-link-wrong-room")),
            (409, "not_encrypted") => self.close(changes, Text::key("azmeet-room-not-encrypted")),
            (409, "room_full") => self.close(changes, refused_error(status, error)),
            // A service from before suite 3 asks for a `dh` and knows no `kem`: it cannot hold this
            // device's keys, and asking again would not change that. Only a device of version 2
            // sends no `dh`, so only it gets this answer.
            (400, "invalid_dh") => self.close(changes, Text::key("azmeet-service-too-old")),
            (401, "stale_request") | (409, "stale_record") => {
                // The clock was corrected from the answer's time: again, with a newer record.
                self.last_record_ts = self.last_record_ts.max(self.server_now(now_ms));
                self.failures += 1;
                self.retry_at = now_ms + 200 * u64::from(self.failures.min(10));
                if self.failures > 5 {
                    self.failed(now_ms, changes, refused_error(status, error));
                }
            }
            _ => self.failed(now_ms, changes, refused_error(status, error)),
        }
    }

    fn set_clock(&mut self, server_now: u64, now_ms: u64) {
        self.clock_offset = server_now as i64 - now_ms as i64;
        self.device_now = Some(now_ms);
    }

    /// A request failed: again later; `why` for the window (a key of AzMeet's resources, or
    /// words with their arguments).
    fn failed(&mut self, now_ms: u64, changes: &mut Changes, why: impl Into<Text>) {
        self.failures = self.failures.saturating_add(1);
        let backoff = (500u64 << self.failures.min(6)).min(30_000);
        self.retry_at = now_ms + backoff;
        changes.problem = Some(why.into());
        changes.shown = true;
    }

    /// The service does not take message `id`: it leaves the outbox and the list. It is not sent until a device has it: one that is
    /// connected gets it, or says that it got it ([`ChatRoom::confirm`]).
    fn refuse(&mut self, id: &str) {
        self.outbox.retain(|o| o.id != id);
        let nobody_said_so = self.delivery.is_told() && !self.delivery.somebody_has(id);
        if nobody_said_so || self.peer_out.iter().any(|o| o.id == id) {
            self.refused.insert(id.to_string(), NotSent::TooLarge);
        }
        self.leave_outbox(id);
        self.messages.retain(|m| m.id != id);
    }

    /// The room is closed to this device; `why` for the window.
    fn close(&mut self, changes: &mut Changes, why: impl Into<Text>) {
        self.state = Membership::Closed;
        // what no peer got either stays "not sent"
        let waits = self.peer_out.iter().chain(self.outbox.iter().filter(|o| !self.delivery.somebody_has(&o.id)));
        self.refused.extend(waits.map(|o| (o.id.clone(), NotSent::RoomClosed)));
        self.outbox.clear();
        self.tries.clear();
        self.maybe_there.clear();
        self.peer_out.clear();
        self.sealed.clear();
        // a room registered anew under this id counts from the beginning
        self.newest_rev = 0;
        changes.problem = Some(why.into());
        changes.shown = true;
    }

    fn apply_sync(
        &mut self,
        me: &Identity,
        answer: SyncAnswer,
        asked: Asked,
        now_ms: u64,
        changes: &mut Changes,
    ) -> ListRead {
        let before = self.unopened();
        self.failures = 0;
        self.set_clock(answer.now, now_ms);
        self.last_sync = Some(now_ms);
        self.read_alone = false;
        if !self.take_room(&answer.room, changes) {
            return ListRead::Same;
        }
        self.message_v3 = answer.message_texts.contains(&3);
        self.message_rule = MessageRule::read(answer.message_rule.as_deref());
        if let Some(view) = &answer.limits {
            let limits = ServiceLimits::default().with_view(view);
            if limits != self.limits {
                self.limits = limits;
                self.key_blocked = false;
            }
        }
        if answer.room.chat.as_deref() == Some(CHAT_OVER_PEERS) {
            self.chat_over_peers(changes);
        }
        // After a refusal only what the room itself asked for then says who the members are now.
        let too_old = answer.members_rev < self.newest_rev || (self.list_changed && asked == Asked::Together);
        let mut set_back = false;
        let list = match answer.members {
            // Whoever is not in it yet has not left.
            Some(_) if too_old => ListRead::Overtaken,
            Some(records) => {
                self.take_members(me, records, answer.left.unwrap_or_default(), changes);
                set_back = answer.members_rev < self.taken_rev;
                self.members_rev = Some(answer.members_rev);
                self.newest_rev = answer.members_rev;
                self.taken_rev = answer.members_rev;
                self.list_changed = false;
                self.members_read_at = Some(now_ms);
                ListRead::Taken
            }
            None if self.list_changed => ListRead::Missing,
            None => {
                self.members_read_at = Some(now_ms);
                ListRead::Same
            }
        };
        self.max_epoch = self.max_epoch.max(answer.epoch);
        self.service_epoch = answer.epoch;
        let waiting_keys = std::mem::take(&mut self.waiting_keys);
        for key in waiting_keys.into_iter().chain(answer.keys) {
            self.take_key(me, key, changes);
        }
        self.key_cursor = self.key_cursor.max(answer.keys_next);
        let up_to_date = !answer.more;
        let waiting = std::mem::take(&mut self.waiting);
        for (m, waited) in waiting {
            let _ = self.take_message(me, m, changes, waited + u32::from(up_to_date)); // drop: what waits is looked at below
        }
        for m in answer.messages {
            self.cursor = self.cursor.max(m.seq);
            let name = record_name(&m.id, &m.sender);
            self.brought.new |= m.sender != me.device() && !self.named.contains(&name);
            self.brought.names.push(name);
            let _ = self.take_message(me, m, changes, 0); // drop: what waits is looked at below
        }
        self.cursor = self.cursor.max(answer.next);
        self.more = answer.more;
        if up_to_date {
            self.drop_unreadable(me, changes);
            if !self.members.contains_key(me.device()) {
                self.member_since = None;
            } else if self.member_since.is_none() && matches!(list, ListRead::Taken | ListRead::Same) {
                self.member_since = Some(self.cursor);
            }
            if !self.synced_once {
                self.synced_once = true;
                changes.history = Some(self.messages.len());
                changes.shown = true;
            }
        }
        if set_back {
            self.read_from_the_beginning();
        }
        changes.shown |= before != self.unopened();
        list
    }

    /// The service was set back to an earlier day: its numbers begin lower than the ones read here. What it has is read once more, and
    /// what is known already changes nothing.
    fn read_from_the_beginning(&mut self) {
        self.cursor = 0;
        self.key_cursor = 0;
        self.stored_seq = 0;
        self.member_since = None;
        self.readable_up_to.clear();
        self.read_alone = true;
    }

    /// What still has no key after a few reads was written before this device could read it: no copy of its key was ever sealed to
    /// this device. One that stands in the log after this device had joined was written by a member that left it out.
    fn drop_unreadable(&mut self, me: &Identity, changes: &mut Changes) {
        let (gone, left): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiting).into_iter().partition(|(_, waited)| *waited >= WAIT_READS);
        self.waiting = left;
        if let Some(since) = self.member_since.filter(|_| self.message_rule == MessageRule::KeyForMembers) {
            for (m, _) in gone.iter().filter(|(m, _)| m.seq != UNNUMBERED && m.seq > since && m.sender != me.device()) {
                let since_then = self.readable_up_to.get(&m.sender).is_some_and(|seq| *seq > m.seq);
                if !since_then && self.named.contains(&record_name(&m.id, &m.sender)) {
                    changes.shown |= self.left_out_by.insert(m.sender.clone(), m.seq).is_none();
                }
            }
        }
        if !self.left_out_by.is_empty() && self.own_record == OwnRecord::Fine {
            self.own_record = OwnRecord::LeftOut;
            changes.shown = true;
        }
        for (m, _) in &gone {
            let name = record_name(&m.id, &m.sender);
            self.on_their_way.remove(&name);
            if self.sealed_before.insert(name) {
                self.before_join += 1;
            }
        }
    }

    /// The room's record; false when this device refuses the room (no invite key, or not the one
    /// of the link).
    fn take_room(&mut self, room: &WireRoom, changes: &mut Changes) -> bool {
        if room.room != self.room {
            self.close(changes, Text::key("azmeet-another-room"));
            return false;
        }
        if !room.code.is_empty() {
            self.code = room.code.clone();
        }
        self.kind = RoomKind::parse(room.kind.as_deref());
        self.starts_at = room
            .starts_at
            .as_deref()
            .and_then(azul_storage::time::parse_iso8601);
        self.ends_at = room
            .ends_at
            .as_deref()
            .and_then(azul_storage::time::parse_iso8601);
        let Some(key) = room.invite_key.as_deref().filter(|k| crypto::is_device(k)) else {
            self.close(changes, Text::key("azmeet-room-old"));
            return false;
        };
        let mismatch = self
            .invite
            .as_ref()
            .is_some_and(|invite| invite.invite_key() != key);
        if mismatch {
            self.close(changes, Text::key("azmeet-room-mismatch"));
            return false;
        }
        self.invite_key = Some(key.to_string());
        true
    }

    /// Whether record `r` is signed by its device (and its keys are keys). A record of version 2
    /// must carry its KEM bundle and the signature key bundle whose Ed25519 part is its device,
    /// and the signature set of suite 3 must verify, both components. A record of version 1 is
    /// checked as before (only a device of version 1 reads it as a member; see `take_members`).
    fn signed_record(&self, r: &WireMember) -> bool {
        if !crypto::is_device(&r.device) {
            return false;
        }
        if r.is_v2() {
            return strong::is_kem(&r.kem)
                && strong::verify_set(
                    &r.device,
                    &r.sig_pk,
                    &r.sig,
                    &strong::member_input(
                        &self.room,
                        &r.device,
                        &r.kem,
                        &r.sig_pk,
                        r.sealed_name.as_deref(),
                        r.name.as_deref(),
                        r.ts,
                    ),
                );
        }
        crypto::is_device(&r.dh)
            && crypto::verify(
                &r.device,
                &r.sig,
                &crypto::member_input(
                    &self.room,
                    &r.device,
                    &r.dh,
                    r.sealed_name.as_deref(),
                    r.name.as_deref(),
                    r.ts,
                ),
            )
    }

    /// Whether record `r` carries the link's proof.
    fn has_proof(&self, invite_key: &str, r: &WireMember) -> bool {
        r.proof.as_deref().is_some_and(|proof| {
            let text = if r.is_v2() {
                strong::proof_input(&self.room, &r.device, &r.kem, &r.sig_pk)
            } else {
                crypto::proof_input(&self.room, &r.device, &r.dh)
            };
            crypto::verify(invite_key, proof, &text)
        })
    }

    /// Whether record `r` was let in by a device in `linked` (one with the link's proof).
    /// `keys` holds the signature key bundle of each device read so far (empty for version 1).
    /// A member of version 2 lets in a record of version 2 with its signature set; one of version
    /// 1 a record of version 1 with its bare signature.
    fn admitted_by(&self, r: &WireMember, linked: &BTreeSet<String>, keys: &BTreeMap<String, String>) -> bool {
        match (r.admitted_by.as_deref(), r.admission.as_deref()) {
            (Some(by), Some(admission)) if linked.contains(by) => {
                let by_key = keys.get(by).map_or("", String::as_str);
                match (r.is_v2(), by_key.is_empty()) {
                    (true, false) => crypto::verify_member(
                        by,
                        by_key,
                        admission,
                        &strong::admit_input(&self.room, &r.device, &r.kem, &r.sig_pk),
                    ),
                    (false, true) => crypto::verify(
                        by,
                        admission,
                        &crypto::admit_input(&self.room, &r.device, &r.dh),
                    ),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// The name in record `r`, opened with the link's key; empty when it does not open.
    fn name_of(&self, r: &WireMember) -> String {
        match (r.sealed_name.as_deref(), &self.invite) {
            (Some(sealed), Some(invite)) => invite
                .open_name(&r.device, sealed)
                .map(|n| clean_name(&n))
                .unwrap_or_default(),
            _ => r.name.as_deref().map(clean_name).unwrap_or_default(),
        }
    }

    fn member_of(&self, r: &WireMember) -> Member {
        let name = self.name_of(r);
        let safety_code = if r.is_v2() {
            strong::safety_code(&r.device, &r.kem, &r.sig_pk)
        } else {
            crypto::safety_code(&r.device, &r.dh)
        };
        Member {
            device: r.device.clone(),
            dh: r.dh.clone(),
            kem: r.kem.clone(),
            sig_pk: r.sig_pk.clone(),
            name,
            safety_code: safety_code.unwrap_or_default(),
            ts: r.ts,
            admitted_by: r.admitted_by.clone(),
        }
    }

    /// What is wrong with record `r` by itself: from before its device left, keys that are none, a signature that does not
    /// verify, other keys than the ones the device showed first. `None`: nothing.
    fn fault_of(&self, r: &WireMember) -> Option<NotAccepted> {
        if self.departed.get(&r.device).is_some_and(|seen| r.ts <= *seen) {
            return Some(NotAccepted::OldRecord);
        }
        let has_keys = if r.is_v2() { strong::is_kem(&r.kem) } else { crypto::is_device(&r.dh) };
        if !crypto::is_device(&r.device) || !has_keys {
            return Some(NotAccepted::Unreadable);
        }
        if !self.signed_record(r) {
            return Some(NotAccepted::BadSignature);
        }
        (!self.keeps_its_keys(r)).then_some(NotAccepted::OtherKeys)
    }

    /// Whether record `r` shows the keys its device first showed: a record with other keys for a device whose keys are known, or one
    /// without keys of version 2 for a device that had them, is refused. The seed gives the keys, so a device that signs with its own
    /// never changes them.
    fn keeps_its_keys(&self, r: &WireMember) -> bool {
        self.known.get(&r.device).is_none_or(|k| k.sig_pk.is_empty() || (k.sig_pk == r.sig_pk && k.kem == r.kem))
    }

    /// The members and knocks as the Worker lists them now, each record checked (CRYPTO.md
    /// sections 5 to 7), and who left. Who is listed as a member and does not pass is kept with the reason.
    fn take_members(
        &mut self,
        me: &Identity,
        records: Vec<WireMember>,
        left: Vec<WireMember>,
        changes: &mut Changes,
    ) {
        let Some(invite_key) = self.invite_key.clone() else {
            return;
        };
        let mut not_accepted: BTreeMap<String, Refusal> = BTreeMap::new();
        let refusal = |r: &WireMember, why: NotAccepted| Refusal { device: r.device.clone(), name: self.name_of(r), why };
        let mut all: Vec<WireMember> = Vec::new();
        for r in records {
            match self.fault_of(&r) {
                None => all.push(r),
                Some(why) if r.state == "member" => {
                    not_accepted.insert(r.device.clone(), refusal(&r, why));
                }
                Some(_) => {}
            }
        }
        let left: Vec<WireMember> = left
            .into_iter()
            .filter(|r| self.signed_record(r) && self.keeps_its_keys(r))
            .collect();
        for r in &all {
            if r.state == "member" && self.has_proof(&invite_key, r) {
                self.linked.insert(r.device.clone());
            }
        }
        // The signature keys of every device read so far: an admission is checked with them.
        let mut keys: BTreeMap<String, String> = self
            .known
            .iter()
            .map(|(device, m)| (device.clone(), m.sig_pk.clone()))
            .collect();
        for r in all.iter().chain(left.iter()) {
            keys.insert(r.device.clone(), r.sig_pk.clone());
        }
        let v2 = me.is_v2();
        let mut members = BTreeMap::new();
        let mut knocks = BTreeMap::new();
        // Members of the other version: known (what they signed still verifies and opens), but not
        // members here and not sealed to. A device of version 2 reads the old records of a room
        // this way; a device of version 1 does not read version 2 at all.
        let mut other_version = Vec::new();
        for r in &all {
            let with_link = self.linked.contains(&r.device) && self.has_proof(&invite_key, r);
            if r.state == "member" && (with_link || self.admitted_by(r, &self.linked, &keys)) {
                if r.is_v2() == v2 {
                    members.insert(r.device.clone(), self.member_of(r));
                    continue;
                }
                not_accepted.insert(r.device.clone(), Refusal { device: r.device.clone(), name: self.name_of(r), why: NotAccepted::OtherVersion });
                if v2 {
                    other_version.push(self.member_of(r));
                }
            } else if r.state == "member" {
                not_accepted.insert(r.device.clone(), Refusal { device: r.device.clone(), name: self.name_of(r), why: NotAccepted::NotLetIn });
            } else if r.state == "knocking" && r.is_v2() == v2 {
                knocks.insert(r.device.clone(), self.member_of(r));
            }
        }
        for member in other_version {
            self.known.entry(member.device.clone()).or_insert(member);
        }
        // Who left, by its own record: what it signed as a member still verifies.
        for r in &left {
            if r.is_v2() != v2 && !v2 {
                continue;
            }
            if self.has_proof(&invite_key, r) || self.admitted_by(r, &self.linked, &keys) {
                let member = self.member_of(r);
                self.known.entry(r.device.clone()).or_insert(member);
            }
            let seen = self.departed.entry(r.device.clone()).or_insert(0);
            *seen = (*seen).max(r.ts);
        }
        for (device, before) in &self.members {
            if !members.contains_key(device) {
                changes.left.push(before.clone());
                let seen = self.departed.entry(device.clone()).or_insert(0);
                *seen = (*seen).max(before.ts);
            }
        }
        for (device, member) in &members {
            if !self.members.contains_key(device) && device != me.device() {
                changes.joined.push(member.clone());
            }
            self.known.insert(device.clone(), member.clone());
        }
        for (device, knock) in &knocks {
            if !self.knocks.contains_key(device) && device != me.device() {
                changes.knocking.push(knock.clone());
            }
        }
        // This device's own record: a new one must be newer.
        if let Some(mine) = all
            .iter()
            .chain(left.iter())
            .find(|r| r.device == me.device())
        {
            self.last_record_ts = self.last_record_ts.max(mine.ts);
        }
        if self.state == Membership::Knocking && members.contains_key(me.device()) {
            // Let in: the key with the link comes next.
            self.state = Membership::Member;
            changes.shown = true;
        }
        // A device is a member or not accepted, never both; this one is never in the list it posts: what is wrong with its own record
        // is said to its own person.
        not_accepted.retain(|device, _| !members.contains_key(device));
        self.left_out_by.retain(|device, _| members.contains_key(device));
        let own = match not_accepted.remove(me.device()) {
            Some(mine) => OwnRecord::NotAccepted(mine.why),
            None if self.state == Membership::Member && !members.contains_key(me.device()) => OwnRecord::NotListed,
            None if !self.left_out_by.is_empty() => OwnRecord::LeftOut,
            None => OwnRecord::Fine,
        };
        if not_accepted != self.not_accepted || own != self.own_record {
            changes.shown = true;
        }
        self.not_accepted = not_accepted;
        self.own_record = own;
        if members != self.members || knocks != self.knocks {
            changes.shown = true;
            // The members changed: a key may fit now (or a new one is needed).
            self.key_blocked = false;
        }
        self.members = members;
        self.knocks = knocks;
        self.admit_queue.retain(|d| self.knocks.contains_key(d));
    }

    /// A copy of a room key sealed to this device, checked: its sender a member here at some time,
    /// its record signed by it and listing this device, its copy opening to the key it names.
    fn take_key(&mut self, me: &Identity, k: WireKey, changes: &mut Changes) {
        self.key_cursor = self.key_cursor.max(k.seq);
        if self.keys.contains_key(&k.key_id) {
            return;
        }
        let Some(sender) = self.known.get(&k.sender) else {
            // Its sender's record may come with the next read.
            if self.waiting_keys.len() < MAX_WAITING {
                self.waiting_keys.push(k);
            }
            return;
        };
        let listed = k.members.iter().any(|m| m == me.device());
        // A sender of version 2 signs with its set (checked with the keys of its record); one of
        // version 1, bare.
        let text = if sender.sig_pk.is_empty() {
            crypto::key_input(&self.room, &k.key_id, k.epoch, &k.members)
        } else {
            strong::key_input(&self.room, &k.key_id, k.epoch, &k.members)
        };
        let signed = crypto::verify_member(&k.sender, &sender.sig_pk, &k.sig, &text);
        if !listed || !signed {
            self.bad_keys += 1;
            return;
        }
        match crypto::open_key(me, &self.room, &k.key_id, k.epoch, &k.sender, &k.sealed) {
            Ok((key, secret)) => {
                self.bad_copies.remove(&k.key_id);
                if self.invite.is_none() {
                    self.adopt_invite(&secret, changes);
                }
                self.max_epoch = self.max_epoch.max(k.epoch);
                let members: BTreeSet<String> = k.members.iter().cloned().collect();
                changes.keys.push(KeyEvent {
                    epoch: k.epoch,
                    key_id: k.key_id.clone(),
                    members: members.len(),
                    made_here: false,
                    sender: k.sender.clone(),
                });
                self.keys.insert(
                    k.key_id.clone(),
                    HeldKey {
                        key,
                        epoch: k.epoch,
                        sender: k.sender,
                        members,
                    },
                );
                changes.shown = true;
            }
            Err(_) => {
                self.bad_keys += 1;
                self.max_epoch = self.max_epoch.max(k.epoch);
                self.bad_copies.insert(k.key_id, k.epoch);
                if self.bad_copies.len() > MAX_WAITING {
                    let oldest = self.bad_copies.iter().min_by_key(|(_, epoch)| **epoch).map(|(id, _)| id.clone());
                    oldest.and_then(|id| self.bad_copies.remove(&id));
                }
            }
        }
    }

    /// The invite secret a knock got with its first key: it holds the link now, when the secret is
    /// the room's (its key the one the room was registered with).
    fn adopt_invite(&mut self, secret: &str, changes: &mut Changes) {
        let Some(invite) = Invite::new(&self.room, secret) else {
            return;
        };
        if self.invite_key.as_deref() != Some(invite.invite_key().as_str()) {
            return;
        }
        self.invite = Some(invite);
        // Its record goes out again with the link's proof and its name sealed, and the others'
        // names open now.
        self.rejoin = true;
        self.members_rev = None;
        changes.admitted = true;
        changes.shown = true;
    }

    /// Whether `m` is signed by its sender. Of one whose record is not read yet a bare signature is checked; a set needs the keys of the
    /// record: the message waits for it, and is checked then.
    fn is_signed(&self, m: &WireMessage) -> bool {
        match self.known.get(&m.sender) {
            Some(sender) if sender.sig_pk.is_empty() => {
                let text = crypto::message_input(&self.room, &m.id, &m.key_id, &m.body);
                crypto::verify_member(&m.sender, &sender.sig_pk, &m.sig, &text)
            }
            Some(sender) => {
                // Version 3 of the text first, then version 2: both are read, always.
                let v3 = strong::message_input_v3(&self.room, &m.id, &m.key_id, &m.body);
                crypto::verify_member(&m.sender, &sender.sig_pk, &m.sig, &v3) || {
                    let v2 = strong::message_input(&self.room, &m.id, &m.key_id, &m.body);
                    crypto::verify_member(&m.sender, &sender.sig_pk, &m.sig, &v2)
                }
            }
            None => {
                strong::split_sig(&m.sig).is_some()
                    || crypto::verify(&m.sender, &m.sig, &crypto::message_input(&self.room, &m.id, &m.key_id, &m.body))
            }
        }
    }

    /// This device could read message number `seq` of `sender`: when an earlier one was not for it, that is over.
    fn reads(&mut self, sender: &str, seq: u64, changes: &mut Changes) {
        let up_to = self.readable_up_to.entry(sender.to_string()).or_insert(0);
        *up_to = (*up_to).max(seq);
        if self.left_out_by.get(sender).is_some_and(|left_out| *left_out < seq) {
            self.is_let_in_by(sender, changes);
        }
    }

    /// `sender` writes for this device too now.
    fn is_let_in_by(&mut self, sender: &str, changes: &mut Changes) {
        if self.left_out_by.remove(sender).is_none() {
            return;
        }
        if self.left_out_by.is_empty() && self.own_record == OwnRecord::LeftOut {
            self.own_record = OwnRecord::Fine;
        }
        changes.shown = true;
    }

    /// A message: checked (its signature, its sender a member that held its key), opened and
    /// listed in order; one whose key this device does not hold yet waits. What this device sees of it.
    fn take_message(&mut self, me: &Identity, m: WireMessage, changes: &mut Changes, waited: u32) -> Sight {
        let listed = self.listed_id(&m.id, &m.sender);
        if self.seen.contains_key(&listed) {
            // This device's own message, back from the Worker: its number.
            let mut numbered = false;
            if let Some(own) = self.messages.iter_mut().find(|x| x.id == listed) {
                if own.seq.is_none() && m.seq != UNNUMBERED {
                    own.seq = Some(m.seq);
                    numbered = true;
                }
            }
            if numbered {
                self.reorder();
                changes.shown = true;
            }
            // It is in the log: an earlier post of it arrived, whatever its answer was. It is not posted again: the service deletes
            // what everybody has, and would take it as a new one.
            let posted = m.seq != UNNUMBERED && m.sender == me.device() && self.outbox.iter().any(|o| o.id == m.id);
            if posted && self.known.contains_key(&m.sender) && self.is_signed(&m) {
                let record = self.sealed.get(&m.id).filter(|r| r.key_id == m.key_id).cloned();
                self.is_in_the_log(&m.id, m.seq, record, changes);
            }
            // A member handed it over before: the copy of the log says that it was written for this device too.
            if m.seq != UNNUMBERED && self.left_out_by.contains_key(&m.sender) && self.keys.contains_key(&m.key_id) && self.is_signed(&m) {
                self.reads(&m.sender, m.seq, changes);
            }
            return Sight::Readable;
        }
        if !self.is_signed(&m) {
            self.unreadable += 1;
            return Sight::Damaged;
        }
        // Only when the signature was checked with the keys of its sender: nobody gives a record of his own another one's name.
        if self.known.contains_key(&m.sender) {
            self.named.insert(record_name(&m.id, &m.sender));
        }
        if let Some(epoch) = self.bad_copies.get(&m.key_id).copied().filter(|_| self.known.contains_key(&m.sender)) {
            // Lost here, whoever is to blame. The next ones go under a new key for the members of now.
            if self.sealed_before.insert(record_name(&m.id, &m.sender)) {
                self.unreadable += 1;
            }
            self.new_key = self.new_key.after_a_broken_copy(epoch);
            return Sight::Damaged;
        }
        let Some(key) = self
            .keys
            .get(&m.key_id)
            .filter(|_| self.known.contains_key(&m.sender))
        else {
            // A copy of a member's that was given up waits no second time. The one of the log does: it can be under another key, one
            // for this device too, that comes with the next read.
            let given_up = m.seq == UNNUMBERED && self.sealed_before.contains(&record_name(&m.id, &m.sender));
            if self.waiting.len() < MAX_WAITING && !given_up {
                self.waiting.push((m, waited));
                return Sight::OnItsWay;
            }
            return Sight::ForOthers;
        };
        if !key.members.contains(&m.sender) {
            self.unreadable += 1;
            return Sight::Damaged;
        }
        let Ok(plain) = crypto::open_entry(&key.key, &self.room, &m.id, &m.sender, &m.body)
        else {
            self.unreadable += 1;
            return Sight::Damaged;
        };
        if m.seq != UNNUMBERED {
            self.reads(&m.sender, m.seq, changes);
        }
        // A copy of it that waits for another key waits for nothing now.
        self.waiting.retain(|(w, _)| w.id != m.id || w.sender != m.sender);
        let mine = m.sender == me.device();
        let ts = self.date_of(plain.ts);
        self.hold(
            ts,
            ChatRecord {
                room: self.room.clone(),
                id: m.id.clone(),
                sender: m.sender.clone(),
                key_id: m.key_id.clone(),
                body: m.body.clone(),
                sig: m.sig.clone(),
                handed: Handed::New,
            },
        );
        self.seen.insert(listed.clone(), m.sender.clone());
        let opened = RoomEntry {
            id: listed,
            seq: (m.seq != UNNUMBERED).then_some(m.seq),
            sender: m.sender,
            mine,
            entry: Entry {
                name: clean_name(&plain.name),
                ts,
                ..plain
            },
        };
        // AzMeet lists the messages only; AzChat reads every record from `entries`.
        if opened.entry.kind == Kind::Msg {
            let message = opened.to_message();
            self.insert_listed(message.clone());
            if !mine {
                changes.arrived.push(message);
            }
            changes.shown = true;
        }
        changes.entries.push(opened);
        Sight::Readable
    }

    /// Lists `message` by when it was written (its id between equal times): the order every
    /// device agrees on, whichever way a message came and whether the service numbered it.
    fn insert_listed(&mut self, message: RoomMessage) {
        let at = self
            .messages
            .iter()
            .position(|m| (m.ts, &m.id) > (message.ts, &message.id))
            .unwrap_or(self.messages.len());
        self.messages.insert(at, message);
        self.trim_listed();
    }

    /// The chat moves to the peers alone: nothing waits for the service any more (what was
    /// written is still handed to the peers).
    fn chat_over_peers(&mut self, changes: &mut Changes) {
        if !self.peers_only {
            self.peers_only = true;
            self.outbox.clear();
            self.tries.clear();
            self.maybe_there.clear();
            let for_the_peers: BTreeSet<String> =
                self.peer_out.iter().map(|o| o.id.clone()).collect();
            self.sealed.retain(|id, _| for_the_peers.contains(id));
            changes.shown = true;
        }
    }

    /// By when each message was written (see [`Self::insert_listed`]).
    fn reorder(&mut self) {
        self.messages.sort_by(|a, b| (a.ts, &a.id).cmp(&(b.ts, &b.id)));
    }

    fn trim_listed(&mut self) {
        if self.messages.len() > MAX_LISTED {
            let extra = self.messages.len() - MAX_LISTED;
            self.messages.drain(..extra);
        }
    }
}

/// What to tell the user about a refused request: a refusal for size or count says the number.
fn refused_error(status: u16, error: &WireError) -> Text {
    match (status, error.limit) {
        (413, Some(limit)) => Phrase::new("azmeet-request-too-large-service").arg("limit", limit.to_string()).into(),
        (409, Some(limit)) if error.error == "room_full" => {
            Phrase::new("azmeet-room-full-limit").arg("limit", limit.to_string()).into()
        }
        (409, None) if error.error == "room_full" => Text::key("azmeet-room-full"),
        _ => refused(status, &error.error),
    }
}

/// What to tell the user about a refused request.
fn refused(status: u16, code: &str) -> Text {
    match (status, code) {
        (429, _) => Text::key("azmeet-too-many-requests"),
        (_, "") => Phrase::new("azmeet-server-refused").arg("status", status.to_string()).into(),
        (_, code) => Phrase::new("azmeet-server-refused-code")
            .arg("status", status.to_string())
            .arg("code", code)
            .into(),
    }
}

#[cfg(test)]
#[path = "chatroom_sample_test.rs"]
mod chatroom_sample_test;

#[cfg(test)]
#[path = "chatroom_key_job_test.rs"]
mod chatroom_key_job_test;

#[cfg(test)]
#[path = "chatroom_message_v3_test.rs"]
mod chatroom_message_v3_test;

#[cfg(test)]
#[path = "chatroom_date_test.rs"]
mod chatroom_date_test;

#[cfg(test)]
#[path = "chatroom_requeue_test.rs"]
mod chatroom_requeue_test;

#[cfg(test)]
#[path = "chatroom_secret_copy_test.rs"]
mod chatroom_secret_copy_test;

#[cfg(test)]
#[path = "chatroom_v2_test.rs"]
mod chatroom_v2_test;

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;
    use crate::crypto::{random_id, Invite};

    /// An in-memory meet Worker with the rules of the real one (`cf-workers/meet/src/handler.js`)
    /// for the routes a room uses: it checks every signature the real one checks, and it can be
    /// made to lie (`forge_*`, `relist`).
    #[derive(Debug, Default)]
    struct FakeWorker {
        now: u64,
        rooms: BTreeMap<String, FakeRoom>,
        seq: u64,
        /// Answer the next request with 401 stale_request and the server's time.
        stale_once: bool,
        /// The service after the switch to chat over the peers: it keeps no messages, a room
        /// says `chat: "peers"`, a message posted to it is gone (410).
        dropped_messages: bool,
    }

    #[derive(Debug, Default)]
    struct FakeRoom {
        code: String,
        invite_key: String,
        kind: String,
        members_rev: u64,
        members: BTreeMap<String, Row>,
        keys: Vec<KeyRow>,
        envelopes: Vec<(u64, String, String, String)>,
        messages: Vec<MsgRow>,
        /// The wire version each device said it speaks when it registered.
        wires: BTreeMap<String, u64>,
    }

    #[derive(Debug, Clone)]
    struct Row {
        dh: String,
        sealed_name: Option<String>,
        name: Option<String>,
        ts: u64,
        sig: String,
        proof: Option<String>,
        admitted_by: Option<String>,
        admission: Option<String>,
        state: String,
    }

    #[derive(Debug, Clone)]
    struct KeyRow {
        key_id: String,
        epoch: u64,
        sender: String,
        members: Vec<String>,
        sig: String,
    }

    #[derive(Debug, Clone)]
    struct MsgRow {
        seq: u64,
        id: String,
        sender: String,
        key_id: String,
        body: String,
        sig: String,
    }

    fn answer(status: u16, body: Value) -> (u16, String) {
        (status, body.to_string())
    }

    fn text(v: &Value, key: &str) -> Option<String> {
        v.get(key).and_then(Value::as_str).map(str::to_string)
    }

    impl FakeWorker {
        fn new() -> FakeWorker {
            FakeWorker {
                now: 1_760_000_000_000,
                ..FakeWorker::default()
            }
        }

        fn create(&mut self, room: &str, invite_key: &str, kind: &str) {
            self.rooms.insert(
                room.to_string(),
                FakeRoom {
                    code: String::from("xq4-8kd-2nm"),
                    invite_key: invite_key.to_string(),
                    kind: kind.to_string(),
                    ..FakeRoom::default()
                },
            );
        }

        fn next_seq(&mut self) -> u64 {
            self.seq += 1;
            self.seq
        }

        /// Everything the Worker keeps, as text: what an attacker with the database reads.
        fn dump(&self) -> String {
            format!("{:?}", self.rooms)
        }

        /// `call` as `me` sends it: (status, body).
        fn handle(&mut self, me: &Identity, call: &Call) -> (u16, String) {
            if std::mem::take(&mut self.stale_once) {
                return answer(401, json!({ "error": "stale_request", "now": self.now }));
            }
            let mut caller = None;
            if call.signed {
                let headers = me.request_headers(&call.to_sign("http://meet.test", self.now));
                let ts: u64 = headers[1].1.parse().unwrap();
                let input = call.to_sign("http://meet.test", ts).text();
                if !crypto::verify(&headers[0].1, &headers[2].1, &input) {
                    return answer(401, json!({ "error": "bad_signature" }));
                }
                caller = Some(headers[0].1.clone());
            }
            let body: Value = if call.body.is_empty() {
                Value::Null
            } else {
                serde_json::from_slice(&call.body).unwrap()
            };
            let parts: Vec<String> = call
                .path
                .split('/')
                .filter(|p| !p.is_empty())
                .map(str::to_string)
                .collect();
            let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
            let caller = caller.unwrap_or_default();
            match (call.method, parts.as_slice()) {
                ("GET", ["rooms", room, "sync"]) => self.sync(room, &call.query),
                ("PUT", ["rooms", room, "members", device]) if *device == caller => {
                    self.put_member(room, device, &body)
                }
                ("DELETE", ["rooms", room, "members", device]) if *device == caller => {
                    self.leave(room, device)
                }
                ("POST", ["rooms", room, "members", device, "admit"]) => {
                    self.admit(room, &caller, device, &body)
                }
                ("POST", ["rooms", room, "keys"]) => self.post_key(room, &caller, &body),
                ("POST", ["rooms", room, "messages"]) => self.post_message(room, &caller, &body),
                _ => answer(403, json!({ "error": "not_your_record" })),
            }
        }

        fn room_mut(&mut self, room: &str) -> Option<&mut FakeRoom> {
            self.rooms.get_mut(room)
        }

        fn put_member(&mut self, room: &str, device: &str, body: &Value) -> (u16, String) {
            let Some(r) = self.rooms.get_mut(room) else {
                return answer(404, json!({ "error": "not_found" }));
            };
            if let Some(wire) = body["wire"].as_u64() {
                r.wires.insert(device.to_string(), wire);
            }
            let row = Row {
                dh: text(body, "dh").unwrap(),
                sealed_name: text(body, "sealed_name"),
                name: text(body, "name"),
                ts: body["ts"].as_u64().unwrap(),
                sig: text(body, "sig").unwrap(),
                proof: text(body, "proof"),
                admitted_by: None,
                admission: None,
                state: String::new(),
            };
            let input = crypto::member_input(
                room,
                device,
                &row.dh,
                row.sealed_name.as_deref(),
                row.name.as_deref(),
                row.ts,
            );
            if !crypto::verify(device, &row.sig, &input) {
                return answer(401, json!({ "error": "bad_record_signature" }));
            }
            let existing = r.members.get(device).cloned();
            if existing.as_ref().is_some_and(|e| row.ts <= e.ts) {
                return answer(409, json!({ "error": "stale_record" }));
            }
            let mut row = row;
            if let Some(proof) = &row.proof {
                if !crypto::verify(
                    &r.invite_key,
                    proof,
                    &crypto::proof_input(room, device, &row.dh),
                ) {
                    return answer(403, json!({ "error": "bad_proof" }));
                }
                row.state = String::from("member");
            } else {
                row.state = if existing.as_ref().is_some_and(|e| e.state == "member") {
                    String::from("member")
                } else {
                    String::from("knocking")
                };
            }
            if let Some(e) = existing.filter(|e| e.state == "member" && row.state == "member") {
                row.admitted_by = e.admitted_by;
                row.admission = e.admission;
            }
            let state = row.state.clone();
            r.members.insert(device.to_string(), row);
            r.members_rev += 1;
            answer(
                200,
                json!({ "ok": true, "state": state, "members_rev": r.members_rev }),
            )
        }

        fn leave(&mut self, room: &str, device: &str) -> (u16, String) {
            let Some(r) = self.rooms.get_mut(room) else {
                return answer(404, json!({ "error": "not_found" }));
            };
            match r.members.get_mut(device) {
                Some(row) if row.state != "left" => {
                    row.state = String::from("left");
                    r.members_rev += 1;
                    answer(200, json!({ "ok": true, "removed": true }))
                }
                _ => answer(200, json!({ "ok": true, "removed": false })),
            }
        }

        fn admit(&mut self, room: &str, caller: &str, device: &str, body: &Value) -> (u16, String) {
            let Some(r) = self.rooms.get_mut(room) else {
                return answer(404, json!({ "error": "not_found" }));
            };
            let admitter_ok = r
                .members
                .get(caller)
                .is_some_and(|m| m.state == "member" && m.proof.is_some());
            if !admitter_ok {
                return answer(403, json!({ "error": "not_a_member" }));
            }
            let Some(knock) = r.members.get_mut(device).filter(|m| m.state == "knocking") else {
                return answer(409, json!({ "error": "not_knocking" }));
            };
            let admission = text(body, "admission").unwrap();
            if !crypto::verify(
                caller,
                &admission,
                &crypto::admit_input(room, device, &knock.dh),
            ) {
                return answer(401, json!({ "error": "bad_admission" }));
            }
            knock.state = String::from("member");
            knock.admitted_by = Some(caller.to_string());
            knock.admission = Some(admission);
            r.members_rev += 1;
            answer(200, json!({ "ok": true, "state": "member" }))
        }

        fn post_key(&mut self, room: &str, caller: &str, body: &Value) -> (u16, String) {
            let seq_base = self.seq;
            let Some(r) = self.rooms.get(room) else {
                return answer(404, json!({ "error": "not_found" }));
            };
            if r.members.get(caller).is_none_or(|m| m.state != "member") {
                return answer(403, json!({ "error": "not_a_member" }));
            }
            let key_id = text(body, "key_id").unwrap();
            let epoch = body["epoch"].as_u64().unwrap();
            let members: Vec<String> = body["members"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| m.as_str().unwrap().to_string())
                .collect();
            let sig = text(body, "sig").unwrap();
            if !crypto::verify(
                caller,
                &sig,
                &crypto::key_input(room, &key_id, epoch, &members),
            ) {
                return answer(401, json!({ "error": "bad_key_signature" }));
            }
            if members.iter().any(|m| !r.members.contains_key(m)) {
                return answer(400, json!({ "error": "unknown_recipient" }));
            }
            let envelopes: Vec<(String, String)> = body["envelopes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| (text(e, "recipient").unwrap(), text(e, "sealed").unwrap()))
                .collect();
            let mut seq = seq_base;
            let r = self.rooms.get_mut(room).unwrap();
            for (recipient, sealed) in envelopes {
                seq += 1;
                r.envelopes.push((seq, key_id.clone(), recipient, sealed));
            }
            let mut sorted = members;
            sorted.sort();
            r.keys.push(KeyRow {
                key_id: key_id.clone(),
                epoch,
                sender: caller.to_string(),
                members: sorted,
                sig,
            });
            self.seq = seq;
            answer(201, json!({ "ok": true, "key_id": key_id, "epoch": epoch }))
        }

        fn post_message(&mut self, room: &str, caller: &str, body: &Value) -> (u16, String) {
            if self.dropped_messages {
                return answer(410, json!({ "error": "messages_moved_to_peers" }));
            }
            let seq = self.next_seq();
            let Some(r) = self.room_mut(room) else {
                return answer(404, json!({ "error": "not_found" }));
            };
            if r.members.get(caller).is_none_or(|m| m.state != "member") {
                return answer(403, json!({ "error": "not_a_member" }));
            }
            let id = text(body, "id").unwrap();
            let key_id = text(body, "key_id").unwrap();
            let text_body = text(body, "body").unwrap();
            let sig = text(body, "sig").unwrap();
            if !crypto::verify(
                caller,
                &sig,
                &crypto::message_input(room, &id, &key_id, &text_body),
            ) {
                return answer(401, json!({ "error": "bad_message_signature" }));
            }
            if let Some(existing) = r.messages.iter().find(|m| m.id == id) {
                return answer(
                    200,
                    json!({ "ok": true, "seq": existing.seq, "key_id": existing.key_id, "duplicate": true }),
                );
            }
            let Some(key) = r.keys.iter().find(|k| k.key_id == key_id) else {
                return answer(409, json!({ "error": "unknown_key" }));
            };
            let members = r.members.iter().filter(|(_, row)| row.state == "member").map(|(device, _)| device.as_str()).collect();
            let has_key = key.members.iter().map(String::as_str).collect();
            if !super::chatroom_v2_test::takes(&members, &has_key, body) {
                return answer(409, json!({ "error": "members_changed" }));
            }
            r.messages.push(MsgRow {
                seq,
                id: id.clone(),
                sender: caller.to_string(),
                key_id,
                body: text_body,
                sig,
            });
            answer(201, json!({ "ok": true, "id": id, "seq": seq }))
        }

        fn sync(&mut self, room: &str, query: &str) -> (u16, String) {
            let q: BTreeMap<&str, &str> = query
                .split('&')
                .filter_map(|kv| kv.split_once('='))
                .collect();
            let Some(r) = self.rooms.get(room) else {
                return answer(404, json!({ "error": "not_found" }));
            };
            let device = q["for"];
            let after: u64 = q.get("after").map_or(0, |v| v.parse().unwrap());
            let keys_after: u64 = q.get("keys_after").map_or(0, |v| v.parse().unwrap());
            let known: Option<u64> = q.get("members_rev").map(|v| v.parse().unwrap());
            let member_json = |device: &str, row: &Row| {
                json!({
                    "device": device, "dh": row.dh, "sealed_name": row.sealed_name, "name": row.name,
                    "ts": row.ts, "sig": row.sig, "proof": row.proof, "admitted_by": row.admitted_by,
                    "admission": row.admission, "state": row.state, "joined": "2026-10-08T00:00:00.000Z",
                })
            };
            let mut out = json!({
                "room": {
                    "room": room, "code": r.code, "link": format!("azlin://meet/{room}"),
                    "invite_key": r.invite_key, "kind": r.kind, "starts_at": null, "ends_at": null,
                },
                "now": self.now,
                "members_rev": r.members_rev,
                "message_rule": "key_for_members",
            });
            if self.dropped_messages {
                out["room"]["chat"] = json!("peers");
            }
            if known != Some(r.members_rev) {
                out["members"] = r
                    .members
                    .iter()
                    .filter(|(_, row)| row.state != "left")
                    .map(|(d, row)| member_json(d, row))
                    .collect();
                out["left"] = r
                    .members
                    .iter()
                    .filter(|(_, row)| row.state == "left")
                    .map(|(d, row)| member_json(d, row))
                    .collect();
            }
            let keys: Vec<Value> = r
                .envelopes
                .iter()
                .filter(|(seq, _, recipient, _)| recipient == device && *seq > keys_after)
                .filter_map(|(seq, key_id, _, sealed)| {
                    let k = r.keys.iter().find(|k| &k.key_id == key_id)?;
                    Some(json!({
                        "seq": seq, "key_id": key_id, "epoch": k.epoch, "sender": k.sender,
                        "members": k.members, "sig": k.sig, "sealed": sealed,
                    }))
                })
                .collect();
            let keys_next = keys
                .last()
                .and_then(|k| k["seq"].as_u64())
                .unwrap_or(keys_after);
            out["keys"] = Value::Array(keys);
            out["keys_next"] = json!(keys_next);
            out["epoch"] = json!(r.keys.iter().map(|k| k.epoch).max().unwrap_or(0));
            let messages: Vec<Value> = r
                .messages
                .iter()
                .filter(|_| !self.dropped_messages)
                .filter(|m| m.seq > after)
                .map(|m| {
                    json!({
                        "seq": m.seq, "id": m.id, "sender": m.sender, "key_id": m.key_id,
                        "body": m.body, "sig": m.sig,
                    })
                })
                .collect();
            let next = messages
                .last()
                .and_then(|m| m["seq"].as_u64())
                .unwrap_or(after);
            out["messages"] = Value::Array(messages);
            out["next"] = json!(next);
            out["more"] = json!(false);
            answer(200, out)
        }
    }

    /// A device in one room.
    struct Device {
        me: Identity,
        room: ChatRoom,
    }

    fn device(first: u8, name: &str, room: &str, invite: Option<Invite>) -> Device {
        let mut seed = [0u8; 32];
        seed[0] = first;
        seed[31] = 0x5a;
        Device {
            me: Identity::from_seed(seed),
            room: ChatRoom::new("http://meet.test", room, "", RoomKind::Chat, invite, name),
        }
    }

    /// Runs the device's requests against `worker` until it has nothing more to say (two quiet
    /// syncs in a row, or nothing to send for a while): all that changed. The clock moves 50 ms a
    /// step, so a retry after a refusal comes within the run.
    fn settle(d: &mut Device, worker: &mut FakeWorker) -> Changes {
        let mut all = Changes::default();
        let mut quiet = 0;
        let mut idle = 0;
        for _ in 0..120 {
            worker.now += 50;
            let Some(call) = d.room.next_call(&d.me, worker.now, 0) else {
                idle += 1;
                if idle > 10 {
                    break;
                }
                continue;
            };
            idle = 0;
            let (status, body) = worker.handle(&d.me, &call);
            let changes = d
                .room
                .on_answer(&d.me, &call.what, Some(status), &body, worker.now);
            let calm = call.what == CallKind::Sync && changes == Changes::default();
            all.absorb(changes);
            quiet = if calm { quiet + 1 } else { 0 };
            if quiet >= 2 {
                break;
            }
        }
        all
    }

    /// A chat room on `worker` with its invite.
    fn room(worker: &mut FakeWorker) -> (String, Invite) {
        let room = random_id().unwrap();
        let invite = Invite::generate(&room).unwrap();
        worker.create(&room, &invite.invite_key(), "chat");
        (room, invite)
    }

    fn texts(changes: &Changes) -> Vec<(String, String)> {
        changes
            .arrived
            .iter()
            .map(|m| (m.name.clone(), m.text.clone()))
            .collect()
    }

    fn pair(a: &str, b: &str) -> (String, String) {
        (a.to_string(), b.to_string())
    }

    /// Ada and Ben with the link, both members, each knowing the other.
    fn ada_and_ben(worker: &mut FakeWorker) -> (Device, Device, String, Invite) {
        let (id, invite) = room(worker);
        let mut ada = device(1, "Ada", &id, Some(invite.clone()));
        let mut ben = device(2, "Ben", &id, Some(invite.clone()));
        ada.room.join();
        settle(&mut ada, worker);
        ben.room.join();
        settle(&mut ben, worker);
        settle(&mut ada, worker);
        assert_eq!(ada.room.state, Membership::Member);
        assert_eq!(ben.room.state, Membership::Member);
        (ada, ben, id, invite)
    }

    #[test]
    fn two_devices_with_the_link_chat_and_the_worker_holds_no_text_and_no_name() {
        let mut w = FakeWorker::new();
        let (mut ada, mut ben, _, _) = ada_and_ben(&mut w);
        assert_eq!(ada.room.members().count(), 2);
        assert_eq!(ada.room.member(ben.me.device()).unwrap().name, "Ben");
        assert_eq!(
            ben.room.member(ada.me.device()).unwrap().safety_code,
            ada.me.safety_code()
        );
        let listed = ada
            .room
            .send(&ada.me, "Hello Ben, can you see me?", w.now)
            .unwrap();
        assert_eq!(listed.seq, None, "on its way");
        let sent = settle(&mut ada, &mut w);
        assert!(
            sent.keys
                .iter()
                .any(|k| k.made_here && k.epoch == 1 && k.members == 2),
            "{sent:?}"
        );
        assert!(
            ada.room.messages()[0].seq.is_some(),
            "numbered once the Worker took it"
        );
        let got = settle(&mut ben, &mut w);
        assert_eq!(texts(&got), vec![pair("Ada", "Hello Ben, can you see me?")]);
        assert_eq!(got.keys.len(), 1, "Ben took Ada's key");
        assert_eq!(ben.room.unread(), 1);
        assert!(ben.room.mark_read());
        assert_eq!(ben.room.unread(), 0);
        ben.room
            .send(&ben.me, "Loud and clear, Ada", w.now)
            .unwrap();
        settle(&mut ben, &mut w);
        let back = settle(&mut ada, &mut w);
        assert_eq!(texts(&back), vec![pair("Ben", "Loud and clear, Ada")]);
        assert_eq!(
            ben.room.current_key(ben.me.device()).map(|k| k.0),
            Some(1),
            "no new key: the same members"
        );
        let db = w.dump();
        for plain in ["Hello Ben", "Loud and clear", "\"Ada\"", "\"Ben\""] {
            assert!(!db.contains(plain), "the Worker holds {plain:?}");
        }
    }

    #[test]
    fn after_a_member_leaves_the_next_message_is_under_a_key_it_has_no_copy_of() {
        let mut w = FakeWorker::new();
        let (mut ada, mut ben, id, invite) = ada_and_ben(&mut w);
        let mut cleo = device(3, "Cleo", &id, Some(invite));
        cleo.room.join();
        settle(&mut cleo, &mut w);
        settle(&mut ada, &mut w);
        settle(&mut ben, &mut w);
        ada.room.send(&ada.me, "All three of us", w.now).unwrap();
        let first = settle(&mut ada, &mut w);
        assert!(first.keys.iter().any(|k| k.made_here && k.members == 3));
        assert_eq!(
            texts(&settle(&mut cleo, &mut w)),
            vec![pair("Ada", "All three of us")]
        );
        settle(&mut ben, &mut w);
        cleo.room.leave();
        settle(&mut cleo, &mut w);
        assert_eq!(cleo.room.state, Membership::Left);
        let seen = settle(&mut ada, &mut w);
        assert_eq!(
            seen.left
                .iter()
                .map(|m| m.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Cleo"]
        );
        ada.room.send(&ada.me, "Just us two now", w.now).unwrap();
        let rotated = settle(&mut ada, &mut w);
        let key = rotated
            .keys
            .iter()
            .find(|k| k.made_here)
            .expect("a new key");
        assert_eq!((key.epoch, key.members), (2, 2), "{rotated:?}");
        assert_eq!(
            texts(&settle(&mut ben, &mut w)),
            vec![pair("Ada", "Just us two now")]
        );
        // Cleo, reading everything the Worker has, cannot open it: no copy of the new key is hers.
        let mut nosy = device(3, "Cleo", &id, cleo.room.invite().cloned());
        nosy.room.state = Membership::Outside;
        let read = settle(&mut nosy, &mut w);
        assert!(
            !read.arrived.iter().any(|m| m.text == "Just us two now"),
            "{read:?}"
        );
        assert!(
            read.arrived.iter().any(|m| m.text == "All three of us"),
            "what she was sent, she reads"
        );
    }

    #[test]
    fn a_newcomer_reads_what_is_written_after_it_joined_and_nothing_before() {
        let mut w = FakeWorker::new();
        let (mut ada, mut ben, id, invite) = ada_and_ben(&mut w);
        ada.room.send(&ada.me, "Before Cleo", w.now).unwrap();
        settle(&mut ada, &mut w);
        settle(&mut ben, &mut w);
        let mut cleo = device(3, "Cleo", &id, Some(invite));
        cleo.room.join();
        settle(&mut cleo, &mut w);
        settle(&mut ada, &mut w);
        ada.room.send(&ada.me, "Welcome, Cleo", w.now).unwrap();
        settle(&mut ada, &mut w);
        let got = settle(&mut cleo, &mut w);
        assert_eq!(texts(&got), vec![pair("Ada", "Welcome, Cleo")]);
        assert_eq!(
            cleo.room.before_join(),
            1,
            "one message was written before she could read it"
        );
        assert_eq!(cleo.room.unreadable(), 0, "and nothing failed a check");
    }

    /// The knock path of `a_newcomer_reads_what_is_written_after_it_joined_and_nothing_before`
    /// (what the crypto phase of azmeet_e2e.py does with Cleo): the messages of before her
    /// admission are counted as sealed before she joined, once she is a member, and no window hears of them.
    #[test]
    fn a_device_let_in_after_a_knock_counts_what_was_sealed_before_it_joined() {
        let mut w = FakeWorker::new();
        let (mut ada, mut ben, id, _invite) = ada_and_ben(&mut w);
        ada.room.send(&ada.me, "Only the members can read this", w.now).unwrap();
        settle(&mut ada, &mut w);
        settle(&mut ben, &mut w);
        ben.room.send(&ben.me, "Agreed", w.now).unwrap();
        settle(&mut ben, &mut w);
        settle(&mut ada, &mut w);
        let mut cleo = device(3, "Cleo", &id, None);
        cleo.room.join();
        // a knock waits a while: more reads than a message waits for its key
        for _ in 0..4 {
            settle(&mut cleo, &mut w);
        }
        assert_eq!(cleo.room.state, Membership::Knocking);
        settle(&mut ada, &mut w);
        let knock = ada.room.knocks().next().unwrap().clone();
        ada.room.admit(&knock.device);
        settle(&mut ada, &mut w);
        settle(&mut ben, &mut w);
        for _ in 0..4 {
            settle(&mut cleo, &mut w);
        }
        assert_eq!(cleo.room.state, Membership::Member);
        assert_eq!(
            cleo.room.before_join(),
            2,
            "the two messages of before her admission were sealed before she joined"
        );
        assert_eq!(cleo.room.unopened(), Unopened::default(), "and nothing is said of them");
    }

    #[test]
    fn a_device_with_only_the_code_knocks_is_let_in_and_then_holds_the_link() {
        let mut w = FakeWorker::new();
        let (id, invite) = room(&mut w);
        let mut ada = device(1, "Ada", &id, Some(invite.clone()));
        ada.room.join();
        settle(&mut ada, &mut w);
        let mut cleo = device(3, "Cleo", &id, None);
        cleo.room.join();
        settle(&mut cleo, &mut w);
        assert_eq!(cleo.room.state, Membership::Knocking);
        assert_eq!(
            cleo.room.link("azlin://meet/"),
            format!("azlin://meet/{id}"),
            "no secret yet"
        );
        let seen = settle(&mut ada, &mut w);
        assert_eq!(
            seen.knocking
                .iter()
                .map(|m| m.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Cleo"]
        );
        let knock = ada.room.knocks().next().unwrap().clone();
        assert_eq!(
            knock.safety_code,
            cleo.me.safety_code(),
            "Ada can compare Cleo's code before letting her in"
        );
        ada.room.admit(&knock.device);
        let admitted = settle(&mut ada, &mut w);
        assert!(
            admitted.keys.iter().any(|k| k.made_here && k.members == 2),
            "a key for Cleo at once: {admitted:?}"
        );
        let let_in = settle(&mut cleo, &mut w);
        assert!(let_in.admitted, "{let_in:?}");
        assert_eq!(cleo.room.state, Membership::Member);
        assert_eq!(
            cleo.room.link("azlin://meet/"),
            invite_link(&id, &invite),
            "she holds the link now"
        );
        assert_eq!(
            cleo.room.member(ada.me.device()).map(|m| m.name.as_str()),
            Some("Ada"),
            "names open with the link"
        );
        settle(&mut ada, &mut w);
        ada.room.send(&ada.me, "Hi Cleo", w.now).unwrap();
        settle(&mut ada, &mut w);
        assert_eq!(
            texts(&settle(&mut cleo, &mut w)),
            vec![pair("Ada", "Hi Cleo")]
        );
        let mine = w.rooms[&id].members[cleo.me.device()].clone();
        assert!(
            mine.proof.is_some() && mine.name.is_none(),
            "registered again with the proof, the name sealed"
        );
    }

    fn invite_link(room: &str, invite: &Invite) -> String {
        format!("azlin://meet/{room}#{}", invite.secret())
    }

    #[test]
    fn a_record_without_the_links_proof_or_a_key_or_message_from_a_stranger_is_refused() {
        let mut w = FakeWorker::new();
        let (mut ada, mut ben, id, _) = ada_and_ben(&mut w);
        // The Worker adds a device of its own as a member, without a proof (it has no link).
        let mallory = Identity::from_seed([9; 32]);
        let ts = w.now;
        let name = Some("Mallory");
        let sig = mallory.sign(&crypto::member_input(
            &id,
            mallory.device(),
            mallory.dh(),
            None,
            name,
            ts,
        ));
        let r = w.rooms.get_mut(&id).unwrap();
        r.members.insert(
            mallory.device().to_string(),
            Row {
                dh: mallory.dh().to_string(),
                sealed_name: None,
                name: name.map(str::to_string),
                ts,
                sig,
                proof: None,
                admitted_by: None,
                admission: None,
                state: String::from("member"),
            },
        );
        r.members_rev += 1;
        settle(&mut ada, &mut w);
        assert!(
            ada.room.member(mallory.device()).is_none(),
            "no proof, no admission: no member"
        );
        // Ada's next key is sealed to Ada and Ben only: Mallory gets no copy.
        ada.room.send(&ada.me, "Only for Ben", w.now).unwrap();
        let sent = settle(&mut ada, &mut w);
        assert!(
            sent.keys.iter().any(|k| k.made_here && k.members == 2),
            "{sent:?}"
        );
        assert!(!w.rooms[&id]
            .envelopes
            .iter()
            .any(|e| e.2 == mallory.device()));
        // A key record and a message of Mallory's sealed to Ben are not taken.
        let fake = RoomKey::generate().unwrap();
        let members = vec![ben.me.device().to_string(), mallory.device().to_string()];
        let key_sig = mallory.sign(&crypto::key_input(&id, fake.id(), 9, &members));
        let sealed = crypto::seal_key(
            &id,
            &fake,
            9,
            mallory.device(),
            ben.me.device(),
            ben.me.dh(),
            &random_id().unwrap(),
        )
        .unwrap();
        let r = w.rooms.get_mut(&id).unwrap();
        r.keys.push(KeyRow {
            key_id: fake.id().to_string(),
            epoch: 9,
            sender: mallory.device().to_string(),
            members,
            sig: key_sig,
        });
        w.seq += 1;
        let seq = w.seq;
        w.rooms.get_mut(&id).unwrap().envelopes.push((
            seq,
            fake.id().to_string(),
            ben.me.device().to_string(),
            sealed,
        ));
        let msg_id = crypto::new_message_id().unwrap();
        let plain = Plain {
            text: String::from("Send me your secrets"),
            name: String::from("Ada"),
            ts: w.now,
        };
        let body = crypto::seal_message(&fake, &id, &msg_id, mallory.device(), &plain).unwrap();
        let msg_sig = mallory.sign(&crypto::message_input(&id, &msg_id, fake.id(), &body));
        w.seq += 1;
        let seq = w.seq;
        w.rooms.get_mut(&id).unwrap().messages.push(MsgRow {
            seq,
            id: msg_id,
            sender: mallory.device().to_string(),
            key_id: fake.id().to_string(),
            body,
            sig: msg_sig,
        });
        let got = settle(&mut ben, &mut w);
        assert_eq!(
            texts(&got),
            vec![pair("Ada", "Only for Ben")],
            "not Mallory's"
        );
        assert_eq!(
            ben.room.current_key(ben.me.device()).map(|k| k.0),
            Some(1),
            "Ben never sends with Mallory's key"
        );
    }

    #[test]
    fn a_departed_members_old_record_brought_back_by_the_worker_stays_refused() {
        let mut w = FakeWorker::new();
        let (mut ada, mut ben, id, _) = ada_and_ben(&mut w);
        let old = w.rooms[&id].members[ben.me.device()].clone();
        ben.room.leave();
        settle(&mut ben, &mut w);
        let seen = settle(&mut ada, &mut w);
        assert_eq!(seen.left.len(), 1);
        // The Worker lists Ben's old record as a member again.
        let r = w.rooms.get_mut(&id).unwrap();
        r.members.insert(ben.me.device().to_string(), old);
        r.members_rev += 1;
        settle(&mut ada, &mut w);
        assert!(
            ada.room.member(ben.me.device()).is_none(),
            "a record older than the leave Ada saw"
        );
        assert!(ada.room.departed().contains_key(ben.me.device()));
    }

    #[test]
    fn two_members_rotating_at_once_converge_on_the_higher_key() {
        let mut w = FakeWorker::new();
        let (mut ada, mut ben, id, invite) = ada_and_ben(&mut w);
        let mut cleo = device(3, "Cleo", &id, Some(invite));
        cleo.room.join();
        settle(&mut cleo, &mut w);
        settle(&mut ada, &mut w);
        settle(&mut ben, &mut w);
        // Both write before either has seen the other's key.
        ada.room.send(&ada.me, "From Ada", w.now).unwrap();
        ben.room.send(&ben.me, "From Ben", w.now).unwrap();
        settle(&mut ada, &mut w);
        settle(&mut ben, &mut w);
        let at_ada = settle(&mut ada, &mut w);
        assert_eq!(texts(&at_ada), vec![pair("Ben", "From Ben")]);
        let at_cleo = settle(&mut cleo, &mut w);
        assert_eq!(at_cleo.arrived.len(), 2, "{at_cleo:?}");
        let a = ada
            .room
            .current_key(ada.me.device())
            .map(|k| k.1.to_string());
        let b = ben
            .room
            .current_key(ben.me.device())
            .map(|k| k.1.to_string());
        let c = cleo
            .room
            .current_key(cleo.me.device())
            .map(|k| k.1.to_string());
        assert_eq!(a, b);
        assert_eq!(b, c, "everyone sends with the same key now");
    }

    #[test]
    fn a_device_that_comes_back_reads_the_history_it_was_a_member_for() {
        let mut w = FakeWorker::new();
        let (mut ada, mut ben, id, invite) = ada_and_ben(&mut w);
        ada.room.send(&ada.me, "one", w.now).unwrap();
        settle(&mut ada, &mut w);
        settle(&mut ben, &mut w);
        ben.room.send(&ben.me, "two", w.now).unwrap();
        settle(&mut ben, &mut w);
        // Ada starts again: the same device, the same link, nothing in memory.
        let mut again = Device {
            me: Identity::from_seed({
                let mut seed = [0u8; 32];
                seed[0] = 1;
                seed[31] = 0x5a;
                seed
            }),
            room: ChatRoom::new(
                "http://meet.test",
                &id,
                "",
                RoomKind::Chat,
                Some(invite),
                "Ada",
            ),
        };
        again.room.state = Membership::Member;
        let read = settle(&mut again, &mut w);
        assert_eq!(read.history, Some(2), "{read:?}");
        let listed: Vec<(&str, bool)> = again
            .room
            .messages()
            .iter()
            .map(|m| (m.text.as_str(), m.mine))
            .collect();
        assert_eq!(listed, vec![("one", true), ("two", false)]);
    }

    #[test]
    fn a_clock_off_by_more_than_the_workers_skew_is_corrected_from_its_answer() {
        let mut w = FakeWorker::new();
        let (id, invite) = room(&mut w);
        let mut ada = device(1, "Ada", &id, Some(invite));
        ada.room.join();
        w.stale_once = true;
        settle(&mut ada, &mut w);
        assert_eq!(
            ada.room.state,
            Membership::Member,
            "joined on the second try"
        );
    }

    #[test]
    fn an_announcement_counts_only_when_a_member_signed_it() {
        let mut w = FakeWorker::new();
        let (ada, ben, _, _) = ada_and_ben(&mut w);
        let node = "ab".repeat(32);
        let sig = ben.me.sign_peer(ben.room.announcement(&node, "endpointben"));
        let found = ada
            .room
            .verify_peer(&node, "endpointben", Some(ben.me.device()), Some(&sig));
        assert_eq!(found.map(|m| m.name.as_str()), Some("Ben"));
        assert!(ada
            .room
            .verify_peer(&node, "endpointmallory", Some(ben.me.device()), Some(&sig))
            .is_none());
        assert!(ada
            .room
            .verify_peer(&node, "endpointben", None, None)
            .is_none());
        let stranger = Identity::from_seed([7; 32]);
        let theirs = stranger.sign_peer(ada.room.announcement(&node, "endpointx"));
        assert!(ada
            .room
            .verify_peer(&node, "endpointx", Some(stranger.device()), Some(&theirs))
            .is_none());
    }

    /// Whoever sends an invitation chooses its service. What Ben signs for that one said nothing of it: it could list his endpoint in
    /// the room of the same number on the service that he uses.
    #[test]
    fn what_ben_signs_for_the_service_of_an_invitation_counts_at_no_other() {
        let mut w = FakeWorker::new();
        let (ada, ben, _, _) = ada_and_ben(&mut w);
        let node = "ab".repeat(32);
        let there = crypto::Announcement { server: "https://meet.evil.example", ..ben.room.announcement(&node, "endpointben") };
        let sig = ben.me.sign_peer(there);
        assert!(ada.room.verify_peer(&node, "endpointben", Some(ben.me.device()), Some(&sig)).is_none());
    }

    #[test]
    fn a_room_that_does_not_match_its_link_or_is_not_encrypted_is_refused() {
        let mut w = FakeWorker::new();
        let (id, _) = room(&mut w);
        let other = Invite::generate(&id).unwrap();
        let mut ada = device(1, "Ada", &id, Some(other));
        let read = settle(&mut ada, &mut w);
        assert_eq!(ada.room.state, Membership::Closed);
        assert_eq!(read.problem.unwrap().keys(), vec!["azmeet-room-mismatch"]);
        w.rooms.get_mut(&id).unwrap().invite_key = String::from("not a key");
        let mut ben = device(2, "Ben", &id, None);
        let read = settle(&mut ben, &mut w);
        assert_eq!(ben.room.state, Membership::Closed);
        assert_eq!(read.problem.unwrap().keys(), vec!["azmeet-room-old"]);
        // An answer about another room than the one asked for is refused too.
        let mut cleo = device(3, "Cleo", &id, None);
        let mut changes = Changes::default();
        let elsewhere = WireRoom {
            room: "0".repeat(26),
            code: String::new(),
            invite_key: None,
            kind: None,
            starts_at: None,
            ends_at: None,
            chat: None,
        };
        assert!(!cleo.room.take_room(&elsewhere, &mut changes));
        assert_eq!(cleo.room.state, Membership::Closed);
        assert_eq!(changes.problem.unwrap().keys(), vec!["azmeet-another-room"]);
    }

    #[test]
    fn a_name_is_cleaned_as_the_worker_keeps_it() {
        assert_eq!(
            clean_name("  Ada\u{0}\n  Lovelace\u{202e} "),
            "Ada Lovelace"
        );
        assert_eq!(clean_name(""), "Guest");
        assert_eq!(clean_name("\u{200b}\u{feff}"), "Guest");
        assert_eq!(clean_name(&"x".repeat(200)).chars().count(), MAX_NAME_CHARS);
        assert_eq!(clean_name("Zoë"), "Zoë");
        assert_eq!(RoomKind::parse(Some("chat")), RoomKind::Chat);
        assert_eq!(RoomKind::parse(None).as_str(), "meeting");
    }

    #[test]
    fn a_request_is_one_at_a_time_and_a_stuck_one_is_given_up() {
        let mut w = FakeWorker::new();
        let (id, invite) = room(&mut w);
        let mut ada = device(1, "Ada", &id, Some(invite));
        ada.room.join();
        let first = ada.room.next_call(&ada.me, 1000, 0).unwrap();
        assert_eq!(first.what, CallKind::Join);
        assert!(first.signed);
        assert_eq!(
            first.url("http://meet.test"),
            format!("http://meet.test/rooms/{id}/members/{}", ada.me.device())
        );
        assert!(
            ada.room.next_call(&ada.me, 2000, 0).is_none(),
            "one at a time"
        );
        let again = ada.room.next_call(&ada.me, 1000 + STUCK_MS, 0).unwrap();
        assert_eq!(
            again.what,
            CallKind::Join,
            "the stuck one given up, sent again"
        );
        // An answer to the request given up on is not taken.
        let late = ada
            .room
            .on_answer(&ada.me, &CallKind::Sync, Some(200), "{}", 1000 + STUCK_MS);
        assert_eq!(late, Changes::default());
    }

    /// Ada's message reaches Ben from Ada herself, as a call carries it, with no request to the
    /// Worker: listed at once with her name, and numbered later by the Worker's copy without being
    /// listed twice.
    #[test]
    fn a_message_handed_to_a_peer_opens_there_before_the_worker_numbers_it() {
        let mut w = FakeWorker::new();
        let (mut ada, mut ben, _, _) = ada_and_ben(&mut w);
        // A first message through the Worker makes the room's key, and Ben holds it.
        ada.room.send(&ada.me, "First", w.now).unwrap();
        settle(&mut ada, &mut w);
        settle(&mut ben, &mut w);
        let _ = ada.room.peer_records(&ada.me);
        ada.room.send(&ada.me, "Straight to you", w.now).unwrap();
        let records = ada.room.peer_records(&ada.me);
        assert_eq!(records.len(), 1, "the new message, sealed for the peers");
        assert!(ada.room.peer_records(&ada.me).is_empty(), "each once");
        let record = records[0].clone();
        assert_eq!(ChatRecord::decode(&record.encode()), Some(record.clone()));
        assert_eq!(record.encode()[..2], [KIND_CHAT, CHAT_VERSION]);
        let (changes, new) = ben.room.take_record(&ben.me, record.clone());
        assert!(new);
        assert_eq!(texts(&changes), vec![pair("Ada", "Straight to you")]);
        let listed = ben.room.messages().last().unwrap();
        assert_eq!((listed.text.as_str(), listed.seq), ("Straight to you", None));
        assert_eq!(ben.room.unread(), 2, "the first and the one from Ada herself");
        let (again, new) = ben.room.take_record(&ben.me, record);
        assert!(!new, "a repeat is not new: it is not passed on again");
        assert_eq!(again, Changes::default());
        // The Worker's copy numbers it, and it is not listed twice.
        settle(&mut ada, &mut w);
        let synced = settle(&mut ben, &mut w);
        assert!(texts(&synced).is_empty(), "{synced:?}");
        let numbered: Vec<_> = ben.room.messages().iter().filter(|m| m.text == "Straight to you").collect();
        assert_eq!(numbered.len(), 1);
        assert!(numbered[0].seq.is_some());
    }

    /// A record whose body was changed on the way, or from a stranger, is not listed.
    #[test]
    fn a_changed_or_strangers_record_is_counted_unreadable_and_not_listed() {
        let mut w = FakeWorker::new();
        let (mut ada, mut ben, id, _) = ada_and_ben(&mut w);
        ada.room.send(&ada.me, "First", w.now).unwrap();
        settle(&mut ada, &mut w);
        settle(&mut ben, &mut w);
        let _ = ada.room.peer_records(&ada.me);
        ada.room.send(&ada.me, "Untouched?", w.now).unwrap();
        let mut record = ada.room.peer_records(&ada.me).remove(0);
        record.body.push('A');
        let before = ben.room.unreadable();
        let (changes, _) = ben.room.take_record(&ben.me, record);
        assert!(changes.arrived.is_empty());
        assert_eq!(ben.room.unreadable(), before + 1);
        // Another room's record is not this room's.
        let stranger = device(9, "Eve", &id, None);
        let forged = ChatRecord {
            room: id.clone(),
            id: random_id().unwrap(),
            sender: stranger.me.device().to_string(),
            key_id: String::from("nokey"),
            body: String::from("x"),
            sig: stranger.me.sign("not the message"),
            handed: Handed::New,
        };
        let (changes, _) = ben.room.take_record(&ben.me, forged);
        assert!(changes.arrived.is_empty());
        assert!(ChatRecord::decode(&[KIND_CHAT, CHAT_VERSION + 1, b'{', b'}']).is_none());
    }

    /// Two peers that meet say which records they hold (the newest, by id): each sends the other
    /// what it lacks, newest first, and nothing the other already has - the history comes from
    /// whoever is online.
    #[test]
    fn two_peers_that_meet_send_each_other_the_records_the_other_lacks() {
        let mut w = FakeWorker::new();
        let (mut ada, mut ben, _, _) = ada_and_ben(&mut w);
        ada.room.send(&ada.me, "First", w.now).unwrap();
        settle(&mut ada, &mut w);
        settle(&mut ben, &mut w);
        let _ = ada.room.peer_records(&ada.me);
        // Two messages Ben never got: neither through the Worker nor from a peer.
        ada.room.send(&ada.me, "Second", w.now + 1).unwrap();
        ada.room.send(&ada.me, "Third", w.now + 2).unwrap();
        assert_eq!(ada.room.peer_records(&ada.me).len(), 2);
        let ben_has = ben.room.have();
        assert_eq!(ChatHave::decode(&ben_has.encode()), Some(ben_has.clone()));
        assert_eq!(ben_has.encode()[..2], [KIND_CHAT_HAVE, CHAT_VERSION]);
        let lacking = ada.room.missing_for(&ben_has);
        let texts_of = |records: &[ChatRecord], room: &mut ChatRoom, me: &Identity| -> Vec<String> {
            records
                .iter()
                .flat_map(|r| room.take_record(me, r.clone()).0.arrived)
                .map(|m| m.text)
                .collect()
        };
        assert_eq!(texts_of(&lacking, &mut ben.room, &ben.me), vec!["Third", "Second"]);
        assert!(ada.room.missing_for(&ben.room.have()).is_empty(), "Ben holds everything now");
        assert!(ben.room.missing_for(&ada.room.have()).is_empty(), "and Ada lacks nothing");
        // Another room's list asks for nothing.
        let mut elsewhere = ben.room.have();
        elsewhere.room = String::from("another-room");
        elsewhere.ids.clear();
        assert!(ada.room.missing_for(&elsewhere).is_empty());
    }

    /// A peer that lists only its newest records (it holds more than a list carries) is sent
    /// nothing older than the oldest it listed: those it may well hold.
    #[test]
    fn a_peers_partial_list_asks_only_for_what_is_newer_than_its_oldest() {
        let mut w = FakeWorker::new();
        let (mut ada, ben, _, _) = ada_and_ben(&mut w);
        ada.room.send(&ada.me, "First", w.now).unwrap();
        settle(&mut ada, &mut w);
        let _ = ada.room.peer_records(&ada.me);
        ada.room.send(&ada.me, "Old", w.now + 10).unwrap();
        ada.room.send(&ada.me, "New", w.now + 20).unwrap();
        let _ = ada.room.peer_records(&ada.me);
        let ts_of = |text: &str| ada.room.messages().iter().find(|m| m.text == text).unwrap().ts;
        let (old, new) = (ts_of("Old"), ts_of("New"));
        assert!(old < new);
        let partial = ChatHave {
            room: ben.room.room.clone(),
            ids: Vec::new(),
            since_ts: old + 1,
        };
        let sent = ada.room.missing_for(&partial);
        assert_eq!(sent.len(), 1, "only what is newer than the list's oldest: {sent:?}");
    }

    /// A device says which wire version it speaks when it registers: the service sees when every
    /// client speaks the one whose chat travels over the peers alone.
    #[test]
    fn a_device_registers_with_its_wire_version() {
        let mut w = FakeWorker::new();
        let (ada, ben, id, _) = ada_and_ben(&mut w);
        assert_eq!(w.rooms[&id].wires.get(ada.me.device()), Some(&WIRE_VERSION));
        assert_eq!(w.rooms[&id].wires.get(ben.me.device()), Some(&WIRE_VERSION));
        assert_eq!(WIRE_VERSION, 5);
    }

    /// Once the service no longer carries messages a room says so (`chat: "peers"`), and a
    /// message posted to it is gone (410): a device posts no message there any more, and what
    /// it writes reaches the peers alone, never shown as still on its way.
    #[test]
    fn a_service_that_no_longer_carries_messages_leaves_the_chat_to_the_peers() {
        let mut w = FakeWorker::new();
        let (mut ada, mut ben, id, _) = ada_and_ben(&mut w);
        assert!(!ada.room.peers_only());
        w.dropped_messages = true;
        settle(&mut ada, &mut w);
        settle(&mut ben, &mut w);
        assert!(ada.room.peers_only() && ben.room.peers_only());
        ada.room.send(&ada.me, "Through the peers", w.now).unwrap();
        settle(&mut ada, &mut w);
        assert!(w.rooms[&id].messages.is_empty(), "the service keeps no message");
        settle(&mut ben, &mut w);
        let records = ada.room.peer_records(&ada.me);
        assert_eq!(records.len(), 1, "sealed for the peers once the key is there");
        let own = ada.room.messages().last().unwrap().clone();
        assert!(!ada.room.is_sending(&own), "handed to the peers: not on its way any more");
        let (changes, _) = ben.room.take_record(&ben.me, records[0].clone());
        assert_eq!(texts(&changes), vec![pair("Ada", "Through the peers")]);
        let theirs = ben.room.messages().last().unwrap().clone();
        assert!(!ben.room.is_sending(&theirs), "a peer's message is never Ben's to send");
    }

    /// A room the service stops carrying after a message was posted but before it heard so from
    /// a sync: the refused post (410) is the same news.
    #[test]
    fn a_post_refused_as_gone_moves_the_chat_to_the_peers() {
        let mut w = FakeWorker::new();
        let (mut ada, _ben, _, _) = ada_and_ben(&mut w);
        ada.room.send(&ada.me, "First", w.now).unwrap();
        settle(&mut ada, &mut w);
        w.dropped_messages = true;
        ada.room.send(&ada.me, "Second", w.now).unwrap();
        let mut posted = false;
        for _ in 0..40 {
            w.now += 50;
            let Some(call) = ada.room.next_call(&ada.me, w.now, 60_000) else {
                continue;
            };
            posted |= matches!(call.what, CallKind::PostMessage(_));
            let (status, body) = w.handle(&ada.me, &call);
            let _ = ada.room.on_answer(&ada.me, &call.what, Some(status), &body, w.now);
            if ada.room.peers_only() {
                break;
            }
        }
        assert!(posted && ada.room.peers_only(), "the 410 says the chat is the peers' now");
        assert!(ada.room.next_call(&ada.me, w.now + 50, 60_000).is_none_or(|c| !matches!(c.what, CallKind::PostMessage(_))));
    }

    /// The chat is listed by when each message was written (its id between equal times), not by
    /// when it arrived: the order every device agrees on without the service's numbers.
    #[test]
    fn messages_are_listed_by_the_time_they_were_written_whichever_way_they_came() {
        let mut w = FakeWorker::new();
        let (mut ada, mut ben, _, _) = ada_and_ben(&mut w);
        ada.room.send(&ada.me, "First", w.now).unwrap();
        settle(&mut ada, &mut w);
        settle(&mut ben, &mut w);
        let _ = ada.room.peer_records(&ada.me);
        // Ada writes first, but her message reaches Ben after his own later one.
        ada.room.send(&ada.me, "Earlier", w.now).unwrap();
        w.now += 5_000;
        ben.room.send(&ben.me, "Later", w.now).unwrap();
        settle(&mut ben, &mut w);
        let record = ada.room.peer_records(&ada.me).remove(0);
        let _ = ben.room.take_record(&ben.me, record);
        let listed: Vec<&str> = ben.room.messages().iter().map(|m| m.text.as_str()).collect();
        assert_eq!(listed, vec!["First", "Earlier", "Later"]);
    }

    /// `writer` writes `text` in a room the peers alone carry, then it and `others` read the
    /// room (the writer first: its new key reaches them in that read). The one record the writer
    /// hands to the peers.
    fn written_for_the_peers(
        writer: &mut Device,
        others: &mut [&mut Device],
        w: &mut FakeWorker,
        text: &str,
    ) -> ChatRecord {
        writer.room.send(&writer.me, text, w.now).unwrap();
        settle(writer, w);
        for other in others.iter_mut() {
            settle(other, w);
        }
        let mut records = writer.room.peer_records(&writer.me);
        assert_eq!(records.len(), 1, "{text:?} is sealed for the peers once its key is there");
        records.remove(0)
    }

    /// Once the peers alone carry the chat nothing goes into the outbox, yet the rotation rule
    /// still holds: a message waiting for the peers asks for a key for the members as listed
    /// now. A room that never had a key makes its first, a member who joins gets a new one
    /// before the next message is handed on, and one who leaves holds no copy of the key the
    /// next message is sealed with. Either device may write: the one whose id sorts first or the
    /// one whose id sorts last.
    #[test]
    fn a_room_the_peers_alone_carry_seals_each_message_for_the_members_of_its_time() {
        for ada_writes in [true, false] {
            let mut w = FakeWorker::new();
            let (mut ada, mut ben, id, invite) = ada_and_ben(&mut w);
            w.dropped_messages = true;
            settle(&mut ada, &mut w);
            settle(&mut ben, &mut w);
            let (writer, reader, name) = if ada_writes {
                (&mut ada, &mut ben, "Ada")
            } else {
                (&mut ben, &mut ada, "Ben")
            };
            assert!(writer.room.current_key(writer.me.device()).is_none(), "no message yet, no key");
            let key_of = |d: &Device| d.room.current_key(d.me.device()).map(|k| (k.0, k.2));

            let first = written_for_the_peers(writer, &mut [&mut *reader], &mut w, "No key before");
            assert_eq!(key_of(writer), Some((1, 2)), "the room's first key, for the two");
            let (got, _) = reader.room.take_record(&reader.me, first);
            assert_eq!(texts(&got), vec![pair(name, "No key before")]);

            let mut cleo = device(3, "Cleo", &id, Some(invite));
            cleo.room.join();
            settle(&mut cleo, &mut w);
            settle(writer, &mut w);
            settle(reader, &mut w);
            assert!(cleo.room.peers_only());
            let second =
                written_for_the_peers(writer, &mut [&mut *reader, &mut cleo], &mut w, "Hello Cleo");
            assert_eq!(key_of(writer), Some((2, 3)), "a new key that Cleo holds too");
            let (got, _) = cleo.room.take_record(&cleo.me, second.clone());
            assert_eq!(texts(&got), vec![pair(name, "Hello Cleo")]);
            let (got, _) = reader.room.take_record(&reader.me, second.clone());
            assert_eq!(texts(&got), vec![pair(name, "Hello Cleo")]);

            cleo.room.leave();
            settle(&mut cleo, &mut w);
            assert_eq!(cleo.room.state, Membership::Left);
            settle(writer, &mut w);
            settle(reader, &mut w);
            let third = written_for_the_peers(writer, &mut [&mut *reader], &mut w, "Just us two");
            assert_ne!(third.key_id, second.key_id, "not the key Cleo holds");
            assert_eq!(key_of(writer).map(|k| k.1), Some(2), "a key of the two left");
            assert!(
                !w.rooms[&id]
                    .envelopes
                    .iter()
                    .any(|e| e.1 == third.key_id && e.2 == cleo.me.device()),
                "no copy of it is hers"
            );
            let (got, _) = reader.room.take_record(&reader.me, third);
            assert_eq!(texts(&got), vec![pair(name, "Just us two")]);
        }
    }

    /// Two members of a room the peers alone carry write before either has seen the other's key:
    /// each makes one of the same epoch, and both seal with the one whose id is higher, so each
    /// reads the other. Which of the two random ids is higher changes nothing: the rounds go on
    /// until both ways came up.
    #[test]
    fn two_members_writing_at_once_where_the_peers_alone_carry_the_chat_read_each_other() {
        let made_here = |changes: &Changes| {
            changes
                .keys
                .iter()
                .find(|k| k.made_here)
                .map(|k| k.key_id.clone())
        };
        let mut orders = BTreeSet::new();
        for _ in 0..64 {
            let mut w = FakeWorker::new();
            let (mut ada, mut ben, _, _) = ada_and_ben(&mut w);
            w.dropped_messages = true;
            settle(&mut ada, &mut w);
            settle(&mut ben, &mut w);
            ada.room.send(&ada.me, "From Ada", w.now).unwrap();
            ben.room.send(&ben.me, "From Ben", w.now).unwrap();
            let adas = made_here(&settle(&mut ada, &mut w)).expect("Ada makes a key");
            let bens = made_here(&settle(&mut ben, &mut w))
                .expect("Ben makes one too, not having seen hers");
            settle(&mut ada, &mut w);
            let from_ada = ada.room.peer_records(&ada.me);
            let from_ben = ben.room.peer_records(&ben.me);
            assert_eq!((from_ada.len(), from_ben.len()), (1, 1));
            let higher = adas.clone().max(bens.clone());
            assert_eq!(from_ada[0].key_id, higher);
            assert_eq!(from_ben[0].key_id, higher);
            let (got, _) = ben.room.take_record(&ben.me, from_ada[0].clone());
            assert_eq!(texts(&got), vec![pair("Ada", "From Ada")]);
            let (got, _) = ada.room.take_record(&ada.me, from_ben[0].clone());
            assert_eq!(texts(&got), vec![pair("Ben", "From Ben")]);
            orders.insert(adas > bens);
            if orders.len() == 2 {
                break;
            }
        }
        assert_eq!(orders.len(), 2, "Ada's key was the higher in some rounds, Ben's in others");
    }

    /// A message the service took and the peers get only later (nobody was online) is the very
    /// record the service got, sealed once for the members of the time it was posted: a member
    /// let in meanwhile cannot read it over the peers, though she holds the room's newer key.
    #[test]
    fn a_message_handed_to_the_peers_late_is_the_record_the_service_got() {
        let mut w = FakeWorker::new();
        let (mut ada, mut ben, id, invite) = ada_and_ben(&mut w);
        ada.room.send(&ada.me, "Before Cleo", w.now).unwrap();
        settle(&mut ada, &mut w);
        settle(&mut ben, &mut w);
        // The service stops carrying messages, then Cleo joins: she reads none from it.
        w.dropped_messages = true;
        settle(&mut ada, &mut w);
        let mut cleo = device(3, "Cleo", &id, Some(invite));
        cleo.room.join();
        settle(&mut cleo, &mut w);
        settle(&mut ada, &mut w);
        ada.room.send(&ada.me, "Hello Cleo", w.now).unwrap();
        settle(&mut ada, &mut w);
        assert_eq!(
            ada.room.current_key(ada.me.device()).map(|k| k.2),
            Some(3),
            "the room's key includes Cleo now"
        );
        settle(&mut cleo, &mut w);
        let records = ada.room.peer_records(&ada.me);
        assert_eq!(records.len(), 2, "both waited for a peer");
        let posted = &w.rooms[&id].messages;
        assert_eq!(posted.len(), 1, "the service took the first only");
        let first = records.iter().find(|r| r.id == posted[0].id).unwrap();
        assert_eq!(
            (&first.key_id, &first.body, &first.sig),
            (&posted[0].key_id, &posted[0].body, &posted[0].sig),
            "the peers get the record the service got"
        );
        let read: Vec<String> = records
            .iter()
            .flat_map(|r| cleo.room.take_record(&cleo.me, r.clone()).0.arrived)
            .map(|m| m.text)
            .collect();
        assert_eq!(read, vec!["Hello Cleo"], "what was written before she joined stays sealed");
        settle(&mut cleo, &mut w);
        settle(&mut cleo, &mut w);
        assert_eq!(cleo.room.before_join(), 1, "it counts as written before she could read it");
        assert_eq!(cleo.room.unreadable(), 0);
    }

    /// A record that is an edit, a reaction or a call is opened by the peer like a message, comes out in `entries`, and
    /// is not listed as a message: AzMeet lists the messages only.
    #[test]
    fn a_record_of_another_kind_reaches_the_peer_as_an_entry_and_is_not_listed_as_a_message() {
        let mut w = FakeWorker::new();
        let (mut ada, mut ben, _, _) = ada_and_ben(&mut w);
        ada.room.send(&ada.me, "First", w.now).unwrap();
        settle(&mut ada, &mut w);
        settle(&mut ben, &mut w);
        let _ = ada.room.peer_records(&ada.me);
        let first = ada.room.messages()[0].id.clone();
        let reply = ada
            .room
            .send_entry(&ada.me, Entry::message("  Second  ", Some(&first), 0), w.now)
            .unwrap();
        assert_eq!(reply.entry.text, "Second", "the text is trimmed as a plain message is");
        assert_eq!(reply.entry.to.as_deref(), Some(first.as_str()));
        assert_eq!(ada.room.send_entry(&ada.me, Entry::message("   ", None, 0), w.now), None);
        assert_eq!(ada.room.send_entry(&ada.me, Entry::edit("", "x", 0), w.now), None, "an edit needs its target");
        ada.room.send_entry(&ada.me, Entry::edit(&reply.id, "Second, edited", 0), w.now).unwrap();
        ada.room.send_entry(&ada.me, Entry::react(&first, "thumb", true, 0), w.now).unwrap();
        ada.room.send_entry(&ada.me, Entry::call("azlin://meet/abc#def", 0), w.now).unwrap();
        ada.room.send_entry(&ada.me, Entry::delete(&reply.id, 0), w.now).unwrap();
        assert_eq!(ada.room.messages().len(), 2, "Ada lists her two messages, no edit, reaction, call or delete");
        let records = ada.room.peer_records(&ada.me);
        assert_eq!(records.len(), 5);
        let mut kinds = Vec::new();
        let mut listed = Vec::new();
        for r in records {
            let (changes, new) = ben.room.take_record(&ben.me, r);
            assert!(new);
            listed.extend(changes.arrived.iter().map(|m| m.text.clone()));
            kinds.extend(changes.entries.iter().map(|e| e.entry.kind));
        }
        assert_eq!(listed, vec!["Second"], "Ben lists the second message and nothing of the other kinds");
        let mut sorted = kinds.clone();
        sorted.sort_by_key(|k| format!("{k:?}"));
        assert_eq!(
            sorted,
            vec![Kind::Call, Kind::Del, Kind::Edit, Kind::Msg, Kind::React],
            "every record of every kind was opened once: {kinds:?}"
        );
        assert_eq!(ben.room.unreadable(), 0);
    }
}
