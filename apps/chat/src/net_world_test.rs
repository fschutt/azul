//! Several devices, a meeting service and the connections between them, all in memory with a stepped clock: the real `Net` of each
//! device, the rules of the real service (`cf-workers/meet` of azul-apps) for the requests they send, and connections that can be cut,
//! fall asleep, or never come about.

use std::collections::{BTreeMap, BTreeSet};

use azul_chat_core::space::{chat_link, Space, SpaceKind};
use azul_room_core::{
    chatroom::Changes,
    crypto::{self, random_id, Identity, Invite, SignedRequest, ID_ALPHABET, ID_LEN},
    entry::Entry,
};
use serde_json::{json, Value};

use super::super::{Job, Net, What};

pub(super) const START: u64 = 1_800_000_000_000;
const SERVER: &str = "https://meet.example";

#[derive(Default)]
struct Room {
    invite_key: String,
    rev: u64,
    /// By device: the record, and up to which message the device has stored the room.
    members: BTreeMap<String, (Value, u64)>,
    keys: Vec<Value>,
    messages: Vec<Value>,
    peers: BTreeMap<String, Peer>,
}

#[derive(Clone)]
struct Peer {
    ticket: String,
    device: String,
    sig: String,
    asked_at: u64,
    until: u64,
}

/// The meeting service.
#[derive(Default)]
pub(super) struct Service {
    rooms: BTreeMap<String, Room>,
    seq: u64,
    /// It knows `POST /sync`.
    pub knows_sync: bool,
    pub down: bool,
    /// How many messages were ever posted.
    pub posted: usize,
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_string()
}

fn newer(list: &[Value], than: u64) -> Vec<Value> {
    list.iter().filter(|m| m["seq"].as_u64().unwrap_or(0) > than).cloned().collect()
}

impl Service {
    /// How many messages it keeps now.
    pub(super) fn kept(&self) -> usize {
        self.rooms.values().map(|r| r.messages.len()).sum()
    }

    fn sync(&self, id: &str, device: &str, after: u64, keys_after: u64, known: Option<u64>, now: u64) -> Value {
        let room = &self.rooms[id];
        let keys: Vec<Value> = newer(&room.keys, keys_after).into_iter().filter(|k| k["recipient"] == device).collect();
        let messages = newer(&room.messages, after);
        let last = |list: &[Value], or: u64| list.last().and_then(|v| v["seq"].as_u64()).unwrap_or(or);
        let mut out = json!({
            "room": { "room": id, "code": "", "invite_key": room.invite_key, "kind": "chat" },
            "now": now, "members_rev": room.rev, "epoch": room.keys.iter().filter_map(|k| k["epoch"].as_u64()).max().unwrap_or(0),
            "keys_next": last(&keys, keys_after), "next": last(&messages, after), "more": false,
        });
        out["keys"] = json!(keys);
        out["messages"] = json!(messages);
        if known != Some(room.rev) {
            out["members"] = room.members.values().map(|(m, _)| m.clone()).collect();
            out["left"] = json!([]);
        }
        out
    }

    /// Who is in `id`, without `own`.
    fn peers(&self, id: &str, own: &str, now: u64) -> Vec<Value> {
        let live = self.rooms[id].peers.iter().filter(|(node, p)| node.as_str() != own && p.until > now);
        live.map(|(node, p)| json!({ "node_id": node, "ticket": p.ticket, "device": p.device, "sig": p.sig, "chat_only": true, "recent": now - p.asked_at < 300_000 })).collect()
    }

    /// `POST /sync`: the answer when something is new, or when `last` says that the time is over.
    fn watch(&mut self, device: &str, body: &Value, now: u64, first: bool, last: bool) -> Option<String> {
        let own = text(&body["node"], "node_id");
        let stay = 1_000 * body["stay"].as_u64().unwrap_or(0).max(body["wait"].as_u64().unwrap_or(0) + 60).max(120);
        let mut refused = serde_json::Map::new();
        let mut news = Vec::new();
        for ask in body["rooms"].as_array()? {
            let id = text(ask, "room");
            let Some(room) = self.rooms.get_mut(&id) else {
                news.push(json!({ "room": id, "status": 404 }));
                continue;
            };
            if first && !own.is_empty() {
                let known = room.peers.get(&own).filter(|p| p.until > now).cloned();
                match (&ask["announce"], known) {
                    (Value::Bool(true), Some(p)) => {
                        room.peers.insert(own.clone(), Peer { asked_at: now, until: p.until.max(now + stay), ..p });
                    }
                    (Value::Bool(true), None) => {
                        refused.insert(id.clone(), json!("not_announced"));
                    }
                    (Value::String(sig), _) if room.members.contains_key(device) => {
                        let ticket = text(&body["node"], "ticket");
                        room.peers.insert(own.clone(), Peer { ticket, device: device.to_string(), sig: sig.clone(), asked_at: now, until: now + stay });
                    }
                    (Value::String(_), _) => {
                        refused.insert(id.clone(), json!("not_a_member"));
                    }
                    _ => {}
                }
                if let (Some(stored), Some(member)) = (ask["stored"].as_u64(), room.members.get_mut(device)) {
                    member.1 = member.1.max(stored);
                    let everywhere = room.members.values().map(|(_, stored)| *stored).min().unwrap_or(0);
                    room.messages.retain(|m| m["seq"].as_u64().unwrap_or(0) > everywhere);
                }
            }
            let known = ask["members_rev"].as_u64();
            let (after, keys_after) = (ask["after"].as_u64().unwrap_or(0), ask["keys_after"].as_u64().unwrap_or(0));
            let sync = self.sync(&id, device, after, keys_after, known, now);
            let peers = self.peers(&id, &own, now);
            let tag = if peers.is_empty() { String::new() } else { format!("{:x}", peers.iter().map(Value::to_string).collect::<String>().bytes().fold(7_u64, |h, b| h.wrapping_mul(31).wrapping_add(u64::from(b)))) };
            let unread = known != Some(self.rooms[&id].rev) || !sync["keys"].as_array()?.is_empty() || !sync["messages"].as_array()?.is_empty();
            if !unread && tag == text(ask, "peers") {
                continue;
            }
            let mut entry = json!({ "room": id, "status": 200, "peers": peers, "peers_tag": tag });
            if unread {
                entry["sync"] = sync;
            }
            news.push(entry);
        }
        let more = news.len() > 5;
        news.truncate(5);
        (last || !news.is_empty() || !refused.is_empty()).then(|| json!({ "now": now, "rooms": news, "refused": refused, "more": more }).to_string())
    }

    /// Whether a signed request is signed for this service, as the service itself looks at it. One without a signature is not looked at.
    fn signature_holds(job: &Job) -> bool {
        let [(_, device), (_, ts), (_, sig)] = job.headers.as_slice() else {
            return job.headers.is_empty();
        };
        let address = job.url.strip_prefix(SERVER).expect("our service");
        let path = address.split('?').next().unwrap_or_default();
        let ts = ts.parse().expect("a time");
        crypto::verify(device, sig, &SignedRequest { server: SERVER, method: job.method, path, ts, body: &job.body }.text())
    }

    /// The answer to any other request.
    fn answer(&mut self, job: &Job, now: u64) -> (u16, String) {
        let device = job.headers.first().map(|h| h.1.clone()).unwrap_or_default();
        let body: Value = serde_json::from_slice(&job.body).unwrap_or(Value::Null);
        let path = job.url.strip_prefix(SERVER).expect("our service");
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let query: BTreeMap<&str, &str> = query.split('&').filter_map(|kv| kv.split_once('=')).collect();
        let number = |key: &str| query.get(key).and_then(|v| v.parse::<u64>().ok());
        let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
        let ok = |status: u16, v: Value| (status, v.to_string());
        if let ("POST", ["rooms"]) = (job.method, parts.as_slice()) {
            let room = self.rooms.entry(text(&body, "room")).or_default();
            room.invite_key = text(&body, "invite_key");
            return ok(201, json!({}));
        }
        let id = parts.get(1).copied().unwrap_or_default();
        if !self.rooms.contains_key(id) {
            return ok(404, json!({ "error": "not_found" }));
        }
        if let ("GET", ["rooms", _, "sync"]) = (job.method, parts.as_slice()) {
            return ok(200, self.sync(id, query["for"], number("after").unwrap_or(0), number("keys_after").unwrap_or(0), number("members_rev"), now));
        }
        if let ("GET", ["rooms", _, "peers"]) = (job.method, parts.as_slice()) {
            return ok(200, json!({ "peers": self.peers(id, query.get("except").copied().unwrap_or_default(), now) }));
        }
        let room = self.rooms.get_mut(id).expect("looked up");
        match (job.method, parts.as_slice()) {
            ("PUT", ["rooms", _, "members", who]) => {
                let mut record = body;
                record["device"] = json!(who);
                record["state"] = json!("member");
                let stored = room.members.get(*who).map_or(0, |(_, stored)| *stored);
                room.members.insert(who.to_string(), (record, stored));
                room.rev += 1;
                ok(200, json!({ "state": "member", "members_rev": room.rev }))
            }
            ("POST", ["rooms", _, "keys"]) => {
                for copy in body["envelopes"].as_array().into_iter().flatten() {
                    self.seq += 1;
                    let mut key = json!({ "seq": self.seq, "sender": device, "recipient": copy["recipient"], "sealed": copy["sealed"] });
                    for field in ["key_id", "epoch", "members", "sig"] {
                        key[field] = body[field].clone();
                    }
                    room.keys.push(key);
                }
                ok(201, json!({}))
            }
            ("POST", ["rooms", _, "messages"]) => {
                self.seq += 1;
                self.posted += 1;
                let mut message = body;
                message["seq"] = json!(self.seq);
                message["sender"] = json!(device);
                room.messages.push(message);
                ok(201, json!({ "seq": self.seq }))
            }
            ("POST", ["rooms", _, "peers"]) => {
                let peer = Peer { ticket: text(&body, "ticket"), device, sig: text(&body, "sig"), asked_at: now, until: now + 120_000 };
                room.peers.insert(text(&body, "node_id"), peer);
                ok(200, json!({}))
            }
            ("DELETE", ["rooms", _, "peers", node]) => {
                room.peers.remove(*node);
                ok(200, json!({}))
            }
            other => panic!("the service does not know {other:?}"),
        }
    }
}

/// A device: its `Net`, what it has on its disk, and what it asked the service.
pub(super) struct Device {
    pub net: Net,
    pub me: Identity,
    node: String,
    /// The app runs.
    pub on: bool,
    /// The app runs and hears nothing: a phone in a pocket. Its connections look alive to the others for a while.
    pub asleep: bool,
    pub front: bool,
    pub requests: BTreeMap<String, usize>,
    pub texts: Vec<String>,
    /// Records written here that are not everywhere yet, as the store keeps them for the next start.
    unsent: Vec<(String, String, Entry)>,
}

impl Device {
    pub(super) fn count(&self) -> usize {
        self.requests.values().sum()
    }
}

struct Wire {
    handle: u64,
    ends: [usize; 2],
    /// When it broke without a word: both ends notice after a while.
    dead_since: Option<u64>,
}

struct Held {
    device: usize,
    job: Job,
    look_at: u64,
    end: u64,
}

pub(super) struct World {
    pub now: u64,
    pub service: Service,
    pub devices: Vec<Device>,
    pub spaces: Vec<Space>,
    wires: Vec<Wire>,
    handles: u64,
    /// Pairs of devices that cannot reach each other.
    pub apart: BTreeSet<(usize, usize)>,
    held: Vec<Held>,
}

/// The ids of the devices and the conversations. Of the devices that are connected the one with the lowest id asks the service, and the
/// ids say when each one looks by itself: how many requests a day has depends on them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ids {
    Random,
    /// The same ones in every run; device 0 has the lowest of the devices.
    FirstIsLowest,
    /// The same ones in every run; device 0 has the highest of the devices.
    FirstIsHighest,
}

impl Ids {
    fn of_conversation(self, i: usize) -> String {
        match self {
            Ids::Random => random_id().expect("random"),
            Ids::FirstIsLowest | Ids::FirstIsHighest => {
                (0..ID_LEN).map(|at| char::from(ID_ALPHABET[(at * at + 7 * at * (i + 1) + 11 * i) % ID_ALPHABET.len()])).collect()
            }
        }
    }

    fn of_devices(self, people: usize) -> Vec<Identity> {
        let mut devices: Vec<Identity> = (0..people)
            .map(|i| match self {
                Ids::Random => Identity::generate(),
                Ids::FirstIsLowest | Ids::FirstIsHighest => Identity::from_seed_v2([u8::try_from(i + 1).expect("few people"); 32]),
            })
            .collect::<Result<_, _>>()
            .expect("identities");
        match self {
            Ids::Random => {}
            Ids::FirstIsLowest => devices.sort_by(|a, b| a.device().cmp(b.device())),
            Ids::FirstIsHighest => devices.sort_by(|a, b| b.device().cmp(a.device())),
        }
        devices
    }
}

/// How long the ends of a connection believe that it is alive.
const IDLE_MS: u64 = 30_000;

impl World {
    /// `people` devices, all of them in `rooms` conversations.
    pub(super) fn new(people: usize, rooms: usize, knows_sync: bool) -> World {
        World::with_ids(people, rooms, knows_sync, Ids::Random)
    }

    /// [`World::new`] with these ids.
    pub(super) fn with_ids(people: usize, rooms: usize, knows_sync: bool, ids: Ids) -> World {
        let spaces: Vec<Space> = (0..rooms)
            .map(|i| {
                let id = ids.of_conversation(i);
                let mut space = Space::new(&id, SpaceKind::Channel, &format!("c{i}"));
                space.link = chat_link(&id, Invite::generate(&id).expect("invite").secret());
                space
            })
            .collect();
        let mut world = World { now: START, service: Service { knows_sync, ..Service::default() }, devices: Vec::new(), spaces, wires: Vec::new(), handles: 0, apart: BTreeSet::new(), held: Vec::new() };
        for (i, me) in ids.of_devices(people).into_iter().enumerate() {
            world.devices.push(Device {
                net: Net::new(SERVER),
                me,
                node: format!("node-{i}"),
                on: false,
                asleep: false,
                front: false,
                requests: BTreeMap::new(),
                texts: Vec::new(),
                unsent: Vec::new(),
            });
            world.start(i, i == 0);
            world.run(3_000, 250);
        }
        world
    }

    /// One more device, with the link of every conversation.
    pub(super) fn add(&mut self, mut device: Device) {
        let i = self.devices.len();
        device.node = format!("node-{i}");
        self.devices.push(device);
        self.start(i, false);
    }

    /// The app of device `i` starts: nothing is left of its last run but the disk.
    pub(super) fn start(&mut self, i: usize, fresh: bool) {
        let d = &mut self.devices[i];
        d.net = Net::new(SERVER);
        d.on = true;
        d.asleep = false;
        d.net.peer_bound(&d.node);
        d.net.peer_ready(&format!("ticket-{i}"));
        for space in &self.spaces {
            d.net.track(space, &format!("P{i}"), fresh, self.now);
        }
        for (room, id, entry) in &d.unsent {
            if let Some(slot) = d.net.slots.get_mut(room) {
                slot.chat.requeue(id, entry.clone());
            }
        }
    }

    /// The app of device `i` ends. Its connections end with it.
    pub(super) fn stop(&mut self, i: usize) {
        self.devices[i].on = false;
        self.held.retain(|h| h.device != i);
        self.cut(|ends| ends.contains(&i));
    }

    /// The connections that `which` names end, and both ends hear of it.
    pub(super) fn cut(&mut self, which: impl Fn(&[usize; 2]) -> bool) {
        let (gone, left): (Vec<Wire>, Vec<Wire>) = std::mem::take(&mut self.wires).into_iter().partition(|w| which(&w.ends));
        self.wires = left;
        for wire in gone {
            for end in wire.ends {
                self.devices[end].net.peer_disconnected(wire.handle);
            }
        }
    }

    /// Device `i` falls asleep: whatever is sent to it is lost, and nobody is told.
    pub(super) fn sleep(&mut self, i: usize) {
        self.devices[i].asleep = true;
        self.held.retain(|h| h.device != i);
        let now = self.now;
        self.wires.iter_mut().filter(|w| w.ends.contains(&i)).for_each(|w| w.dead_since = Some(now));
    }

    pub(super) fn wake(&mut self, i: usize) {
        self.devices[i].asleep = false;
    }

    /// Device `i` writes `text` in conversation `room`.
    pub(super) fn say(&mut self, i: usize, room: usize, text: &str) {
        let key = self.spaces[room].id.clone();
        let d = &mut self.devices[i];
        let listed = d.net.send(&key, &d.me, Entry::message(text, None, 0), self.now).expect("a member writes");
        d.unsent.push((key, listed.id, listed.entry));
        d.texts.push(text.to_string());
    }

    /// Whether every device has each of `texts` exactly once.
    pub(super) fn everybody_has(&self, texts: &[&str]) -> bool {
        self.devices.iter().all(|d| texts.iter().all(|t| d.texts.iter().filter(|have| have == t).count() == 1))
    }

    pub(super) fn connected(&self, a: usize, b: usize) -> bool {
        self.wires.iter().any(|w| w.dead_since.is_none() && w.ends.contains(&a) && w.ends.contains(&b))
    }

    /// The changes of an answer or of a message, as engine.rs applies them: onto the disk, then the word to the service.
    fn apply(d: &mut Device, room: &str, changes: &Changes) {
        for entry in &changes.entries {
            if !entry.mine {
                d.texts.push(entry.entry.text.clone());
            }
        }
        d.net.stored(room, true);
    }

    /// Lets `ms` pass in steps of `tick`.
    pub(super) fn run(&mut self, ms: u64, tick: u64) {
        let end = self.now + ms;
        while self.now < end {
            self.now += tick;
            self.step();
        }
    }

    fn step(&mut self) {
        let now = self.now;
        let dead: Vec<u64> = self.wires.iter().filter(|w| w.dead_since.is_some_and(|at| now - at >= IDLE_MS)).map(|w| w.handle).collect();
        self.wires.iter().filter(|w| dead.contains(&w.handle)).for_each(|w| {
            for end in w.ends.into_iter().filter(|e| !self.devices[*e].asleep).collect::<Vec<_>>() {
                self.devices[end].net.peer_disconnected(w.handle);
            }
        });
        self.wires.retain(|w| !dead.contains(&w.handle));
        for i in 0..self.devices.len() {
            if self.devices[i].on && !self.devices[i].asleep {
                self.requests(i);
                self.talk(i);
            }
        }
        for held in std::mem::take(&mut self.held) {
            if now < held.look_at {
                self.held.push(held);
                continue;
            }
            self.look(held, false);
        }
    }

    /// The requests device `i` sends now, and their answers.
    fn requests(&mut self, i: usize) {
        let d = &mut self.devices[i];
        d.net.set_front(d.front);
        let open = self.spaces[0].id.clone();
        for job in d.net.jobs(&d.me, self.now, Some(&open)) {
            let name = format!("{:?}", job.what);
            let name = name.split('(').next().unwrap_or_default().to_string();
            let name = if name == "Call" { job.url.rsplit('/').next().unwrap_or_default().split('?').next().unwrap_or_default().to_string() } else { name };
            assert!(Service::signature_holds(&job), "{name}: signed for another service or with another text");
            *self.devices[i].requests.entry(name).or_default() += 1;
            if self.service.down {
                self.deliver(i, &job, None, "");
            } else if let What::Watch(_) = job.what {
                if self.service.knows_sync {
                    let wait = serde_json::from_slice::<Value>(&job.body).expect("json")["wait"].as_u64().expect("a wait");
                    let held = Held { device: i, look_at: self.now, end: self.now + wait * 1_000, job };
                    self.look(held, true);
                } else {
                    self.deliver(i, &job, Some(404), "{\"error\":\"not_found\"}");
                }
            } else {
                let (status, body) = self.service.answer(&job, self.now);
                self.deliver(i, &job, Some(status), &body);
            }
        }
    }

    /// The service looks after a held request: it is answered, or held on.
    fn look(&mut self, mut held: Held, first: bool) {
        let body: Value = serde_json::from_slice(&held.job.body).expect("json");
        match self.service.watch(&text(&body, "device"), &body, self.now, first, self.now >= held.end) {
            Some(answer) => self.deliver(held.device, &held.job, Some(200), &answer),
            None => {
                held.look_at = (self.now + if body["front"] == json!(true) { 2_000 } else { 15_000 }).min(held.end);
                self.held.push(held);
            }
        }
    }

    fn deliver(&mut self, i: usize, job: &Job, status: Option<u16>, body: &str) {
        let d = &mut self.devices[i];
        for (room, changes) in d.net.answered(&d.me, &job.room, &job.what, status, body, self.now) {
            Self::apply(d, &room, &changes);
        }
        Self::settle(d);
    }

    fn settle(d: &mut Device) {
        let net = &d.net;
        d.unsent.retain(|(room, id, _)| net.is_waiting(room, id));
    }

    /// The connections of device `i`: dials, hangups, and what goes over them.
    fn talk(&mut self, i: usize) {
        for dial in self.devices[i].net.take_dials() {
            let Some(j) = self.devices.iter().position(|d| d.node == dial.node_id) else { continue };
            let apart = self.apart.contains(&(i, j)) || self.apart.contains(&(j, i));
            if apart || !self.devices[j].on || self.devices[j].asleep {
                continue;
            }
            self.handles += 1;
            self.wires.push(Wire { handle: self.handles, ends: [i, j], dead_since: None });
            for (end, other) in [(i, j), (j, i)] {
                let node = self.devices[other].node.clone();
                self.devices[end].net.peer_connected(self.handles, &node, self.now);
            }
        }
        for handle in self.devices[i].net.take_hangups() {
            self.cut_handle(handle);
        }
        let d = &mut self.devices[i];
        let now = self.now;
        let said = d.net.peer_flush(&d.me).into_iter().chain(d.net.duty_out(now));
        let mut out: Vec<(usize, u64, Vec<u8>)> = said.map(|o| (i, o.handle, o.bytes)).collect();
        while let Some((from, handle, bytes)) = out.pop() {
            let Some(wire) = self.wires.iter().find(|w| w.handle == handle && w.dead_since.is_none()) else { continue };
            let to = if wire.ends[0] == from { wire.ends[1] } else { wire.ends[0] };
            let d = &mut self.devices[to];
            if d.net.duty_in(handle, &bytes, now) {
                continue;
            }
            let incoming = d.net.peer_message(&d.me, handle, &bytes, now);
            out.extend(incoming.out.into_iter().map(|o| (to, o.handle, o.bytes)));
            if let Some((room, changes)) = &incoming.changed {
                Self::apply(d, room, changes);
            }
            Self::settle(d);
            if incoming.held.is_some_and(|room| d.net.keeps(&room)) {
                out.extend(incoming.got.into_iter().map(|o| (to, o.handle, o.bytes)));
            }
        }
    }

    fn cut_handle(&mut self, handle: u64) {
        let Some(at) = self.wires.iter().position(|w| w.handle == handle) else { return };
        let wire = self.wires.remove(at);
        for end in wire.ends {
            self.devices[end].net.peer_disconnected(handle);
        }
    }
}
