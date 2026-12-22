//! The entry `ci.azlin.io`: finds a server for a job. It keeps nothing on a disk and knows no account, no command and no file.
//!
//! | route | from | does |
//! | --- | --- | --- |
//! | `GET /health` | anybody | how many servers answer and how many places are free |
//! | `GET /v1/nodes` | anybody | the signed list ([`crate::nodes`]) |
//! | `POST /v1/beat` | a server on the list | its free places ([`Beat`]), every ten seconds |
//! | `POST /v1/run` | a client | [`PlaceRequest`] -> [`PlaceAnswer`] |
//!
//! `run` carries the client's own signed `POST /v1/credits/hold`, body and headers, as it is: the token server checks who that
//! is and says yes or no, and the entry passes its answer on. A place is looked for BEFORE the credit is held, so a full
//! network costs nobody anything. The same job again gets the same place.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Mutex, MutexGuard, PoisonError},
};

use azlin_contract::credits::{signed_message, CreditsRefusal, HoldAnswer, HoldRequest, DEVICE_HEADER, SIGNATURE_HEADER, TIME_HEADER};
use azlin_credits::server::{request::is_device_id, ticket::Ticket};
use serde::{Deserialize, Serialize};

use crate::{
    is_spec_digest,
    keys::Key,
    nodes::NodeList,
    placement::{Placement, VALID_S},
};

/// The domain of a server's beat.
pub const DOMAIN_BEAT: &str = "azci-hosted-beat-v1";
/// A server that said nothing for so long is not given a job.
pub const SILENT_S: u64 = 30;
/// The largest body, in bytes.
pub const MAX_BODY: usize = 64 << 10;
/// The most jobs a machine may place in a minute.
pub const RUNS_PER_MINUTE: usize = 30;
/// The most machines whose minute is counted, and the most jobs that are remembered.
const MAX_KEPT: usize = 20_000;

/// `POST /v1/run`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaceRequest {
    /// The digest of the job.
    pub spec: String,
    /// The body of the client's `POST /v1/credits/hold`, byte for byte as it signed it.
    pub hold: String,
}

/// A job that has its credit and its server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaceAnswer {
    pub hold: HoldAnswer,
    /// The id of the server. Its address is in the signed list, not here.
    pub node: String,
    pub placement: String,
    pub placement_signature: String,
}

/// `POST /v1/beat`: the free places of a server now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Beat {
    pub free: u32,
}

/// The headers of a request that the entry reads.
#[derive(Debug, Clone, Default)]
pub struct Signed {
    pub device: String,
    pub time: String,
    pub signature: String,
}

/// The token server's hold, as the entry reaches it.
pub trait Upstream {
    /// Sends the client's own request on: `body` and its three headers. The answer's status and body.
    ///
    /// # Errors
    /// No answer.
    fn hold(&self, signed: &Signed, body: &str) -> Result<(u16, Vec<u8>), String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    /// JSON.
    pub body: String,
}

fn reply<T: Serialize>(status: u16, body: &T) -> Reply {
    Reply { status, body: serde_json::to_string(body).unwrap_or_else(|_| String::from("{}")) }
}

fn refused(status: u16, code: &str, message: &str) -> Reply {
    reply(status, &CreditsRefusal { code: code.into(), message: message.into() })
}

struct Seen {
    free: u32,
    at: u64,
}

struct Placed {
    node: String,
    until: u64,
    /// The server has said how many places it has since: this job is counted in that.
    counted: bool,
}

#[derive(Default)]
struct State {
    seen: BTreeMap<String, Seen>,
    /// By the machine and the job.
    placed: BTreeMap<(String, String), Placed>,
    runs: BTreeMap<String, VecDeque<u64>>,
}

pub struct Entry {
    list: NodeList,
    text: String,
    signature: String,
    key: Key,
    state: Mutex<State>,
}

impl Entry {
    /// The entry for the signed list `text` (which reads as `list`), signing with `key`.
    ///
    /// # Errors
    /// The list names another entry key: no server would take a job from here.
    pub fn new(list: NodeList, text: String, signature: String, key: Key) -> Result<Entry, String> {
        if key.public() != list.entry {
            return Err("the list of servers names another entry key than this one".into());
        }
        Ok(Entry { list, text, signature, key, state: Mutex::default() })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers one request.
    pub fn handle(&self, up: &dyn Upstream, method: &str, path: &str, signed: &Signed, body: &[u8], now_s: u64) -> Reply {
        if body.len() > MAX_BODY {
            return refused(413, "too_large", "The request is too large.");
        }
        match (method, path) {
            ("GET", "/health") => self.health(now_s),
            ("GET", "/v1/nodes") => reply(200, &serde_json::json!({"list": self.text, "signature": self.signature})),
            ("POST", "/v1/beat") => self.beat(signed, body, now_s),
            ("POST", "/v1/run") => self.run(up, signed, body, now_s),
            _ => refused(404, "no_such_route", "There is nothing here."),
        }
    }

    fn health(&self, now_s: u64) -> Reply {
        let state = self.state();
        let fresh = state.seen.values().filter(|s| now_s.saturating_sub(s.at) <= SILENT_S);
        let (nodes, free) = fresh.fold((0, 0), |(n, free), s| (n + 1, free + s.free));
        let ends_in = self.list.expires_at.saturating_sub(now_s);
        let ok = nodes > 0 && ends_in > 0;
        reply(if ok { 200 } else { 503 }, &serde_json::json!({"ok": ok, "servers": nodes, "of": self.list.nodes.len(), "free": free, "list_ends_in_s": ends_in}))
    }

    fn beat(&self, signed: &Signed, body: &[u8], now_s: u64) -> Reply {
        let Some(node) = self.list.node(&signed.device) else {
            return refused(401, "unknown_device", "This machine is not on the list of servers.");
        };
        let time: u64 = signed.time.parse().unwrap_or(0);
        if time.abs_diff(now_s) > SILENT_S {
            return refused(401, "stale", "The clock of this machine is off.");
        }
        let message = signed_message("POST", "/v1/beat", time, body);
        if !node.key.signed(DOMAIN_BEAT, &message, &signed.signature, now_s) {
            return refused(401, "bad_signature", "The signature of the request does not verify.");
        }
        let Ok(beat) = serde_json::from_slice::<Beat>(body) else {
            return refused(400, "bad_request", "The request does not read.");
        };
        let mut state = self.state();
        // An older one that comes late, or once more, says nothing new.
        if state.seen.get(&node.id).is_none_or(|s| s.at < time) {
            state.seen.insert(node.id.clone(), Seen { free: beat.free.min(node.cores), at: time });
            for placed in state.placed.values_mut().filter(|p| p.node == node.id) {
                placed.counted = true;
            }
        }
        reply(200, &serde_json::json!({"ok": true}))
    }

    /// A free server of `class` for the job `job` of `device`, and its place taken; the one it has already, if it has.
    fn place(&self, device: &str, job: &str, class: &str, now_s: u64) -> Result<String, Reply> {
        let mut state = self.state();
        state.placed.retain(|_, p| p.until > now_s);
        let runs = {
            if state.runs.len() >= MAX_KEPT {
                state.runs.retain(|_, times| times.back().is_some_and(|t| now_s.saturating_sub(*t) < 60));
            }
            let times = state.runs.entry(device.to_string()).or_default();
            times.retain(|t| now_s.saturating_sub(*t) < 60);
            times.push_back(now_s);
            times.len()
        };
        if runs > RUNS_PER_MINUTE || state.placed.len() >= MAX_KEPT {
            return Err(refused(429, "too_many_requests", "Too many jobs in this minute. Send this one again in a minute."));
        }
        let job = (device.to_string(), job.to_string());
        if let Some(placed) = state.placed.get(&job) {
            return Ok(placed.node.clone());
        }
        let mut best: Option<(u32, String)> = None;
        for node in self.list.nodes.iter().filter(|n| n.class == class) {
            let Some(seen) = state.seen.get(&node.id).filter(|s| now_s.saturating_sub(s.at) <= SILENT_S) else {
                continue;
            };
            let waiting = state.placed.values().filter(|p| p.node == node.id && !p.counted).count();
            let free = seen.free.saturating_sub(u32::try_from(waiting).unwrap_or(u32::MAX));
            if free > 0 && best.as_ref().is_none_or(|(most, _)| free > *most) {
                best = Some((free, node.id.clone()));
            }
        }
        let Some((_, node)) = best else {
            return Err(refused(503, "no_free_server", "No server is free right now. Nothing was charged."));
        };
        state.placed.insert(job, Placed { node: node.clone(), until: now_s + VALID_S, counted: false });
        Ok(node)
    }

    fn forget(&self, device: &str, job: &str) {
        self.state().placed.remove(&(device.to_string(), job.to_string()));
    }

    fn run(&self, up: &dyn Upstream, signed: &Signed, body: &[u8], now_s: u64) -> Reply {
        if now_s >= self.list.expires_at {
            return refused(503, "closed", "The hosted network is closed for a moment.");
        }
        let bad = || refused(400, "bad_request", "The request does not read.");
        let Ok(asked) = serde_json::from_slice::<PlaceRequest>(body) else {
            return bad();
        };
        let Ok(hold) = serde_json::from_str::<HoldRequest>(&asked.hold) else {
            return bad();
        };
        if !is_spec_digest(&asked.spec) || !is_device_id(&signed.device) || signed.signature.is_empty() {
            return bad();
        }
        if !self.list.nodes.iter().any(|n| n.class == hold.class) {
            return refused(400, "no_such_class", "There is no server of this kind.");
        }
        let node = match self.place(&signed.device, &hold.job, &hold.class, now_s) {
            Ok(node) => node,
            Err(why) => return why,
        };
        let answered = up.hold(signed, &asked.hold);
        let (status, text) = match answered {
            Ok(answer) => answer,
            Err(_) => {
                self.forget(&signed.device, &hold.job);
                return refused(502, "no_answer", "The token server does not answer. Send the job again.");
            }
        };
        if !(200..300).contains(&status) {
            self.forget(&signed.device, &hold.job);
            // Its own refusal, word for word: the balance, the limit.
            return match serde_json::from_slice::<CreditsRefusal>(&text) {
                Ok(why) => reply(status, &why),
                Err(_) => refused(502, "no_answer", "The token server does not answer. Send the job again."),
            };
        }
        let granted = serde_json::from_slice::<HoldAnswer>(&text).ok().filter(|granted| {
            Ticket::open(&granted.ticket, &granted.signature, self.list.ticket.suite, &self.list.ticket.keys, now_s)
                .is_some_and(|t| t.hold == granted.hold && t.class == hold.class)
        });
        let Some(granted) = granted else {
            self.forget(&signed.device, &hold.job);
            return refused(502, "bad_ticket", "The token server's ticket does not verify.");
        };
        let placement = Placement {
            hold: granted.hold.clone(),
            spec: asked.spec,
            device: signed.device.clone(),
            node: node.clone(),
            expires_at: (now_s + VALID_S).min(granted.expires_at),
        };
        match placement.sign(&self.key, now_s) {
            Ok((placement, placement_signature)) => {
                reply(200, &PlaceAnswer { hold: granted, node, placement, placement_signature })
            }
            Err(_) => refused(500, "internal", "The entry could not sign. Send the job again."),
        }
    }
}

/// The three headers of a request, by `header`.
#[must_use]
pub fn signed_of(header: &dyn Fn(&str) -> Option<String>) -> Signed {
    let read = |name: &str| header(name).unwrap_or_default();
    Signed { device: read(DEVICE_HEADER), time: read(TIME_HEADER), signature: read(SIGNATURE_HEADER) }
}

#[cfg(test)]
#[path = "entry_test.rs"]
mod tests;
