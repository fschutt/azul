//! What AzMeet asks the meetings service for its rooms: one request for all of them (`POST /sync`, `azul_room_core::watch`), and only
//! while it is needed. The devices of a room talk to each other over their connections (`peer_chat`); the service introduces them and
//! keeps a message for a member who is not connected.
//!
//! - In a call the service holds the request until somebody comes or knocks. The people in the call need nothing from it, and one of
//!   them asks for all: which one is said by [`azul_room_core::duty`], the same rule as AzChat's.
//! - The room on the screen is held as well while a member is online and not connected.
//! - Every other room is asked for now and then, at a growing interval.
//!
//! The same request lists this endpoint in the room of the call and in the one on the screen. Who comes dials the others: they may have
//! nothing to ask the service for.
//!
//! What a device has is told only once it is in `meet/<room>/chat.jsonl` ([`Kept`]): to the author of a message over their connection
//! (`ChatGot`), and to the service, which deletes what every member has. A run without a data folder never says so.
//!
//! A service that does not know the request (404) is asked as before: `room_tick`, `chat_jobs`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use azul_room_core::delivery::ChatGot;
use azul_room_core::duty::{self, Duty, Facts, Read, Word};
use azul_room_core::watch::{host_of, Ask, Need, Node, Request, Watch, PATH};

use super::*;

/// The most records of a room that wait to be confirmed: a run without a data folder never writes them.
const MAX_OWED: usize = 500;
/// The most rooms one request names (`MAX_WATCHED_ROOMS` of the service). The rooms past it are read one by one, slowly.
const MAX_ROOMS: usize = 50;
/// How often a room past [`MAX_ROOMS`] is read (ms).
pub(crate) const SLOW_SYNC_MS: u64 = 5 * 60_000;
/// How often the service is asked for somebody who is connected and not listed yet (ms), and how many times.
const STRANGER_MS: u64 = 3_000;
const STRANGER_ASKS: u8 = 2;
/// Looks (one every two seconds) after which this side dials somebody it would wait for: the other side has the lower endpoint id, and
/// may not have heard that this one is here.
const LATE_LOOKS: u32 = 2;
/// The looks between two dials of somebody who does not answer, doubled after each.
const REDIAL_LOOKS: u32 = 5;

/// What this side has written of a room's chat, and who is to hear of it.
#[derive(Debug, Default)]
pub(crate) struct Kept {
    /// The newest write that is on the disk: the save thread says it.
    done: Arc<AtomicU64>,
    /// The writes handed to the save thread so far.
    writes: u64,
    /// The writes on their way: up to which message of the service each one holds the chat.
    on_the_way: Vec<(u64, u64)>,
    /// The records that came over a connection and are to be confirmed to their author: the record, and the write that holds it.
    owed: Vec<(String, String, Option<u64>)>,
}

impl Kept {
    /// The chat is written now, as far as `given`: the number of the write, and where the save thread says that it is done.
    pub(crate) fn write(&mut self, given: u64) -> (Arc<AtomicU64>, u64) {
        self.writes += 1;
        self.on_the_way.push((self.writes, given));
        for (_, _, write) in self.owed.iter_mut().filter(|(_, _, write)| write.is_none()) {
            *write = Some(self.writes);
        }
        (self.done.clone(), self.writes)
    }

    /// A record of member `author` came over a connection. False when it is on its way to the disk already.
    fn owe(&mut self, author: &str, id: &str) -> bool {
        let waits = self.owed.iter().any(|(who, what, _)| who == author && what == id);
        if !waits && self.owed.len() < MAX_OWED {
            self.owed.push((author.to_string(), id.to_string(), None));
        }
        !waits
    }

    /// What is on the disk since the last look: up to which message of the service, and the records to confirm, by author.
    fn settled(&mut self) -> (Option<u64>, BTreeMap<String, Vec<String>>) {
        let done = self.done.load(Ordering::Acquire);
        let up_to = self.on_the_way.iter().filter(|(write, _)| *write <= done).map(|(_, given)| *given).max();
        self.on_the_way.retain(|(write, _)| *write > done);
        let mut confirm: BTreeMap<String, Vec<String>> = BTreeMap::new();
        self.owed.retain(|(author, id, write)| {
            let there = write.is_some_and(|write| write <= done);
            if there {
                confirm.entry(author.clone()).or_default().push(id.clone());
            }
            !there
        });
        (up_to, confirm)
    }
}

/// A dial of the room on the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Tried {
    ticket: String,
    at: u32,
    tries: u32,
}

/// Who is dialed after some looks, whichever side has the lower endpoint id.
#[derive(Debug, Default)]
pub(crate) struct LateDials {
    looks: u32,
    /// Since which look somebody is listed and not connected.
    since: BTreeMap<String, u32>,
    tried: BTreeMap<String, Tried>,
}

impl LateDials {
    /// Those of `listed` to dial now.
    fn plan(&mut self, me: &str, listed: &[PeerRecord], connected: &BTreeSet<String>) -> Vec<PeerRecord> {
        self.looks = self.looks.wrapping_add(1);
        let looks = self.looks;
        self.since.retain(|node, _| listed.iter().any(|p| p.node_id == *node) && !connected.contains(node));
        self.tried.retain(|node, _| listed.iter().any(|p| p.node_id == *node) && !connected.contains(node));
        let mut plan: Vec<PeerRecord> = Vec::new();
        for p in listed {
            if me.is_empty() || p.node_id == me || connected.contains(&p.node_id) || plan.iter().any(|q| q.node_id == p.node_id) {
                continue;
            }
            let since = *self.since.entry(p.node_id.clone()).or_insert(looks);
            if !(me < p.node_id.as_str() || looks.wrapping_sub(since) >= LATE_LOOKS) {
                continue;
            }
            let last = self.tried.get(&p.node_id).filter(|t| t.ticket == p.ticket);
            if last.is_some_and(|t| looks.wrapping_sub(t.at) < REDIAL_LOOKS << t.tries.min(6)) {
                continue;
            }
            let tries = last.map_or(0, |t| t.tries + 1);
            self.tried.insert(p.node_id.clone(), Tried { ticket: p.ticket.clone(), at: looks, tries });
            plan.push(p.clone());
        }
        plan
    }
}

/// The requests, one per meetings service the rooms are on, and what this side knows from them.
#[derive(Default)]
pub(crate) struct RoomsWatch {
    services: BTreeMap<String, Watch>,
    /// The rooms the last requests spoke for.
    covered: BTreeSet<String>,
    /// The member's device behind each endpoint, by room, as its signed announcement there said.
    devices: BTreeMap<String, BTreeMap<String, String>>,
    /// The members' devices that asked for something in the last minutes, by room.
    recent: BTreeMap<String, BTreeSet<String>>,
    /// Which of the connected devices asks for each room.
    duty: Duty,
    kept: BTreeMap<String, Kept>,
    /// The connections of somebody not listed yet: when the service was asked for each last, and how many times.
    strangers: BTreeMap<u64, (u64, u8)>,
    /// The dials of the room on the screen (by the link's number), and of a call's viewers.
    view_dials: (u32, LateDials),
    call_dials: LateDials,
}

impl RoomsWatch {
    /// Whether the one request speaks for the rooms on `server` now.
    pub(crate) fn covers(&self, server: &str, now: u64) -> bool {
        self.services.get(server).is_none_or(|w| w.covers(now))
    }

    /// Whether room `id` is one of those it names.
    pub(crate) fn names(&self, id: &str) -> bool {
        self.covered.contains(id)
    }

    pub(crate) fn kept(&mut self, room: &str) -> &mut Kept {
        self.kept.entry(room.to_string()).or_default()
    }

    /// The endpoints of `peers` belong to these members' devices of `room` (their announcements there were checked).
    pub(crate) fn know(&mut self, room: &str, peers: &[PeerRecord]) {
        let devices = self.devices.entry(room.to_string()).or_default();
        for p in peers {
            if let Some(device) = &p.device {
                devices.insert(p.node_id.clone(), device.clone());
            }
        }
    }

    /// The member's device behind endpoint `node` in `room`.
    fn device(&self, room: &str, node: &str) -> Option<&String> {
        self.devices.get(room)?.get(node)
    }

    /// The person wrote a message for a room on `server`.
    pub(crate) fn wrote(&mut self, server: &str) {
        if let Some(watch) = self.services.get_mut(server) {
            watch.wrote(wall_ms());
        }
    }

    /// Whether the service is to be asked who is behind the connections `waiting`.
    fn ask_for(&mut self, waiting: &[u64], now: u64) -> bool {
        self.strangers.retain(|handle, _| waiting.contains(handle));
        let mut ask = false;
        for handle in waiting {
            let (at, asks) = self.strangers.entry(*handle).or_insert((0, 0));
            if *asks < STRANGER_ASKS && now.saturating_sub(*at) >= STRANGER_MS {
                (*at, *asks) = (now, *asks + 1);
                ask = true;
            }
        }
        ask
    }

    /// This side took its endpoint off room `id`, or left it.
    pub(crate) fn forget(&mut self, id: &str) {
        self.services.values_mut().for_each(|w| w.forget(id));
        self.recent.remove(id);
        self.duty.forget(id);
        self.devices.remove(id);
    }

    /// The participants of room `id` as `server` listed them last.
    fn peers_of(&self, server: &str, id: &str) -> Option<String> {
        self.services.get(server)?.peers_of(id)
    }
}

/// The endpoint a connection of room `room` leads to, and the connection: the call's people when it is the call's room, and the
/// connections that carry only its chat.
fn conns_of(s: &MeetState, room: &str) -> Vec<(u64, String)> {
    let call = call_room_id(s).as_deref() == Some(room);
    let people = s.remotes.iter().filter(|_| call).map(|r| (r.handle, r.node_id.clone()));
    let chat = s.chat_conns.iter().filter(|c| c.room == room).map(|c| (c.handle, c.node_id.clone()));
    people.chain(chat).collect()
}

/// The device behind connection `conn`, when it carries the chat of `room`.
fn device_of(s: &MeetState, room: &str, conn: u64) -> Option<String> {
    let (_, node) = conns_of(s, room).into_iter().find(|(handle, _)| *handle == conn)?;
    s.watch.device(room, &node).cloned()
}

/// The members of `room` that are connected.
fn linked(s: &MeetState, room: &str) -> BTreeSet<String> {
    conns_of(s, room).iter().filter_map(|(_, node)| s.watch.device(room, node).cloned()).collect()
}

/// A record arrived over a connection and was opened: its author hears so once it is written.
pub(crate) fn took_record(s: &mut MeetState, room: &str, author: &str, id: &str) {
    if s.watch.kept(room).owe(author, id) {
        s.unsaved.chats.insert(room.to_string());
    }
}

/// The device behind connection `conn` has these records of a room. True when that settled one of them: the window shows it as sent.
pub(crate) fn on_got(s: &mut MeetState, conn: u64, got: &ChatGot) -> bool {
    let Some(device) = device_of(s, &got.room, conn) else {
        return false;
    };
    let (Some(me), Some(chat)) = (s.identity.as_ref(), s.chats.get_mut(&got.room)) else {
        return false;
    };
    let settled = chat.confirm(me, &device, &got.ids);
    if settled {
        s.unsaved.chats.insert(got.room.clone());
    }
    settled
}

/// Which device asks the service, said to the others; and what was written since the last look: the service hears of it with the next request, the authors now, over their connections.
pub(crate) fn tell_what_is_kept(s: &mut MeetState, endpoint: &IrohEndpoint) {
    for (handle, bytes) in duty_out(s, wall_ms()) {
        endpoint.send_message(handle, bytes);
    }
    let mut settled = Vec::new();
    for (room, kept) in &mut s.watch.kept {
        let (up_to, confirm) = kept.settled();
        if let (Some(up_to), Some(chat)) = (up_to, s.chats.get_mut(room)) {
            chat.mark_stored_to(up_to);
        }
        if !confirm.is_empty() {
            settled.push((room.clone(), confirm));
        }
    }
    for (room, by_author) in settled {
        for (author, ids) in by_author {
            let to: Vec<u64> = conns_of(s, &room)
                .into_iter()
                .filter(|(_, node)| s.watch.device(&room, node) == Some(&author))
                .map(|(handle, _)| handle)
                .collect();
            for ids in ids.chunks(100) {
                let bytes = ChatGot { room: room.clone(), ids: ids.to_vec() }.encode();
                for handle in &to {
                    endpoint.send_message(*handle, bytes.clone());
                }
            }
        }
    }
}

/// What each room needs from the service of this device, and the services that are to be asked now. The rule is
/// [`azul_room_core::duty`], the same as AzChat's: this side says only who is connected and which room is the call's or on the screen.
fn plans(s: &mut MeetState, me: &str, front: bool, now: u64) -> (BTreeMap<String, Need>, BTreeSet<String>) {
    let call = call_room_id(s);
    let mut duty = std::mem::take(&mut s.watch.duty);
    for (id, chat) in &mut s.chats {
        let brought = chat.take_brought();
        if let Some(watch) = s.watch.services.get_mut(&chat.server).filter(|_| brought.new) {
            watch.heard(now);
        }
        duty.brought(id, &brought.names, now);
    }
    duty.set_saves(s.battery.as_ref().is_some_and(|battery| !battery.charging));
    let none = BTreeSet::new();
    let mut plans = BTreeMap::new();
    let mut ask_now = BTreeSet::new();
    for (id, chat) in s.chats.iter().filter(|(_, chat)| chat.is_watchable() && !chat.server.is_empty()) {
        let in_call = call.as_deref() == Some(id.as_str());
        let others: Vec<&str> = chat.members().map(|m| m.device.as_str()).filter(|d| *d != me).collect();
        let answers = s.watch.services.get(&chat.server).is_some_and(|watch| watch.covers(now) && !watch.failing());
        let facts = Facts {
            member: chat.state == chatroom::Membership::Member,
            reads_again: chat.reads_again(),
            in_call,
            // Only the room of the call and the one on the screen have connections.
            connects: in_call || s.open_room.as_deref() == Some(id.as_str()),
            others: &others,
            linked: &linked(s, id),
            recent: s.watch.recent.get(id).unwrap_or(&none),
        };
        let host = host_of(&chat.server);
        let plan = duty.plan(&duty::Me { device: me, host: &host, answers, front }, id, &facts, |name| chat.has(name), now);
        if plan.ask {
            ask_now.insert(chat.server.clone());
        }
        plans.insert(id.clone(), plan.need);
    }
    s.watch.duty = duty;
    (plans, ask_now)
}

/// What this side says to the connected devices about asking the service, one message for each connection.
fn duty_out(s: &mut MeetState, now: u64) -> Vec<(u64, Vec<u8>)> {
    let rooms: Vec<String> = s.chats.keys().cloned().collect();
    let mut words: BTreeMap<u64, Vec<Word>> = BTreeMap::new();
    for room in rooms {
        let Some(word) = s.watch.duty.word(&room, now) else { continue };
        let listeners = s.watch.duty.listeners(&word, &linked(s, &room), now);
        for (handle, node) in conns_of(s, &room) {
            if s.watch.device(&room, &node).is_some_and(|device| listeners.contains(device)) {
                words.entry(handle).or_default().push(word.clone());
            }
        }
    }
    words.into_iter().map(|(handle, words)| (handle, duty::encode(&words))).collect()
}

/// What the device behind connection `conn` says about asking the service: heard only for the rooms the connection carries.
pub(crate) fn on_words(s: &mut MeetState, conn: u64, words: Vec<Word>) {
    let now = wall_ms();
    for word in words {
        if let Some(device) = device_of(s, &word.room, conn) {
            s.watch.duty.heard(&device, word, now);
        }
    }
}

/// The order in which the rooms are named: the call's, the one on the screen, the others.
fn rank(s: &MeetState, id: &str) -> u8 {
    if call_room_id(s).as_deref() == Some(id) {
        0
    } else if s.open_room.as_deref() == Some(id) {
        1
    } else {
        2
    }
}

/// Every [`CHAT_TICK_MS`]: who is connected goes to the rooms, and the requests that are due.
pub(crate) fn jobs(s: &mut MeetState, focused: bool) -> Vec<HttpJob> {
    jobs_at(s, focused, wall_ms())
}

fn jobs_at(s: &mut MeetState, focused: bool, now: u64) -> Vec<HttpJob> {
    if service_out(s) {
        return Vec::new();
    }
    let Some(me) = s.identity.as_ref().map(|i| i.device().to_string()) else {
        return Vec::new();
    };
    let ids: Vec<String> = s.chats.keys().cloned().collect();
    for id in &ids {
        let connected = linked(s, id);
        if let Some(chat) = s.chats.get_mut(id) {
            chat.set_linked(connected);
        }
    }
    let (plans, ask_now) = plans(s, &me, focused, now);
    // Somebody is connected and not listed yet: the service says who it is.
    let waiting: Vec<u64> = s.pending.iter().map(|p| p.handle).chain(s.chat_pending.iter().map(|(handle, _)| *handle)).collect();
    let ask_for_stranger = s.watch.ask_for(&waiting, now);

    let node = s
        .room
        .as_ref()
        .filter(|room| !room.node_id.is_empty() && !room.ticket.is_empty())
        .map(|room| Node { id: room.node_id.clone(), ticket: room.ticket.clone(), host: String::new() });
    let in_call = s.room.as_ref().filter(|room| room.stage == Stage::InRoom && !room.direct).map(|room| room.room_id.clone());
    let mut rooms: Vec<(u8, &chatroom::ChatRoom)> =
        s.chats.values().filter(|chat| chat.is_watchable() && !chat.server.is_empty()).map(|chat| (rank(s, &chat.room), chat)).collect();
    rooms.sort_by_key(|(rank, _)| *rank);
    let mut asks: BTreeMap<String, Vec<Ask>> = BTreeMap::new();
    for (_, chat) in rooms {
        let list = asks.entry(chat.server.clone()).or_default();
        if list.len() == MAX_ROOMS {
            continue;
        }
        let called = in_call.as_deref() == Some(chat.room.as_str());
        let shown = s.chat_link.as_ref().is_some_and(|link| link.room == chat.room);
        list.push(Ask {
            room: chat.room.clone(),
            seen: chat.seen(),
            stored: chat.stored(),
            // The others accept only a member's announcement.
            announce: chat.state == chatroom::Membership::Member && (called || shown),
            chat_only: !called,
            alias: s.room.as_ref().filter(|_| called).map(|room| room.entry_for(&chat.room).alias).unwrap_or_default(),
            need: plans.get(&chat.room).copied().unwrap_or(Need::None),
        });
    }
    s.watch.covered = asks.values().flatten().map(|ask| ask.room.clone()).collect();

    let mut jobs = Vec::new();
    let Some(me) = s.identity.as_ref() else {
        return jobs;
    };
    for (server, asks) in asks {
        let watch = s.watch.services.entry(server.clone()).or_default();
        if ask_for_stranger || ask_now.contains(&server) {
            watch.ask_now();
        }
        let node = node.clone().map(|node| Node { host: host_of(&server), ..node });
        let sign = |room: &str| node.as_ref().map(|n| me.sign_peer(room, &n.id, &n.ticket)).unwrap_or_default();
        if let Some(request) = watch.next(now, focused, Some(me.device()), node.as_ref(), &asks, sign) {
            let ts = watch.server_now(now);
            jobs.push(job(&server, request, me, ts));
        }
    }
    jobs
}

/// The request on a Thread, signed when it lists this endpoint.
fn job(server: &str, request: Request, me: &crypto::Identity, ts: u64) -> HttpJob {
    let headers = if request.signed {
        Vec::from(me.request_headers("POST", PATH, ts, &request.body))
    } else {
        Vec::new()
    };
    HttpJob {
        verb: Verb::Post,
        url: format!("{server}{PATH}"),
        body: request.body,
        headers,
        on_result: on_watched,
        session: 0,
        chat: None,
        build: None,
        watch: Some((server.to_string(), request.id)),
        timeout_secs: request.timeout_secs,
    }
}

/// The service's answer: each room gets what is new in it, and the ones the window shows their participants.
pub(crate) extern "C" fn on_watched(data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some((mut app, server, id)) = reply_watch(data) else {
        return Update::DoNothing;
    };
    let (status, body) = http_reply(result);
    let handle = app.clone();
    let mut refresh = false;
    let mut follow_ups = Vec::new();
    {
        let Some(mut guard) = app.downcast_mut::<MeetState>() else {
            return Update::DoNothing;
        };
        let s = &mut *guard;
        let now = wall_ms();
        let answer = s.watch.services.entry(server.clone()).or_default().on_answer(id, status, &body, now);
        refresh |= trouble(s, &server, status);
        let mut news: BTreeMap<String, (u16, Option<serde_json::Value>)> = answer.news.into_iter().map(|n| (n.room, (n.status, n.sync))).collect();
        for room in &answer.rooms {
            let fresh = news.contains_key(room);
            let (status, sync) = news.remove(room).unwrap_or((200, None));
            let read = sync.is_some();
            let changes = {
                let (Some(me), Some(chat)) = (s.identity.as_ref(), s.chats.get_mut(room)) else {
                    continue;
                };
                chat.on_watched(me, status, sync, now)
            };
            if read {
                // Also what a connection had brought before: the service hears that it is on the disk.
                s.unsaved.chats.insert(room.clone());
            }
            let own = s.room.as_ref().filter(|r| r.stage == Stage::InRoom && r.room_id == *room);
            let own = own.map(|r| Node { id: r.node_id.clone(), ticket: r.ticket.clone(), host: String::new() });
            if let (Some(watch), Some(chat)) = (s.watch.services.get(&server), s.chats.get(room)) {
                // Also who only looks at the room, or stands in its waiting room, says who is in the call: it may be the one that asks.
                let here = watch.here(room, own.as_ref());
                let whole = !answer.more && !chat.reads_again();
                s.watch.duty.answered(room, &Read { sent_at: answer.sent_at, whole, rev: chat.seen().members_rev, here: &here }, now);
            }
            if read || changes != chatroom::Changes::default() {
                let (update, follow_up) = apply_chat_changes(s, &mut info, &handle, room, changes);
                refresh |= matches!(update, Update::RefreshDom);
                follow_ups.extend(follow_up);
            }
            if status == 404 {
                refresh |= room_ended(s, room);
            } else if fresh || read {
                refresh |= look_at(s, &server, room, true);
            }
        }
    }
    for job in follow_ups {
        spawn_http(&mut info, handle.clone(), job);
    }
    if refresh {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// In a call the header says when the service does not answer, and that it does again. True when it changed.
fn trouble(s: &mut MeetState, server: &str, status: Option<u16>) -> bool {
    let failing = s.watch.services.get(server).is_some_and(Watch::failing);
    let Some(room) = s.room.as_mut().filter(|room| room.stage == Stage::InRoom && room.worker == server) else {
        return false;
    };
    if !failing && room.trouble {
        room.trouble = false;
        s.notice = Text::default();
        return true;
    }
    if failing && !room.trouble {
        room.trouble = true;
        s.notice = service_notice(&match status {
            Some(status) => Ok((status, None)),
            None => Err(String::new()),
        });
        return true;
    }
    false
}

/// The service has no such room any more.
fn room_ended(s: &mut MeetState, id: &str) -> bool {
    let Some(room) = s.room.as_ref() else {
        return false;
    };
    if room.stage == Stage::InRoom && room.room_id == id {
        meeting_gone(s);
        return true;
    }
    if room.stage == Stage::Waiting && room.waiting.as_ref().is_some_and(|found| found.room == id) {
        s.notice = Text::key("azmeet-meeting-ended");
        return true;
    }
    false
}

/// The participants of room `id` as listed last: the call's, the waiting room's or the shown room's. True when the window changes.
/// `fresh`: the service has just said so, and it is no second look at the same list.
fn look_at(s: &mut MeetState, server: &str, id: &str, fresh: bool) -> bool {
    let Some(text) = s.watch.peers_of(server, id) else {
        return false;
    };
    let Ok(json) = Json::parse(AzString::from(text.as_str())).into_result() else {
        return false;
    };
    let chat = s.chats.get(id);
    let node = s.room.as_ref().map(|room| room.node_id.clone()).unwrap_or_default();
    let listed = verified_peers(chat, peers_from(&json), &node);
    s.watch.know(id, &listed);
    s.watch.recent.insert(id.to_string(), recent_devices(&text));
    let (stage, called, waited) = s.room.as_ref().map_or((Stage::Start, false, false), |room| {
        (room.stage, room.room_id == id, room.waiting.as_ref().is_some_and(|found| found.room == id))
    });
    if stage == Stage::InRoom && called {
        let changed = call_peers(s, listed.clone(), fresh);
        dial_viewers(s, &listed);
        return changed;
    }
    if stage == Stage::Waiting && waited {
        return people_waiting_for(s, id, &listed, &devices_without_ticket(&json));
    }
    if s.chat_link.as_ref().is_some_and(|link| link.room == id) {
        let connected = connected_nodes(s);
        let session = chat_link::view_peers(s, &listed);
        if s.watch.view_dials.0 != session {
            s.watch.view_dials = (session, LateDials::default());
        }
        let plan = s.watch.view_dials.1.plan(&node, &listed, &connected);
        dial(s, &plan);
    }
    false
}

/// Every two seconds: a dial nobody answered is tried again, a connection that waits for its announcement is looked at again. No
/// request goes out for it.
pub(crate) fn look_again(s: &mut MeetState) -> bool {
    let mut rooms: Vec<(String, String)> = Vec::new();
    if let Some(room) = s.room.as_mut().filter(|room| room.stage == Stage::InRoom && !room.direct) {
        room.polls = room.polls.wrapping_add(1);
        rooms.push((room.worker.clone(), room.room_id.clone()));
    }
    if let Some(id) = s.chat_link.as_ref().map(|link| link.room.clone()) {
        let server = s.chats.get(&id).map(|chat| chat.server.clone()).unwrap_or_default();
        rooms.push((server, id));
    }
    let mut changed = false;
    for (server, id) in rooms {
        changed |= look_at(s, &server, &id, false);
    }
    changed
}

/// The endpoints this side is connected to, in whatever way.
fn connected_nodes(s: &MeetState) -> BTreeSet<String> {
    let people = s.remotes.iter().map(|r| r.node_id.clone());
    let chat = s.chat_conns.iter().map(|c| c.node_id.clone());
    let waiting = s.pending.iter().map(|p| p.node_id.clone()).chain(s.chat_pending.iter().map(|(_, node)| node.clone()));
    people.chain(chat).chain(waiting).collect()
}

/// Somebody who only looks at the call's room, or who is in the call and has not heard of this side yet, is dialed after a moment, whoever
/// has the lower endpoint id.
fn dial_viewers(s: &mut MeetState, listed: &[PeerRecord]) {
    let node = s.room.as_ref().map(|room| room.node_id.clone()).unwrap_or_default();
    // The ones with the higher id are dialed with the call's people (`call_peers`).
    let viewers: Vec<PeerRecord> = listed.iter().filter(|p| p.node_id < node).cloned().collect();
    let connected = connected_nodes(s);
    let plan = s.watch.call_dials.plan(&node, &viewers, &connected);
    dial(s, &plan);
}

fn dial(s: &MeetState, plan: &[PeerRecord]) {
    let Some(endpoint) = s.endpoint.as_ref() else {
        return;
    };
    for p in plan {
        eprintln!("[azmeet] {}: dialing {} for the chat ({})", s.name, p.name, short_id(&p.node_id));
        let _dialing = endpoint.connect(p.ticket.as_str());
    }
}

/// The devices of a list of participants that asked for something in the last minutes.
fn recent_devices(text: &str) -> BTreeSet<String> {
    let list: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    let peers = list["peers"].as_array().cloned().unwrap_or_default();
    peers.iter().filter(|p| p["recent"] == true).filter_map(|p| p["device"].as_str().map(String::from)).collect()
}

#[cfg(test)]
#[path = "watch_test.rs"]
mod watch_test;
