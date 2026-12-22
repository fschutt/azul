//! Peer to peer fast mode, without a window: which devices a conversation connects to, and what travels over those connections.
//!
//! The meeting service stays the baseline: it carries every record and introduces the devices. On top of it each device announces its
//! chat-only iroh ticket on the rendezvous of every conversation it keeps up to date (`POST /rooms/<room>/peers`, signed by the device as
//! a call's announcement is), reads who else is there, and connects to the members online. The lower node id dials, so two devices that
//! find each other in the same read open one connection, not two. Over a connection only this conversation's chat travels: each record
//! this device writes goes to every device connected for the conversation, a record that was new to a device is passed on to the others,
//! and two devices that meet tell each other which records they hold (`ChatHave`) and send what the other lacks. Messages arrive in
//! tens of milliseconds, and a conversation whose members are all connected is read from the service only as a safety net.
//!
//! [`Links`] is the plain bookkeeping (no room, no window). `Net` (net.rs) joins it to the conversations' rooms: it signs the
//! announcements, checks who announced, opens the records. `peer_link.rs` runs the iroh endpoint and hands its events here.

use std::collections::{BTreeMap, BTreeSet};

use azul_chat_core::limits::MAX_PEER_CONNECTIONS;
use azul_room_core::{
    chatroom::{Changes, ChatHave, ChatRecord, Membership},
    crypto::Identity,
    routing,
};

use super::{Job, Net, What};

/// The protocol name of AzChat's connections (AzMeet's calls use their own: the two never meet).
pub(crate) const ALPN: &str = "azchat/1";
/// How often a device announces its ticket again (the service forgets one after two minutes).
pub(crate) const ANNOUNCE_EVERY_MS: u64 = 20_000;
/// How long after a failed announcement the next one is tried (ms).
const ANNOUNCE_RETRY_MS: u64 = 5_000;
/// How often the open conversation's rendezvous is read (ms).
pub(crate) const POLL_OPEN_MS: u64 = 3_000;
/// How often the other conversations' rendezvous are read (ms).
pub(crate) const POLL_IDLE_MS: u64 = 15_000;
/// How often a conversation is read from the service once every member is connected (ms): a safety net.
pub(crate) const LINKED_SYNC_MS: u64 = 30_000;
/// How long a dial may go unanswered before the same device is dialed again (ms).
pub(crate) const REDIAL_MS: u64 = 15_000;
/// How long a connection may wait for its device's announcement to be read (ms).
pub(crate) const PENDING_MS: u64 = 30_000;
/// The most connections that wait for an announcement at one time.
const MAX_PENDING: usize = 16;
/// How long it is remembered when a device was last listed (ms).
const SEEN_FOR_MS: u64 = 600_000;
/// The most devices one answer of the service lists that are looked at.
const MAX_LISTED: usize = 200;

/// Where the iroh endpoint may relay when no direct path exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Relay {
    Off,
    /// The public relays of n0.
    Default,
    /// The relay at this address.
    Custom(String),
}

/// The host of an address: `https://meet.example:8443/x` is `meet.example`, `http://[::1]:3000` is `::1`.
pub(crate) fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    if let Some(inner) = authority.strip_prefix('[') {
        return inner.split(']').next().unwrap_or_default();
    }
    authority.split(':').next().unwrap_or_default()
}

/// The relay setting that counts: a profile's plain `default` does not (a meeting service on this computer is a local test that must
/// not reach a public relay; one elsewhere gets the public relays anyway).
pub(crate) fn shared_relay(value: Option<&str>, from_profile: bool) -> Option<&str> {
    let value = value?;
    if from_profile && value.trim().eq_ignore_ascii_case("default") {
        return None;
    }
    Some(value)
}

/// The relays the endpoint uses: what the setting says (`off`, `default` or a relay's address), else none for a meeting service on this
/// computer (a local test) and the public relays for any other (the devices are on different networks).
pub(crate) fn relay_for(setting: Option<&str>, server: &str) -> Relay {
    match setting.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) if s.eq_ignore_ascii_case("off") || s == "0" => Relay::Off,
        Some(s) if s.eq_ignore_ascii_case("default") || s == "1" => Relay::Default,
        Some(url) => Relay::Custom(url.to_string()),
        None => {
            let host = host_of(server);
            if host.eq_ignore_ascii_case("localhost") || host == "::1" || host.starts_with("127.") {
                Relay::Off
            } else {
                Relay::Default
            }
        }
    }
}

/// A device the service lists on a conversation's rendezvous.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Listed {
    pub node_id: String,
    pub ticket: String,
    /// The device that signed the announcement, and its signature.
    pub device: Option<String>,
    pub sig: Option<String>,
    /// The device keeps only the chat (never a call's media).
    pub chat_only: bool,
}

/// A listed device whose announcement a member of the conversation signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Verified {
    pub node_id: String,
    pub ticket: String,
    /// The member's device key.
    pub device: String,
}

/// The devices of an answer of `GET /rooms/<room>/peers`: `{"peers":[{"node_id","ticket","device","sig","chat_only"}]}`.
pub(crate) fn parse_peers(body: &str) -> Vec<Listed> {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let text = |p: &serde_json::Value, key: &str| p.get(key).and_then(|v| v.as_str()).map(str::to_string);
    json.get("peers")
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .take(MAX_LISTED)
                .filter_map(|p| {
                    Some(Listed {
                        node_id: text(p, "node_id").filter(|v| !v.is_empty())?,
                        ticket: text(p, "ticket").filter(|v| !v.is_empty())?,
                        device: text(p, "device"),
                        sig: text(p, "sig"),
                        chat_only: p.get("chat_only").and_then(|v| v.as_bool()).unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Whether the device `me` dials `other`: the lower node id dials, the higher one waits.
pub(crate) fn dials(me: &str, other: &str) -> bool {
    !me.is_empty() && me < other
}

/// The devices to dial now: those `me` dials that are not connected, and that were never dialed, moved to a new ticket since, or have
/// not answered for [`REDIAL_MS`].
pub(crate) fn plan_dials(
    me: &str,
    peers: &[Verified],
    connected: &BTreeSet<String>,
    dialed: &BTreeMap<String, (String, u64)>,
    now: u64,
) -> Vec<Verified> {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut plan = Vec::new();
    for p in peers {
        if !seen.insert(p.node_id.as_str()) || !dials(me, &p.node_id) || connected.contains(&p.node_id) {
            continue;
        }
        let due = match dialed.get(&p.node_id) {
            None => true,
            Some((ticket, at)) => *ticket != p.ticket || now.saturating_sub(*at) >= REDIAL_MS,
        };
        if due {
            plan.push(p.clone());
        }
    }
    plan
}

/// A conversation a connection carries. Two people who share several conversations (the channels of a team) have one connection and an
/// entry here for each conversation: for each of them a member signed that the device is theirs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Conn {
    pub handle: u64,
    pub node_id: String,
    /// The conversation (the key of its slot).
    pub room: String,
    /// The member's device key.
    pub device: String,
    /// The device was told which records of the conversation this one holds.
    pub have_sent: bool,
    /// It was told a second time: the first list came before it knew this device for the conversation.
    pub have_again: bool,
}

/// What a conversation's rendezvous needs next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Announce,
    Poll,
}

/// A conversation's presence on its rendezvous.
#[derive(Debug, Default)]
struct RoomLink {
    announced_at: Option<u64>,
    announced_ticket: String,
    polled_at: u64,
    /// No request before this time (after a failed announcement).
    retry_at: u64,
    /// A request of the rendezvous is on its way.
    busy: bool,
    dialed: BTreeMap<String, (String, u64)>,
}

/// A device that connected before its announcement was read.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Pending {
    handle: u64,
    node_id: String,
    since: u64,
}

/// What a new connection is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Arrived {
    /// A device that announced itself for this conversation.
    Chat(String),
    /// A device whose announcement has not been read yet: nothing goes to it and nothing it sends is taken until it is.
    Waiting,
    /// Nobody expects it, or the device is at its limit: it is let go.
    Refused,
}

/// A dial the endpoint is to make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Dial {
    pub node_id: String,
    pub ticket: String,
}

/// A message for a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Out {
    pub handle: u64,
    pub bytes: Vec<u8>,
}

/// What a message from a connection did.
#[derive(Debug, Default)]
pub(crate) struct Incoming {
    /// The conversation it changed and what changed (none: nothing in the window or the log).
    pub changed: Option<(String, Changes)>,
    /// The records of the message that were new here: 1, or 0. A record that waits for the key of its conversation counts, though it
    /// changes nothing in the window yet.
    pub took: usize,
    /// What goes out in answer or is passed on.
    pub out: Vec<Out>,
    /// A person writes just now: the conversation and their device.
    pub typing: Option<(String, String)>,
}

/// The connections of this device, by conversation.
#[derive(Debug, Default)]
pub(crate) struct Links {
    /// This device's iroh endpoint id and its ticket (empty until the endpoint is bound and ready).
    node: String,
    ticket: String,
    rooms: BTreeMap<String, RoomLink>,
    conns: Vec<Conn>,
    /// The devices that announced themselves: node id to the device key by conversation.
    known: BTreeMap<String, BTreeMap<String, String>>,
    /// When a device was last listed on a rendezvous, by its device key.
    seen: BTreeMap<String, u64>,
    pending: Vec<Pending>,
    /// Announcements to take off a rendezvous: (conversation, its room id, time to sign).
    leaving: Vec<(String, String, u64)>,
    dials: Vec<Dial>,
    hangups: Vec<u64>,
    /// A connection was refused for the limit and the person has not been told.
    capped: bool,
}

impl Links {
    /// The endpoint is bound: its id.
    pub(crate) fn bound(&mut self, node: &str) {
        self.node = node.to_string();
        self.ticket.clear();
    }

    /// The endpoint knows its addresses: its ticket.
    pub(crate) fn ready(&mut self, ticket: &str) {
        self.ticket = ticket.to_string();
    }

    pub(crate) fn node(&self) -> &str {
        &self.node
    }

    /// The endpoint is ready to be announced.
    pub(crate) fn announcing(&self) -> bool {
        !self.node.is_empty() && !self.ticket.is_empty()
    }

    /// The conversation's next request on its rendezvous, if one is due (one at a time per conversation). `open`: it is the one on
    /// screen; `all_linked`: every other member is connected, so it is read less often.
    pub(crate) fn next(&mut self, room: &str, now: u64, open: bool, all_linked: bool) -> Option<Step> {
        if !self.announcing() {
            return None;
        }
        let ticket = self.ticket.clone();
        let link = self.rooms.entry(room.to_string()).or_default();
        if link.busy || now < link.retry_at {
            return None;
        }
        let announce = link.announced_at.is_none_or(|at| now.saturating_sub(at) >= ANNOUNCE_EVERY_MS) || link.announced_ticket != ticket;
        if announce {
            link.busy = true;
            return Some(Step::Announce);
        }
        let every = if all_linked {
            LINKED_SYNC_MS
        } else if open {
            POLL_OPEN_MS
        } else {
            POLL_IDLE_MS
        };
        if now.saturating_sub(link.polled_at) >= every {
            link.polled_at = now;
            link.busy = true;
            return Some(Step::Poll);
        }
        None
    }

    /// The announcement was answered: taken (`ok`), or to be tried again after a wait.
    pub(crate) fn announced(&mut self, room: &str, ok: bool, now: u64) {
        let ticket = self.ticket.clone();
        let Some(link) = self.rooms.get_mut(room) else { return };
        link.busy = false;
        if ok {
            // The first announcement: who is there is read at once.
            if link.announced_at.is_none() {
                link.polled_at = 0;
            }
            link.announced_at = Some(now);
            link.announced_ticket = ticket;
        } else {
            link.announced_at = None;
            link.retry_at = now + ANNOUNCE_RETRY_MS;
        }
    }

    /// The rendezvous was read (`verified`: the devices a member of the conversation signed): they may connect for it, the connections
    /// that waited for them are taken, and the ones this device dials are dialed. A device that is no longer listed and not connected
    /// is not expected any more.
    pub(crate) fn listed(&mut self, room: &str, verified: &[Verified], now: u64) {
        if let Some(link) = self.rooms.get_mut(room) {
            link.busy = false;
        }
        let conns = &self.conns;
        self.known.retain(|node, rooms| {
            if !verified.iter().any(|p| p.node_id == *node) && !conns.iter().any(|c| c.node_id == *node && c.room == room) {
                rooms.remove(room);
            }
            !rooms.is_empty()
        });
        self.seen.retain(|_, at| now.saturating_sub(*at) < SEEN_FOR_MS);
        for p in verified.iter().filter(|p| p.node_id != self.node) {
            self.known.entry(p.node_id.clone()).or_default().insert(room.to_string(), p.device.clone());
            self.seen.insert(p.device.clone(), now);
        }
        let waiting: Vec<Pending> = self.pending.iter().filter(|p| self.known.contains_key(&p.node_id)).cloned().collect();
        self.pending.retain(|p| !self.known.contains_key(&p.node_id));
        for p in waiting {
            if !self.take(p.handle, &p.node_id) {
                self.hangups.push(p.handle);
            }
        }
        // a device that is connected for another conversation carries this one too from now on
        let linked: BTreeMap<String, u64> = self.conns.iter().map(|c| (c.node_id.clone(), c.handle)).collect();
        for p in verified {
            if let Some(handle) = linked.get(&p.node_id) {
                self.take(*handle, &p.node_id);
            }
        }
        let connected: BTreeSet<String> = self.conns.iter().map(|c| c.node_id.clone()).collect();
        let mut free = MAX_PEER_CONNECTIONS.saturating_sub(self.count());
        let Some(link) = self.rooms.get_mut(room) else { return };
        let plan = plan_dials(&self.node, verified, &connected, &link.dialed, now);
        for p in plan {
            if free == 0 {
                self.capped = true;
                break;
            }
            free -= 1;
            link.dialed.insert(p.node_id.clone(), (p.ticket.clone(), now));
            self.dials.push(Dial { node_id: p.node_id, ticket: p.ticket });
        }
    }

    /// The rendezvous could not be read: the next read comes at its time.
    pub(crate) fn unread(&mut self, room: &str) {
        if let Some(link) = self.rooms.get_mut(room) {
            link.busy = false;
        }
    }

    /// A device that announced itself is a connection of every conversation it did so for (once each). False: the limit.
    fn take(&mut self, handle: u64, node_id: &str) -> bool {
        let Some(rooms) = self.known.get(node_id).filter(|rooms| !rooms.is_empty()).cloned() else {
            return false;
        };
        if !self.conns.iter().any(|c| c.handle == handle) && self.count() >= MAX_PEER_CONNECTIONS {
            self.capped = true;
            return false;
        }
        for (room, device) in rooms {
            if !self.conns.iter().any(|c| c.handle == handle && c.room == room) {
                self.conns.push(Conn { handle, node_id: node_id.to_string(), room, device, have_sent: false, have_again: false });
            }
        }
        true
    }

    /// A connection came up (dialed or accepted).
    pub(crate) fn connected(&mut self, handle: u64, node_id: &str, now: u64) -> Arrived {
        if let Some(room) = self.known.get(node_id).and_then(|rooms| rooms.keys().next().cloned()) {
            return if self.take(handle, node_id) { Arrived::Chat(room) } else { Arrived::Refused };
        }
        if self.rooms.is_empty() || self.pending.len() >= MAX_PENDING {
            return Arrived::Refused;
        }
        if !self.pending.iter().any(|p| p.handle == handle) {
            self.pending.push(Pending { handle, node_id: node_id.to_string(), since: now });
        }
        Arrived::Waiting
    }

    /// A connection went. The (first) conversation it carried, if it carried one.
    pub(crate) fn disconnected(&mut self, handle: u64) -> Option<Conn> {
        self.pending.retain(|p| p.handle != handle);
        let (gone, left): (Vec<Conn>, Vec<Conn>) = std::mem::take(&mut self.conns).into_iter().partition(|c| c.handle == handle);
        self.conns = left;
        // Dialed again on the next read if it is still listed.
        for conn in &gone {
            if let Some(link) = self.rooms.get_mut(&conn.room) {
                link.dialed.remove(&conn.node_id);
            }
        }
        gone.into_iter().next()
    }

    /// The connections that waited too long for their announcement are let go.
    pub(crate) fn expire(&mut self, now: u64) {
        let late: Vec<u64> = self.pending.iter().filter(|p| now.saturating_sub(p.since) >= PENDING_MS).map(|p| p.handle).collect();
        self.pending.retain(|p| now.saturating_sub(p.since) < PENDING_MS);
        self.hangups.extend(late);
    }

    /// The conversation is no longer kept up to date: nobody connects for it, and the connections that carried nothing else end.
    pub(crate) fn forget(&mut self, room: &str) {
        self.rooms.remove(room);
        let carried: Vec<u64> = self.conns.iter().filter(|c| c.room == room).map(|c| c.handle).collect();
        self.conns.retain(|c| c.room != room);
        self.hangups.extend(carried.into_iter().filter(|handle| !self.conns.iter().any(|c| c.handle == *handle)));
        for rooms in self.known.values_mut() {
            rooms.remove(room);
        }
        self.known.retain(|_, rooms| !rooms.is_empty());
    }

    /// Only `members` (device keys) take part in the conversation: the connection of any other device no longer carries it, and ends when
    /// it carried nothing else.
    pub(crate) fn only_members(&mut self, room: &str, members: &BTreeSet<&str>) {
        let out: Vec<u64> =
            self.conns.iter().filter(|c| c.room == room && !members.contains(c.device.as_str())).map(|c| c.handle).collect();
        if out.is_empty() {
            return;
        }
        self.conns.retain(|c| c.room != room || !out.contains(&c.handle));
        self.known.retain(|_, rooms| {
            if rooms.get(room).is_some_and(|device| !members.contains(device.as_str())) {
                rooms.remove(room);
            }
            !rooms.is_empty()
        });
        self.hangups.extend(out.into_iter().filter(|handle| !self.conns.iter().any(|c| c.handle == *handle)));
    }

    /// The announcement of the conversation is to be taken off its rendezvous (signed at `ts`).
    pub(crate) fn leave(&mut self, room: &str, room_id: &str, ts: u64) {
        if self.rooms.get(room).is_some_and(|l| l.announced_at.is_some()) {
            self.leaving.push((room.to_string(), room_id.to_string(), ts));
        }
        self.forget(room);
    }

    /// The connections of `room` (the tests look at them).
    #[cfg(test)]
    pub(crate) fn conns_of<'a>(&'a self, room: &'a str) -> impl Iterator<Item = &'a Conn> + 'a {
        self.conns.iter().filter(move |c| c.room == room)
    }

    /// The device keys connected for `room`.
    pub(crate) fn devices_of<'a>(&'a self, room: &str) -> BTreeSet<&'a str> {
        self.conns.iter().filter(|c| c.room == room).map(|c| c.device.as_str()).collect()
    }

    /// The devices that are connected, or were listed less than `span` ms ago.
    pub(super) fn present(&self, now: u64, span: u64) -> BTreeSet<String> {
        let listed = self.seen.iter().filter(|(_, at)| now.saturating_sub(**at) < span).map(|(device, _)| device.clone());
        self.conns.iter().map(|c| c.device.clone()).chain(listed).collect()
    }

    /// How many connections carry chat.
    pub(crate) fn count(&self) -> usize {
        self.conns.iter().map(|c| c.handle).collect::<BTreeSet<u64>>().len()
    }

    /// The dials to make now.
    pub(crate) fn take_dials(&mut self) -> Vec<Dial> {
        std::mem::take(&mut self.dials)
    }

    /// The connections to end now.
    pub(crate) fn take_hangups(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.hangups)
    }

    /// Whether a refusal for the limit has not been told: it is told once.
    pub(crate) fn take_capped(&mut self) -> bool {
        std::mem::take(&mut self.capped)
    }

    /// The connections and the conversations as the routing sees them: (handle, conversation).
    fn routes(&self) -> Vec<(u64, &str)> {
        self.conns.iter().map(|c| (c.handle, c.room.as_str())).collect()
    }
}

/// `POST /rooms/<room>/peers`: this device's chat-only ticket, signed by the device (CRYPTO.md section 10). A device of version 2 signs
/// it with its signature set (`sign_peer`), as AzMeet does: the service and every member refuse the bare Ed25519 signature of it.
fn announce_job(server: &str, key: &str, room: &str, node: &str, ticket: &str, me: &Identity, ts: u64) -> Job {
    let sig = me.sign_peer(room, node, ticket);
    let body = serde_json::json!({
        "node_id": node,
        "ticket": ticket,
        "name": "",
        "device": me.device(),
        "sig": sig,
        "chat_only": true,
    })
    .to_string()
    .into_bytes();
    let path = format!("/rooms/{room}/peers");
    let headers = Vec::from(me.request_headers("POST", &path, ts, &body));
    Job { room: key.to_string(), what: What::Announce, method: "POST", url: format!("{server}{path}"), body, headers }
}

/// `GET /rooms/<room>/peers`: who else is on the rendezvous.
fn poll_job(server: &str, key: &str, room: &str, node: &str) -> Job {
    Job {
        room: key.to_string(),
        what: What::Peers,
        method: "GET",
        url: format!("{server}/rooms/{room}/peers?except={node}"),
        body: Vec::new(),
        headers: Vec::new(),
    }
}

/// `DELETE /rooms/<room>/peers/<node>`: the ticket leaves the rendezvous.
fn unannounce_job(server: &str, key: &str, room: &str, node: &str, me: &Identity, ts: u64) -> Job {
    let path = format!("/rooms/{room}/peers/{node}");
    Job {
        room: key.to_string(),
        what: What::Unannounce,
        method: "DELETE",
        url: format!("{server}{path}"),
        body: Vec::new(),
        headers: Vec::from(me.request_headers("DELETE", &path, ts, b"")),
    }
}

impl Net {
    /// The iroh endpoint is bound.
    pub(crate) fn peer_bound(&mut self, node: &str) {
        self.links.bound(node);
    }

    /// The iroh endpoint knows its ticket.
    pub(crate) fn peer_ready(&mut self, ticket: &str) {
        self.links.ready(ticket);
    }

    /// Whether an endpoint is needed: a conversation is kept up to date.
    pub(crate) fn wants_endpoint(&self) -> bool {
        self.enabled() && !self.slots.is_empty()
    }

    /// How many devices this one is connected to for chat.
    pub(crate) fn peer_count(&self) -> usize {
        self.links.count()
    }

    /// The devices connected for `room`.
    #[cfg(test)]
    pub(crate) fn peer_devices(&self, room: &str) -> Vec<String> {
        self.links.devices_of(room).into_iter().map(str::to_string).collect()
    }

    /// The dials to make now.
    pub(crate) fn take_dials(&mut self) -> Vec<Dial> {
        self.links.take_dials()
    }

    /// The connections to end now.
    pub(crate) fn take_hangups(&mut self) -> Vec<u64> {
        self.links.take_hangups()
    }

    /// Whether a refusal for the limit is to be told now.
    pub(crate) fn take_peer_cap(&mut self) -> bool {
        self.links.take_capped()
    }

    /// Whether every other member of the conversation is connected (so the service is only a safety net for it).
    pub(crate) fn all_linked(&self, room: &str, me: &str) -> bool {
        self.slots.get(room).is_some_and(|slot| everyone_linked(&slot.chat, &self.links.devices_of(room), me))
    }

    /// The requests of the rendezvous to send now: the announcements to take off, then for each conversation its announcement or its
    /// read, when due. Only a member's device announces (the others would not accept the signature).
    pub(crate) fn peer_jobs(&mut self, me: &Identity, now: u64, open: Option<&str>) -> Vec<Job> {
        let mut jobs = Vec::new();
        for (key, room, ts) in std::mem::take(&mut self.links.leaving) {
            jobs.push(unannounce_job(&self.server, &key, &room, self.links.node(), me, ts));
        }
        if !self.links.announcing() {
            return jobs;
        }
        self.links.expire(now);
        let keys: Vec<String> = self
            .slots
            .iter()
            .filter(|(_, slot)| slot.register.is_none() && slot.chat.state == Membership::Member)
            .map(|(key, _)| key.clone())
            .collect();
        for key in keys {
            let linked = self.all_linked(&key, me.device());
            let Some(step) = self.links.next(&key, now, open == Some(key.as_str()), linked) else { continue };
            let Some(slot) = self.slots.get(&key) else { continue };
            let room = slot.chat.room.clone();
            let (node, ticket) = (self.links.node.clone(), self.links.ticket.clone());
            jobs.push(match step {
                Step::Announce => announce_job(&self.server, &key, &room, &node, &ticket, me, slot.chat.server_now(now)),
                Step::Poll => poll_job(&self.server, &key, &room, &node),
            });
        }
        jobs
    }

    /// The service's answer to a request of the rendezvous.
    pub(crate) fn peer_answer(&mut self, room: &str, what: &What, status: Option<u16>, body: &str, now: u64) {
        match what {
            What::Announce => self.links.announced(room, matches!(status, Some(200 | 201)), now),
            What::Peers => {
                let Some(slot) = self.slots.get(room) else {
                    self.links.unread(room);
                    return;
                };
                if status != Some(200) {
                    self.links.unread(room);
                    return;
                }
                let verified = verified_peers(&slot.chat, parse_peers(body), self.links.node());
                self.links.only_members(room, &slot.chat.members().map(|m| m.device.as_str()).collect());
                self.links.listed(room, &verified, now);
            }
            _ => {}
        }
    }

    /// A connection came up.
    pub(crate) fn peer_connected(&mut self, handle: u64, node_id: &str, now: u64) -> Arrived {
        self.links.connected(handle, node_id, now)
    }

    /// A connection went. The conversation it carried.
    pub(crate) fn peer_disconnected(&mut self, handle: u64) -> Option<String> {
        self.links.disconnected(handle).map(|c| c.room)
    }

    /// What this device sends over its connections now: to a device new to a conversation the list of the records it holds, and to
    /// every device of a conversation the records written here since (sealed as the room says; with nobody connected they wait).
    pub(crate) fn peer_flush(&mut self, me: &Identity) -> Vec<Out> {
        let mut out = Vec::new();
        for (key, slot) in &mut self.slots {
            let handles: Vec<u64> = self.links.conns.iter().filter(|c| c.room == *key).map(|c| c.handle).collect();
            if handles.is_empty() {
                continue;
            }
            let have = slot.chat.have().encode();
            for c in self.links.conns.iter_mut().filter(|c| c.room == *key && !c.have_sent) {
                out.push(Out { handle: c.handle, bytes: have.clone() });
                c.have_sent = true;
            }
            for record in slot.chat.peer_records(me) {
                let bytes = record.encode();
                out.extend(handles.iter().map(|handle| Out { handle: *handle, bytes: bytes.clone() }));
            }
        }
        out
    }

    /// The word that this device's person writes in `room`, for every device connected for it.
    pub(crate) fn typing_out(&self, room: &str) -> Vec<Out> {
        let Some(slot) = self.slots.get(room) else { return Vec::new() };
        let bytes = super::typing_bytes(&slot.chat.room);
        self.links.conns.iter().filter(|c| c.room == room).map(|c| Out { handle: c.handle, bytes: bytes.clone() }).collect()
    }

    /// The conversation of a message that names room `room` and came over connection `handle`: one the connection carries. None for any
    /// other: a device is heard only in the conversations a member signed for it.
    fn carried(&self, handle: u64, room: &str) -> Option<String> {
        self.links
            .conns
            .iter()
            .filter(|c| c.handle == handle)
            .find(|c| self.slots.get(&c.room).is_some_and(|slot| slot.chat.room == room))
            .map(|c| c.room.clone())
    }

    /// A message from the device behind connection `handle`: a record of a conversation it carries (taken in; passed on to the other
    /// devices of the conversation when it was new here), the list of records the device holds (it gets the ones it lacks), or the word
    /// that its person writes. A record of a conversation the connection does not carry, or anything else, is not taken.
    pub(crate) fn peer_message(&mut self, me: &Identity, handle: u64, bytes: &[u8]) -> Incoming {
        let mut incoming = Incoming::default();
        if let Some(room) = super::here::read_typing(bytes) {
            let device = |key: &str| self.links.conns.iter().find(|c| c.handle == handle && c.room == key).map(|c| c.device.clone());
            incoming.typing = self.carried(handle, room).and_then(|key| device(&key).map(|device| (key, device)));
        } else if let Some(record) = ChatRecord::decode(bytes) {
            let Some(key) = self.carried(handle, &record.room) else { return incoming };
            let Some(slot) = self.slots.get_mut(&key) else { return incoming };
            let (changes, new) = slot.chat.take_record(me, record.clone());
            if new {
                incoming.took = 1;
                let bytes = record.encode();
                let targets = routing::targets_of(None, &[], &self.links.routes(), &key, Some(handle));
                incoming.out.extend(targets.into_iter().map(|h| Out { handle: h, bytes: bytes.clone() }));
            }
            if changes != Changes::default() {
                incoming.changed = Some((key, changes));
            }
        } else if let Some(have) = ChatHave::decode(bytes) {
            let Some(key) = self.carried(handle, &have.room) else { return incoming };
            let Some(slot) = self.slots.get(&key) else { return incoming };
            incoming.out.extend(slot.chat.missing_for(&have).into_iter().map(|r| Out { handle, bytes: r.encode() }));
            // The device holds what this one lacks. The list this one sent may have come before the device knew it for the conversation,
            // and was not heard: it is sent once more.
            let mine: BTreeSet<String> = slot.chat.have().ids.into_iter().collect();
            if have.ids.iter().any(|id| !mine.contains(id)) {
                if let Some(conn) = self.links.conns.iter_mut().find(|c| c.handle == handle && c.room == key && c.have_sent && !c.have_again) {
                    conn.have_sent = false;
                    conn.have_again = true;
                }
            }
        }
        incoming
    }
}

/// Whether the conversation has other members and every one of them is among the `linked` devices.
pub(super) fn everyone_linked(chat: &azul_room_core::chatroom::ChatRoom, linked: &BTreeSet<&str>, me: &str) -> bool {
    let mut others = chat.members().filter(|m| m.device != me).peekable();
    others.peek().is_some() && others.all(|m| linked.contains(m.device.as_str()))
}

/// The devices of `listed` whose announcement a member of the conversation signed (CRYPTO.md section 10): only those that keep the
/// chat, never this device itself.
fn verified_peers(chat: &azul_room_core::chatroom::ChatRoom, listed: Vec<Listed>, me: &str) -> Vec<Verified> {
    listed
        .into_iter()
        .filter(|p| p.chat_only && p.node_id != me)
        .filter_map(|p| {
            let member = chat.verify_peer(&p.node_id, &p.ticket, p.device.as_deref(), p.sig.as_deref())?;
            Some(Verified { node_id: p.node_id, ticket: p.ticket, device: member.device.clone() })
        })
        .collect()
}

#[cfg(test)]
#[path = "net_peers_test.rs"]
mod net_peers_test;
