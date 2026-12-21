//! One request for all rooms of a device, held by the service until something changes (`POST /sync`, `src/watch.js` of the meet
//! service): when it is sent, what it asks, and what its answer says. Plain bookkeeping: no socket, no clock, no window.
//!
//! An app that asked for each room alone, every few seconds, sent some two hundred requests a minute. This one sends one a minute
//! while its window is in front ([`FRONT_WAIT_SECS`]) and one in three minutes behind it ([`BACK_WAIT_SECS`]), and hears of a change
//! as soon as the service sees it: within two seconds in front, within fifteen behind.
//!
//! The same request keeps this device's endpoint listed in the rooms ([`Node`]), so nothing else has to be sent for that. A signature
//! (6 KB) goes out once per room and ticket: afterwards the room only says that the endpoint is to stay.
//!
//! A service that does not know the request (404) is asked room by room as before: [`Watch::covers`] says which it is.
//!
//! What the service learns is what it knew: each room's own request names the device too (`for=`), and the device's key is in the
//! member list of every room. It no longer sees which conversation is open. A request without a device ([`Watch::next`] with
//! `device: None`) is for meetings this device only looks at: they are not asked for together with its rooms.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{json, Value};

/// How long the service may hold the request (seconds): with the window in front, and behind.
pub const FRONT_WAIT_SECS: u64 = 60;
pub const BACK_WAIT_SECS: u64 = 180;
/// The same while a room has to be read again soon ([`Ask::soon`]).
const SOON_WAIT_SECS: u64 = 2;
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

/// One room of the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub room: String,
    pub seen: Seen,
    /// This device's endpoint is to be listed in the room.
    pub announce: bool,
    /// It keeps the chat only, it is not in the call.
    pub chat_only: bool,
    /// The room is to be read again in a moment (records that wait for their key).
    pub soon: bool,
}

/// This device's endpoint: its id and its ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub id: String,
    pub ticket: String,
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

    /// The request to send now, if one is due. `front`: the window is in front. `device`: this device, or none to ask only who is in
    /// some meetings. `sign` makes the signature that lists `node` in a room.
    pub fn next(&mut self, now_ms: u64, front: bool, device: Option<&str>, node: Option<&Node>, asks: &[Ask], mut sign: impl FnMut(&str) -> String) -> Option<Request> {
        let slept = self.called_at != 0 && now_ms.saturating_sub(self.called_at) >= SLEPT_MS;
        self.called_at = now_ms;
        self.old.retain(|f| now_ms < f.until);
        if asks.is_empty() || !self.covers(now_ms) || now_ms < self.retry_at {
            return None;
        }
        let node = node.filter(|_| device.is_some());
        let ticket = node.map(|n| n.ticket.clone());
        if self.flight.as_ref().is_some_and(|f| now_ms >= f.until) {
            // Never answered: given up.
            self.flight = None;
        }
        if let Some(flight) = &self.flight {
            let new_room = asks.iter().any(|a| !flight.rooms.contains(&a.room));
            let moved = ticket.is_some() && flight.ticket != ticket;
            let came_to_front = front && !flight.front;
            if !(new_room || moved || came_to_front || slept) {
                return None;
            }
        }
        if !self.more && self.sent_at.is_some_and(|at| now_ms.saturating_sub(at) < GAP_MS) {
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
                }
                one
            })
            .collect();
        let wait = if asks.iter().any(|a| a.soon) {
            SOON_WAIT_SECS
        } else if front {
            FRONT_WAIT_SECS
        } else {
            BACK_WAIT_SECS
        };
        let mut body = json!({ "wait": wait, "front": front, "rooms": rooms });
        if let Some(device) = device {
            body["device"] = json!(device);
        }
        if let Some(node) = node {
            body["node"] = json!({ "node_id": node.id, "ticket": node.ticket });
        }

        self.next_id += 1;
        self.sent_at = Some(now_ms);
        self.more = false;
        let flight = Flight {
            id: self.next_id,
            sent_at: now_ms,
            until: now_ms + (wait + LATE_SECS) * 1000,
            front,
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
                    self.failures = self.failures.saturating_add(1);
                    let most = if flight.front { BACKOFF_FRONT_MS } else { BACKOFF_BACK_MS };
                    self.retry_at = now_ms + (500_u64 << self.failures.min(8)).min(most);
                }
                _ => {}
            }
            return Answer::default();
        };
        self.failures = 0;
        self.retry_at = 0;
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
