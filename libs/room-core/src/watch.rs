//! What the service is asked, and when: one request for all rooms of a device (`POST /sync`, `src/watch.js` of the meet service). Plain
//! bookkeeping: no socket, no clock, no window.
//!
//! Devices that are connected talk to each other. The service introduces them and keeps what a member who was away has not read. So
//! the request goes out:
//!
//! - once when the app starts, for a new room, a new ticket, a device that slept, and when the app wants to know something now
//!   ([`Watch::ask_now`]: somebody it does not know connected to it);
//! - about once an hour as a sign of life: the list of a room keeps this device's ticket for [`STAY_SECS`];
//! - at a growing interval while a member of some room is away ([`Need::Quiet`]), short again after a key press, a message, or a window
//!   that comes to the front ([`Watch::active`]). Who comes back connects to the others by itself, so nobody has to ask often;
//! - held by the service until something changes while a member is online and cannot be reached ([`Need::Live`]), or while guests may
//!   come to a call ([`Need::Guests`]).
//!
//! While every member of every room is connected nothing is asked on a timer but the sign of life.
//!
//! A signature that lists this device's endpoint ([`Node`]) has 6 KB. It goes out once per room and ticket: afterwards the room only
//! says that the endpoint is to stay.
//!
//! A service that does not know the request (404) is asked room by room as before: [`Watch::covers`] says which it is.
//!
//! What the service learns is less than before: each room's own request names the device too (`for=`), and the device's key is in the
//! member list of every room. It no longer sees which conversation is open, nor each message. A request without a device
//! ([`Watch::next`] with `device: None`) is for meetings this device only looks at: they are not asked for together with its rooms.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{json, Value};

/// How long the service may hold the request (seconds): with the window in front, and behind.
pub const FRONT_WAIT_SECS: u64 = 60;
pub const BACK_WAIT_SECS: u64 = 180;
/// The same while guests may come to a call: whoever comes is there within two seconds all the same.
pub const GUESTS_WAIT_SECS: u64 = 180;
/// The same while a record waits for its key.
const SOON_WAIT_SECS: u64 = 2;
/// How long the service lists this device's ticket after its last request (seconds), and how often one is sent for that alone (ms).
pub const STAY_SECS: u64 = 9_000;
const LIFE_MS: u64 = 55 * 60_000;
/// While a member is away: the first pause after something happened, and the longest, in front and behind (ms).
const FIRST_PAUSE_MS: u64 = 15_000;
const LAST_PAUSE_FRONT_MS: u64 = 5 * 60_000;
const LAST_PAUSE_BACK_MS: u64 = 15 * 60_000;
/// How old the last answer may be when the person starts to do something (ms): then the service is asked once, whoever is connected.
const STALE_MS: u64 = 15 * 60_000;
/// The same when the person wrote something (ms).
const WROTE_MS: u64 = 60_000;
/// How long after its time an answer may still come (seconds): then the request is given up.
const LATE_SECS: u64 = 15;
/// The least time between two requests (ms), however much is going on.
const GAP_MS: u64 = 1_000;
/// How long a service that does not know the request is asked the old way before it is tried again (ms).
const ABSENT_MS: u64 = 3_600_000;
/// How long an announcement that was refused waits (ms).
const REFUSED_MS: u64 = 60_000;
/// A pause between two calls that long means that the device slept: the request on its way is not waited for (ms).
const SLEPT_MS: u64 = 30_000;
/// The longest wait after failures (ms): in front, and behind.
const BACKOFF_FRONT_MS: u64 = 30_000;
const BACKOFF_BACK_MS: u64 = 120_000;
/// The path of the request: what its signature covers.
pub const PATH: &str = "/sync";

/// What a room has read: the service answers what comes after it ([`crate::chatroom::ChatRoom::seen`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Seen {
    pub after: u64,
    pub keys_after: u64,
    pub members_rev: Option<u64>,
}

/// Why a room is asked for. The strongest need of all rooms sets the pace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Need {
    /// Every other member is connected: nothing.
    None,
    /// A member is away: now and then.
    Quiet,
    /// Guests may come to the call: hear of them at once.
    Guests,
    /// A member is online and not connected, or this device waits to be let in: hear of everything at once.
    Live,
    /// A record waits for its key: a few times in a row.
    Soon,
}

/// One room of the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub room: String,
    pub seen: Seen,
    /// Up to which message this device has the room on its own disk ([`crate::chatroom::ChatRoom::stored`]; 0: nothing).
    pub stored: u64,
    /// This device's endpoint is to be listed in the room.
    pub announce: bool,
    /// It keeps the chat only, it is not in the call.
    pub chat_only: bool,
    /// The word a voice channel's members know this person by (24 hex digits), listed with the endpoint; empty for none.
    pub alias: String,
    pub need: Need,
}

/// This device's endpoint: its id and its ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub id: String,
    pub ticket: String,
    /// The service the request is for ([`host_of`]): it is signed, and worth nothing at another one.
    pub host: String,
}

/// The host of a service's address, as the service calls itself: without the scheme, the path and the usual port.
#[must_use]
pub fn host_of(server: &str) -> String {
    let (scheme, rest) = server.split_once("://").unwrap_or(("https", server));
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase();
    let usual = if scheme.eq_ignore_ascii_case("http") { ":80" } else { ":443" };
    host.strip_suffix(usual).map_or_else(|| host.clone(), String::from)
}

/// A request to send: `POST` to [`PATH`], signed when `signed` (with [`Watch::server_now`] as its time).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub id: u64,
    pub body: Vec<u8>,
    pub signed: bool,
    /// How long the app waits for the answer (seconds).
    pub timeout_secs: u64,
}

/// What the answer says about a room.
#[derive(Debug, Clone, PartialEq)]
pub struct News {
    pub room: String,
    /// 200, or 404 for a room that has ended.
    pub status: u16,
    /// The room's own answer, for [`crate::chatroom::ChatRoom::on_watched`]: none when only the participants changed.
    pub sync: Option<Value>,
}

/// An answer: the news, and every room it speaks for (a room without news is as it was).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Answer {
    pub news: Vec<News>,
    pub rooms: Vec<String>,
}

/// A request on its way.
#[derive(Debug, Clone)]
struct Flight {
    id: u64,
    sent_at: u64,
    until: u64,
    front: bool,
    rooms: BTreeSet<String>,
    ticket: Option<String>,
    /// The rooms that got a signature with it.
    signed_for: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct WireNews {
    room: String,
    status: u16,
    #[serde(default)]
    sync: Option<Value>,
    #[serde(default)]
    peers: Option<Value>,
    #[serde(default)]
    peers_tag: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WireAnswer {
    #[serde(default)]
    now: Option<u64>,
    #[serde(default)]
    rooms: Option<Vec<WireNews>>,
    #[serde(default)]
    refused: BTreeMap<String, String>,
    #[serde(default)]
    more: bool,
}

/// The one request of a device.
#[derive(Debug, Default)]
pub struct Watch {
    next_id: u64,
    /// The newest request; an older one that it replaced may still be answered (`old`).
    flight: Option<Flight>,
    old: Vec<Flight>,
    sent_at: Option<u64>,
    called_at: u64,
    /// The last answer said that there is more.
    more: bool,
    /// Something is to be known now.
    asked: bool,
    front: bool,
    /// When the person or a message last did something, and when the service last answered.
    active_at: u64,
    answered_at: Option<u64>,
    /// When the last request that listed this device was sent.
    life_at: u64,
    /// The rooms the service answered for.
    known: BTreeSet<String>,
    failures: u32,
    retry_at: u64,
    absent_until: u64,
    clock_offset: i64,
    /// The participants of each room as the service last listed them (its JSON), and its word for that list.
    peers: BTreeMap<String, (String, Value)>,
    /// The rooms that list this device's endpoint, with the ticket.
    announced: BTreeMap<String, String>,
    refused_until: BTreeMap<String, u64>,
}

impl Watch {
    /// Whether the one request speaks for the rooms now: false while the service does not know it.
    #[must_use]
    pub fn covers(&self, now_ms: u64) -> bool {
        now_ms >= self.absent_until
    }

    /// Whether the last request found no service, or one that answered with an error.
    #[must_use]
    pub fn failing(&self) -> bool {
        self.failures > 0
    }

    /// The service's clock at `now_ms`: the time a signed request carries.
    #[must_use]
    pub fn server_now(&self, now_ms: u64) -> u64 {
        now_ms.saturating_add_signed(self.clock_offset)
    }

    /// The participants of `room` as `{"peers": [...]}`, the form of `GET /rooms/<room>/peers`: none before the first answer.
    #[must_use]
    pub fn peers_of(&self, room: &str) -> Option<String> {
        self.peers.get(room).map(|(_, peers)| json!({ "peers": peers }).to_string())
    }

    /// The service is asked with the next call, whoever is connected.
    pub fn ask_now(&mut self) {
        self.asked = true;
    }

    /// The person typed, a message was written or came, a connection came or went: the pauses are short again.
    pub fn active(&mut self, now_ms: u64) {
        self.active_at = now_ms;
        if self.answered_at.is_some_and(|at| now_ms.saturating_sub(at) >= STALE_MS) {
            self.asked = true;
        }
    }

    /// The person wrote something: somebody may have joined or left since the service was asked last, so it is asked again when that
    /// was more than [`WROTE_MS`] ago, whoever is connected.
    pub fn wrote(&mut self, now_ms: u64) {
        self.active(now_ms);
        if self.answered_at.is_some_and(|at| now_ms.saturating_sub(at) >= WROTE_MS) {
            self.asked = true;
        }
    }

    /// The pause between two requests while a member is away: a third of the time since something happened.
    fn pause(&self, now_ms: u64) -> u64 {
        let last = if self.front { LAST_PAUSE_FRONT_MS } else { LAST_PAUSE_BACK_MS };
        (now_ms.saturating_sub(self.active_at) / 3).clamp(FIRST_PAUSE_MS, last)
    }

    /// The request to send now, if one is due. `front`: the window is in front. `device`: this device, or none to ask only who is in
    /// some meetings. `sign` makes the signature that lists `node` in a room.
    pub fn next(&mut self, now_ms: u64, front: bool, device: Option<&str>, node: Option<&Node>, asks: &[Ask], mut sign: impl FnMut(&str) -> String) -> Option<Request> {
        let slept = self.called_at != 0 && now_ms.saturating_sub(self.called_at) >= SLEPT_MS;
        self.called_at = now_ms;
        if slept || (front && !self.front) {
            self.active(now_ms);
        }
        self.asked |= slept;
        self.front = front;
        self.old.retain(|f| now_ms < f.until);
        if asks.is_empty() || !self.covers(now_ms) || now_ms < self.retry_at {
            return None;
        }
        let node = node.filter(|_| device.is_some());
        let ticket = node.map(|n| n.ticket.clone());
        let need = asks.iter().map(|a| a.need).max().unwrap_or(Need::None);
        let to_list = |a: &Ask, w: &Watch| {
            node.is_some_and(|n| a.announce && w.announced.get(&a.room) != Some(&n.ticket)) && !w.refused_until.get(&a.room).is_some_and(|until| now_ms < *until)
        };
        if self.flight.as_ref().is_some_and(|f| now_ms >= f.until) {
            // Never answered: given up.
            self.flight = None;
        }
        let due = if let Some(flight) = &self.flight {
            self.asked
                || (front && need >= Need::Live && !flight.front)
                || asks.iter().any(|a| !flight.rooms.contains(&a.room) || (to_list(a, self) && !(flight.ticket == ticket && flight.signed_for.contains(&a.room))))
        } else {
            let since = self.sent_at.map_or(u64::MAX, |at| now_ms.saturating_sub(at));
            self.asked
                || self.more
                || need >= Need::Guests
                || (need == Need::Quiet && since >= self.pause(now_ms))
                || (node.is_some() && now_ms.saturating_sub(self.life_at) >= LIFE_MS)
                || asks.iter().any(|a| !self.known.contains(&a.room) || to_list(a, self))
        };
        if !due || (!self.more && self.sent_at.is_some_and(|at| now_ms.saturating_sub(at) < GAP_MS)) {
            return None;
        }

        let mut signed_for = Vec::new();
        let rooms: Vec<Value> = asks
            .iter()
            .map(|ask| {
                let mut one = json!({ "room": ask.room });
                if device.is_some() {
                    one["after"] = json!(ask.seen.after);
                    one["keys_after"] = json!(ask.seen.keys_after);
                    one["members_rev"] = json!(ask.seen.members_rev);
                }
                // The service believes only a signed request.
                if node.is_some() && ask.stored > 0 {
                    one["stored"] = json!(ask.stored);
                }
                if let Some((tag, _)) = self.peers.get(&ask.room) {
                    one["peers"] = json!(tag);
                }
                let waits = self.refused_until.get(&ask.room).is_some_and(|until| now_ms < *until);
                if let Some(node) = node.filter(|_| ask.announce && !waits) {
                    if self.announced.get(&ask.room) == Some(&node.ticket) {
                        one["announce"] = json!(true);
                    } else {
                        one["announce"] = json!(sign(&ask.room));
                        signed_for.push(ask.room.clone());
                    }
                    one["chat_only"] = json!(ask.chat_only);
                    if !ask.alias.is_empty() {
                        one["alias"] = json!(ask.alias);
                    }
                }
                one
            })
            .collect();
        let (wait, in_front) = match need {
            Need::Soon => (SOON_WAIT_SECS, true),
            Need::Live if front => (FRONT_WAIT_SECS, true),
            Need::Live => (BACK_WAIT_SECS, false),
            Need::Guests => (GUESTS_WAIT_SECS, true),
            Need::Quiet | Need::None => (0, front),
        };
        let mut body = json!({ "wait": wait, "front": in_front, "rooms": rooms });
        if let Some(device) = device {
            body["device"] = json!(device);
        }
        if let Some(node) = node {
            body["node"] = json!({ "node_id": node.id, "ticket": node.ticket });
            body["host"] = json!(node.host);
            // Whoever is listed in a call is taken for somebody in it: an app that crashed there is off the list a minute after its
            // request would have ended.
            let in_call = asks.iter().any(|a| a.announce && !a.chat_only);
            body["stay"] = json!(if in_call { 0 } else { STAY_SECS });
        }

        self.next_id += 1;
        self.sent_at = Some(now_ms);
        self.more = false;
        self.asked = false;
        let flight = Flight {
            id: self.next_id,
            sent_at: now_ms,
            until: now_ms + (wait + LATE_SECS) * 1000,
            front: in_front,
            rooms: asks.iter().map(|a| a.room.clone()).collect(),
            ticket,
            signed_for,
        };
        self.old.extend(self.flight.replace(flight));
        Some(Request { id: self.next_id, body: body.to_string().into_bytes(), signed: node.is_some(), timeout_secs: wait + LATE_SECS })
    }

    /// The answer to request `id` (`status` none: nothing answered).
    pub fn on_answer(&mut self, id: u64, status: Option<u16>, body: &str, now_ms: u64) -> Answer {
        let newest = self.flight.as_ref().is_some_and(|f| f.id == id);
        let flight = if newest { self.flight.take() } else { self.old.iter().position(|f| f.id == id).map(|at| self.old.remove(at)) };
        let Some(flight) = flight else {
            return Answer::default();
        };
        let wire = serde_json::from_str::<WireAnswer>(body).ok();
        if let Some(now) = wire.as_ref().and_then(|w| w.now) {
            self.clock_offset = now as i64 - now_ms as i64;
        }
        let (Some(200), Some(WireAnswer { rooms: Some(rooms), refused, more, .. })) = (status, wire) else {
            match status {
                // The service does not know the request, or not one of this size: room by room, as before.
                Some(400 | 404 | 405 | 413) => self.absent_until = now_ms + ABSENT_MS,
                // The answer to a request that was replaced says nothing about the next one.
                _ if newest => {
                    self.asked = true;
                    self.failures = self.failures.saturating_add(1);
                    let most = if self.front { BACKOFF_FRONT_MS } else { BACKOFF_BACK_MS };
                    self.retry_at = now_ms + (500_u64 << self.failures.min(8)).min(most);
                }
                _ => {}
            }
            return Answer::default();
        };
        self.failures = 0;
        self.retry_at = 0;
        self.answered_at = Some(now_ms);
        if flight.ticket.is_some() {
            self.life_at = flight.sent_at;
        }
        self.known.extend(flight.rooms.iter().cloned());
        self.more |= more;
        for room in flight.signed_for.iter().filter(|room| !refused.contains_key(*room)) {
            if let Some(ticket) = &flight.ticket {
                self.announced.insert(room.clone(), ticket.clone());
            }
        }
        for (room, why) in &refused {
            self.announced.remove(room);
            // Not listed any more (the device slept): the signature goes with the next request, at once.
            if why != "not_announced" {
                self.refused_until.insert(room.clone(), now_ms + REFUSED_MS);
            }
        }
        let mut answer = Answer { news: Vec::new(), rooms: flight.rooms.iter().cloned().collect() };
        for news in rooms.into_iter().filter(|n| flight.rooms.contains(&n.room)) {
            if let (Some(tag), Some(peers)) = (news.peers_tag, news.peers) {
                self.peers.insert(news.room.clone(), (tag, peers));
            }
            answer.news.push(News { room: news.room, status: news.status, sync: news.sync });
        }
        answer
    }

    /// The room is let go: what was known of it is forgotten.
    pub fn forget(&mut self, room: &str) {
        self.known.remove(room);
        self.peers.remove(room);
        self.announced.remove(room);
        self.refused_until.remove(room);
    }

    /// When the request on its way was sent (the tests look at it).
    #[cfg(test)]
    fn on_its_way(&self) -> Option<u64> {
        self.flight.as_ref().map(|f| f.sent_at)
    }
}

#[cfg(test)]
#[path = "watch_test.rs"]
mod watch_test;
