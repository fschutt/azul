//! AzChat's side of the meeting service, without a window: which conversations are kept up to date, the request each of them
//! wants sent next, what its answer changed, and what lands in a conversation's log and the store.
//!
//! A conversation is an AzMeet chat room: [`ChatRoom`] (azlin-room-core) is the state machine, one per conversation that has an invite
//! link. It asks for one request at a time (`next_call`) and opens what the service answers (`on_answer`): the keys, the members and
//! the records, sealed under the room key. This file adds what AzChat needs on top: a conversation made here is registered with the
//! service first (`POST /rooms`, the invite key only: the service never sees the secret), at most [`MAX_LIVE_ROOMS`] conversations
//! are read at a time, and the records of an answer are folded into the log of the conversation.
//!
//! `net_http.rs` runs the requests on threads and calls the functions here with the answers.

use std::collections::{BTreeMap, BTreeSet};

use azul_appkit::phrase::Text;
use azul_chat_core::{
    limits::MAX_LIVE_ROOMS,
    log::{Applied, Log},
    record::Record,
    space::{read_chat_link, Person, Space, SpaceState},
};
use azul_room_core::{
    chatroom::{Call, CallKind, Changes, ChatRoom, Membership, RoomEntry, RoomKind, WATCHED},
    crypto::{Identity, Invite},
    entry::{place, Entry, Kind},
    posting::{Refusal, RoomLine, Standing, WayOut},
};

#[path = "net_here.rs"]
mod here;
#[path = "net_peers.rs"]
mod peers;
#[path = "net_watch.rs"]
mod watched;
pub(crate) use here::{entry_link, typing_bytes, TYPING_EVERY_MS, TYPING_FOR_MS};
pub(crate) use peers::{relay_for, shared_relay, Arrived, Relay, ALPN};
use peers::{Links, LINKED_SYNC_MS};

/// How often the open conversation is read (ms).
pub(crate) const OPEN_SYNC_MS: u64 = 1_500;
/// How often the other conversations are read (ms): their unread counts.
pub(crate) const IDLE_SYNC_MS: u64 = 8_000;
/// How long a request may take before it is given up (s); the one that the service holds has its own time (net_watch.rs).
pub(crate) const HTTP_TIMEOUT_SECS: u64 = 5;
/// How long a registration that failed waits before it is sent again (ms).
const REGISTER_RETRY_MS: u64 = 10_000;
/// How many conversations are registered at most in [`REGISTER_WINDOW_MS`]: the service takes 20 from one address in that time, and some are
/// left for meetings. The conversation on screen does not wait.
const REGISTER_AT_MOST: usize = 14;
const REGISTER_WINDOW_MS: u64 = 600_000;

/// What a request is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum What {
    /// `POST /rooms`: the service learns a conversation made on this device.
    Register,
    /// `POST /rooms` for a meeting a call card of a conversation points to (AzMeet opens it).
    Meeting,
    /// A request of the room's state machine.
    Call(CallKind),
    /// `POST /rooms/<room>/peers`: this device's chat-only ticket on the conversation's rendezvous (net_peers.rs).
    Announce,
    /// `GET /rooms/<room>/peers`: who else is on it.
    Peers,
    /// `DELETE /rooms/<room>/peers/<node>`: the ticket leaves the rendezvous.
    Unannounce,
    /// `GET /rooms/<room>/peers` of a voice channel's meeting (net_here.rs).
    Voice,
    /// `POST /sync`: the one request for all conversations, by its number, and the one for the voice channels (net_watch.rs).
    Watch(u64),
    VoiceWatch(u64),
}

/// One request to the meeting service, ready to be sent.
#[derive(Debug, Clone)]
pub(crate) struct Job {
    pub room: String,
    pub what: What,
    pub method: &'static str,
    pub url: String,
    pub body: Vec<u8>,
    /// The signed-request headers of a request that changes something.
    pub headers: Vec<(&'static str, String)>,
    /// How long the answer may take (s).
    pub timeout_secs: u64,
}

/// A conversation waiting to be registered.
struct Register {
    invite_key: String,
    in_flight: bool,
    retry_at: u64,
    /// The notice that the service does not answer was given already.
    told: bool,
}

/// A conversation kept up to date.
struct Slot {
    chat: ChatRoom,
    /// When the conversation was last opened or written to (the one least touched makes room for a new one).
    touched: u64,
    register: Option<Register>,
    /// Every record of it so far is on this device's disk. When one could not be written the service keeps them all.
    kept: bool,
}

/// Why a conversation is not kept up to date.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tracking {
    /// It is, now.
    Live,
    /// No meeting service is set.
    NoServer,
    /// The link has no invite secret (a knock needs a member to let this device in; a later version does that).
    NoSecret,
    /// The link does not name a conversation.
    NoLink,
    /// The conversation is local: a sample, or one made before the service was set.
    Local,
}

/// The conversations kept up to date and the meeting service they use.
pub(crate) struct Net {
    server: String,
    slots: BTreeMap<String, Slot>,
    /// Meetings made here that the service does not know yet, by their room id.
    meetings: BTreeMap<String, Register>,
    /// The devices this one is connected to peer to peer (net_peers.rs).
    links: Links,
    /// The voice channels that are watched (net_here.rs).
    voice: here::VoiceRooms,
    /// The one request for all of them (net_watch.rs).
    watches: watched::Watches,
    /// The conversations of which a record could not be written to the disk. The log in memory has it, so nothing would try again: the
    /// service must keep them until the app starts anew.
    unwritten: BTreeSet<String>,
    /// When conversations were sent to be registered in the last [`REGISTER_WINDOW_MS`].
    registered_at: Vec<u64>,
}

impl Net {
    /// No conversation yet; `server` is the meeting service's address (empty: none is set, nothing is sent).
    pub(crate) fn new(server: &str) -> Net {
        Net { server: server.trim().trim_end_matches('/').to_string(), slots: BTreeMap::new(), meetings: BTreeMap::new(), links: Links::default(), voice: here::VoiceRooms::default(), watches: watched::Watches::default(), unwritten: BTreeSet::new(), registered_at: Vec::new() }
    }

    /// No conversation yet at another `server`, by the same app with the same logs.
    pub(crate) fn moved_to(&self, server: &str) -> Net {
        Net { unwritten: self.unwritten.clone(), ..Net::new(server) }
    }

    pub(crate) fn server(&self) -> &str {
        &self.server
    }

    pub(crate) fn enabled(&self) -> bool {
        !self.server.is_empty()
    }

    /// Whether the conversation is kept up to date now.
    pub(crate) fn is_live(&self, room: &str) -> bool {
        self.slots.contains_key(room)
    }

    /// Whether this device's record `id` of `room` has not left it yet (a conversation that is not kept up to date sends nothing).
    pub(crate) fn is_waiting(&self, room: &str, id: &str) -> bool {
        self.slots.get(room).is_none_or(|slot| slot.chat.is_waiting(id))
    }

    /// Where this device's record `id` of `room` stands (one of a conversation that is not kept up to date waits).
    pub(crate) fn standing(&self, room: &str, id: &str) -> Standing {
        self.slots.get(room).map_or(Standing::OnItsWay, |slot| slot.chat.standing(id))
    }

    /// What the conversation says over its message field.
    pub(crate) fn lines(&self, room: &str) -> Vec<RoomLine> {
        self.slots.get(room).map(|slot| slot.chat.lines()).unwrap_or_default()
    }

    /// The person takes `way` out of what a line of the conversation says.
    pub(crate) fn take_way(&mut self, room: &str, way: WayOut) {
        if let Some(slot) = self.slots.get_mut(room) {
            slot.chat.take(way);
        }
    }

    /// Who is listed in the conversation and not accepted by this app.
    pub(crate) fn not_accepted(&self, room: &str) -> Vec<Refusal> {
        self.slots.get(room).map(|slot| slot.chat.not_accepted().cloned().collect()).unwrap_or_default()
    }

    /// Whether the conversation was read from the service in this run.
    pub(crate) fn was_read(&self, room: &str) -> bool {
        self.slots.get(room).is_some_and(|slot| slot.chat.was_read())
    }

    /// Puts a record an earlier run could not send back on its way.
    pub(crate) fn requeue(&mut self, room: &str, record: &Record) {
        if let Some(slot) = self.slots.get_mut(room) {
            slot.chat.requeue(&record.id, record.entry.clone());
        }
    }

    /// The records of `room` so far were written to the disk, or could not be (`kept` false: then the service keeps them all).
    pub(crate) fn stored(&mut self, room: &str, kept: bool) {
        if let Some(slot) = self.slots.get_mut(room) {
            slot.kept &= kept;
            if slot.kept {
                slot.chat.mark_stored();
            }
        }
        if !kept {
            self.unwritten.insert(room.to_string());
        }
    }

    /// Whether what arrives in `room` is on this device's disk: only then its author hears that it arrived.
    pub(crate) fn keeps(&self, room: &str) -> bool {
        self.slots.get(room).is_some_and(|slot| slot.kept)
    }

    /// The person does something in the window: whoever is away is looked for more often for a while.
    pub(crate) fn active(&mut self, now: u64) {
        self.watches.active(now);
    }

    /// The phone woke the app for a look at the conversations.
    pub(crate) fn look_now(&mut self) {
        self.watches.look_now();
    }

    /// Whether the app sleeps now but for such looks.
    pub(crate) fn set_brief(&mut self, brief: bool) {
        self.watches.set_brief(brief);
    }

    pub(crate) fn live_count(&self) -> usize {
        self.slots.len()
    }

    /// Where this device stands in the conversation (none: it is not kept up to date).
    #[cfg(test)]
    pub(crate) fn state(&self, room: &str) -> Option<Membership> {
        self.slots.get(room).map(|slot| slot.chat.state)
    }

    /// Keeps `space` up to date, showing `name`. A `fresh` conversation (made on this device) is registered first. When the device
    /// is at the limit, the conversation least touched is let go (its log and store stay; it is read again once it is opened); the
    /// answer says so with `Live` and the caller names the limit when `evicted` is set.
    pub(crate) fn track(&mut self, space: &Space, name: &str, fresh: bool, now: u64) -> (Tracking, bool) {
        if !self.enabled() {
            return (Tracking::NoServer, false);
        }
        if self.slots.contains_key(&space.id) {
            self.touch(&space.id, now);
            return (Tracking::Live, false);
        }
        let Some((room, secret)) = read_chat_link(&space.link) else {
            return (if space.link.is_empty() { Tracking::Local } else { Tracking::NoLink }, false);
        };
        let Some(secret) = secret else {
            return (Tracking::NoSecret, false);
        };
        let Some(invite) = Invite::new(&room, &secret) else {
            return (Tracking::NoLink, false);
        };
        let mut evicted = false;
        if self.slots.len() >= MAX_LIVE_ROOMS {
            let victim = self.slots.iter().min_by_key(|(_, slot)| slot.touched).map(|(id, _)| id.clone());
            if let Some(id) = victim {
                self.let_go(&id);
                evicted = true;
            }
        }
        let register = fresh.then(|| Register { invite_key: invite.invite_key(), in_flight: false, retry_at: 0, told: false });
        // Joined at once: what is written before the registration lands waits in the room's outbox (no request goes out until then).
        let mut chat = ChatRoom::new(&self.server, &room, "", RoomKind::Chat, Some(invite), name);
        chat.join();
        self.slots.insert(space.id.clone(), Slot { chat, touched: now, register, kept: !self.unwritten.contains(&space.id) });
        (Tracking::Live, evicted)
    }

    /// Whether the service has the room of a conversation that is kept up to date: nothing is left to register.
    pub(crate) fn registered(&self, room: &str) -> bool {
        self.slots.get(room).is_some_and(|slot| slot.register.is_none())
    }

    /// The conversation was opened or written to.
    pub(crate) fn touch(&mut self, room: &str, now: u64) {
        if let Some(slot) = self.slots.get_mut(room) {
            slot.touched = now;
        }
    }

    /// This device shows `name` from now on.
    pub(crate) fn rename(&mut self, name: &str) {
        for slot in self.slots.values_mut() {
            slot.chat.set_name(name);
        }
    }

    /// The conversation is left: its ticket leaves the rendezvous and its connections end, its leave goes out next, then it is let go
    /// (`reap`).
    pub(crate) fn leave(&mut self, room: &str, now: u64) {
        if let Some(slot) = self.slots.get_mut(room) {
            slot.register = None;
            if slot.chat.state == Membership::Member {
                self.links.leave(room, &slot.chat.room, slot.chat.server_now(now));
            } else {
                self.links.forget(room);
            }
            slot.chat.leave();
        }
    }

    /// Lets go of the conversations that are left or closed.
    pub(crate) fn reap(&mut self) {
        let gone: Vec<String> = self
            .slots
            .iter()
            .filter(|(_, slot)| matches!(slot.chat.state, Membership::Left | Membership::Closed))
            .map(|(room, _)| room.clone())
            .collect();
        for room in gone {
            self.let_go(&room);
        }
    }

    /// The conversation is not kept up to date any more.
    fn let_go(&mut self, key: &str) {
        if let Some(slot) = self.slots.remove(key) {
            self.watches.forget(&slot.chat.room);
        }
        self.links.forget(key);
    }

    /// Writes `entry` into the conversation: sealed and sent once the room's key is held. The record as it is listed (its id and its
    /// time are the room's), or none when the conversation is not kept up to date, the entry is empty, or this device is not in it.
    pub(crate) fn send(&mut self, room: &str, me: &Identity, entry: Entry, now: u64) -> Option<RoomEntry> {
        let slot = self.slots.get_mut(room)?;
        slot.touched = now;
        self.watches.wrote(now);
        slot.chat.send_entry(me, entry, now)
    }

    /// A meeting made here (a call card's room): registered with the service in the background, as a conversation is.
    pub(crate) fn register_meeting(&mut self, room: &str, invite_key: &str) {
        self.meetings.insert(room.to_string(), Register { invite_key: invite_key.to_string(), in_flight: false, retry_at: 0, told: false });
    }

    /// The meetings still to be registered.
    #[cfg(test)]
    pub(crate) fn meetings_waiting(&self) -> usize {
        self.meetings.len()
    }

    /// The conversations that are registered now: the one on screen, and of the others as many as the window has room for, those first that
    /// wait longest (one that failed goes behind those that were not tried).
    fn next_to_register(&self, now: u64, open: Option<&str>) -> BTreeSet<String> {
        let mut due: Vec<(u64, &String)> = self
            .slots
            .iter()
            .filter_map(|(room, slot)| slot.register.as_ref().filter(|r| !r.in_flight && now >= r.retry_at).map(|r| (r.retry_at, room)))
            .collect();
        due.sort();
        let on_screen = due.iter().filter(|(_, room)| open == Some(room.as_str()));
        let others = due.iter().filter(|(_, room)| open != Some(room.as_str())).take(REGISTER_AT_MOST.saturating_sub(self.registered_at.len()));
        on_screen.chain(others).map(|(_, room)| (*room).clone()).collect()
    }

    /// The requests to send now: each conversation's next, and the one that waits for news of all of them. A service that does not know
    /// that one is asked for each conversation, the open one more often than the others.
    pub(crate) fn jobs(&mut self, me: &Identity, now: u64, open: Option<&str>) -> Vec<Job> {
        let mut jobs = Vec::new();
        for (room, register) in &mut self.meetings {
            if !register.in_flight && now >= register.retry_at {
                register.in_flight = true;
                jobs.push(register_job(&self.server, room, &register.invite_key, What::Meeting));
            }
        }
        let watched = self.watches.covers(now);
        self.registered_at.retain(|at| now.saturating_sub(*at) < REGISTER_WINDOW_MS);
        let turn = self.next_to_register(now, open);
        for (room, slot) in &mut self.slots {
            if let Some(register) = slot.register.as_mut() {
                if turn.contains(room) {
                    register.in_flight = true;
                    self.registered_at.push(now);
                    jobs.push(register_job(&self.server, room, &register.invite_key, What::Register));
                }
                continue;
            }
            // The service is a safety net for a conversation whose members are all connected peer to peer.
            let every = if open == Some(room.as_str()) { OPEN_SYNC_MS } else { IDLE_SYNC_MS };
            let linked = self.links.devices_of(room);
            let every = if peers::everyone_linked(&slot.chat, &linked, me.device()) { every.max(LINKED_SYNC_MS) } else { every };
            // A record that came over a connection waits for its key, which only the service has.
            let every = if slot.chat.reads_again() { every.min(OPEN_SYNC_MS) } else { every };
            let every = if watched && slot.chat.is_watchable() { WATCHED } else { every };
            slot.chat.set_linked(linked.into_iter().map(str::to_string).collect());
            if let Some(call) = slot.chat.next_call(me, now, every) {
                jobs.push(call_job(&slot.chat, me, call, now));
            }
        }
        jobs.extend(if self.watches.covers_voice(now) { self.voice_watch_jobs(now) } else { self.voice_jobs(now) });
        if watched {
            jobs.extend(self.leaving_jobs(me));
            self.links.expire(now);
            jobs.extend(self.watch_jobs(me, now));
        } else {
            jobs.extend(self.peer_jobs(me, now, open));
        }
        jobs
    }

    /// The service's answer to `what` of `room` (`status` none: it did not answer): what it changed, by conversation.
    pub(crate) fn answered(&mut self, me: &Identity, room: &str, what: &What, status: Option<u16>, body: &str, now: u64) -> Vec<(String, Changes)> {
        match what {
            What::Watch(id) => self.watch_answer(me, *id, status, body, now),
            What::VoiceWatch(id) => {
                self.voice_watch_answer(*id, status, body, now);
                Vec::new()
            }
            _ => vec![(room.to_string(), self.answer(me, room, what, status, body, now))],
        }
    }

    /// The same for a request of one conversation.
    pub(crate) fn answer(&mut self, me: &Identity, room: &str, what: &What, status: Option<u16>, body: &str, now: u64) -> Changes {
        if *what == What::Meeting {
            return self.meeting_answer(room, status, now);
        }
        if *what == What::Voice {
            self.voice_answer(room, status, body);
            return Changes::default();
        }
        let Some(slot) = self.slots.get_mut(room) else {
            return Changes::default();
        };
        match what {
            What::Register => {
                let Some(register) = slot.register.as_mut() else {
                    return Changes::default();
                };
                register.in_flight = false;
                if matches!(status, Some(200 | 201 | 409)) {
                    slot.register = None;
                    return Changes::default();
                }
                register.retry_at = now + REGISTER_RETRY_MS;
                let first = !register.told;
                register.told = true;
                if status.is_none() {
                    // the service never saw it: it does not count
                    self.registered_at.pop();
                }
                Changes {
                    shown: first,
                    problem: first.then(|| Text::key(if status.is_none() { "azchat-service-down" } else { "azchat-service-refused" })),
                    ..Changes::default()
                }
            }
            What::Meeting | What::Voice | What::Watch(_) | What::VoiceWatch(_) => Changes::default(),
            What::Call(kind) => slot.chat.on_answer(me, kind, status, body, now),
            What::Announce | What::Peers | What::Unannounce => {
                self.peer_answer(room, what, status, body, now);
                Changes::default()
            }
        }
    }

    /// The service's answer to the registration of a meeting: done, or tried again after a wait. The first failure is told.
    fn meeting_answer(&mut self, room: &str, status: Option<u16>, now: u64) -> Changes {
        let Some(register) = self.meetings.get_mut(room) else {
            return Changes::default();
        };
        register.in_flight = false;
        if matches!(status, Some(200 | 201 | 409)) {
            self.meetings.remove(room);
            return Changes::default();
        }
        register.retry_at = now + REGISTER_RETRY_MS;
        let first = !register.told;
        register.told = true;
        Changes {
            shown: first,
            problem: first.then(|| Text::key(if status.is_none() { "azchat-service-down" } else { "azchat-service-refused" })),
            ..Changes::default()
        }
    }

    /// The people of the conversation as the room knows them now (this device included): none while the room has seen no member.
    pub(crate) fn people(&self, room: &str) -> Vec<Person> {
        self.slots
            .get(room)
            .map(|slot| {
                slot.chat
                    .members()
                    .map(|m| Person { device: m.device.clone(), name: m.name.clone() })
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// `POST /rooms` for a conversation (`What::Register`) or a meeting (`What::Meeting`) made here: its id and its invite key.
fn register_job(server: &str, room: &str, invite_key: &str, what: What) -> Job {
    let kind = if what == What::Meeting { RoomKind::Meeting } else { RoomKind::Chat };
    let body = serde_json::json!({ "room": room, "invite_key": invite_key, "kind": kind.as_str() });
    Job {
        room: room.to_string(),
        what,
        method: "POST",
        url: format!("{server}/rooms"),
        body: body.to_string().into_bytes(),
        headers: Vec::new(),
        timeout_secs: HTTP_TIMEOUT_SECS,
    }
}

/// A room's request, signed when it changes something.
fn call_job(chat: &ChatRoom, me: &Identity, call: Call, now: u64) -> Job {
    let headers = if call.signed {
        let ts = chat.server_now(now);
        Vec::from(me.request_headers(call.method, &call.path, ts, &call.body))
    } else {
        Vec::new()
    };
    Job {
        room: chat.room.clone(),
        what: What::Call(call.what.clone()),
        method: call.method,
        url: call.url(&chat.server),
        body: call.body,
        headers,
        timeout_secs: HTTP_TIMEOUT_SECS,
    }
}

/// A message of someone else that arrived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fresh {
    pub sender: String,
    pub name: String,
    pub text: String,
    /// It mentions this device.
    pub mentions_me: bool,
}

/// What an answer's records did to a conversation.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Landed {
    /// What the store keeps: the records that were new to the log.
    pub records: Vec<Record>,
    /// The messages of others among them, oldest first.
    pub fresh: Vec<Fresh>,
    /// The newest time among the records (the conversation's activity).
    pub newest: u64,
}

/// Folds the records of `changes` into `log`. A record the log has seen (read again from the service after a restart, or this
/// device's own message that is listed already) changes nothing and is not kept twice.
pub(crate) fn land(log: &mut Log, changes: &Changes, me: &str) -> Landed {
    let mut landed = Landed::default();
    for opened in &changes.entries {
        let mut record = Record::of(opened);
        // After a restart the room starts empty and the log does not: the id may be the one of another member's record there.
        let anothers = match log.get(&record.id) {
            Some(message) => message.sender != record.sender,
            None => log.has(&record.id) && record.entry.kind == Kind::Msg,
        };
        if anothers {
            record.id = azul_room_core::chatroom::other_id(&record.id, &record.sender);
        }
        if log.has(&record.id) {
            continue;
        }
        match log.apply(&record) {
            Applied::New => {
                if record.sender != me && record.entry.kind == Kind::Msg {
                    landed.fresh.push(Fresh {
                        sender: record.sender.clone(),
                        name: record.entry.name.clone(),
                        text: record.entry.text.clone(),
                        mentions_me: record.entry.mentions.iter().any(|m| m == me),
                    });
                }
            }
            Applied::Changed | Applied::Waiting => {}
            Applied::Duplicate | Applied::Ignored => continue,
        }
        landed.newest = landed.newest.max(record.entry.ts);
        landed.records.push(record);
    }
    landed
}

/// What a conversation says about itself, to be said again to somebody who was let in: the team, the topic, the channels.
pub(crate) fn told_again(log: &Log) -> Vec<Entry> {
    let places = log.places();
    let mut out = Vec::new();
    if let Some(name) = places.team() {
        out.push(Entry::place(place::TEAM, name, "", None, true, 0));
    }
    if let Some((name, topic)) = places.topic() {
        out.push(Entry::place(place::TOPIC, name, topic, None, true, 0));
    }
    for channel in places.channels() {
        let what = if channel.voice { place::VOICE } else { place::TEXT };
        out.push(Entry::place(what, &channel.name, "", Some(&channel.link), true, 0));
    }
    out
}

/// The people of a space once the room lists its members: what the space knew (a person picked before they joined) with the names and
/// the members the room says, in the order the space had them and the new ones after.
pub(crate) fn merged_people(known: &[Person], listed: Vec<Person>) -> Vec<Person> {
    let mut people = known.to_vec();
    for member in listed {
        match people.iter_mut().find(|p| p.device == member.device) {
            Some(person) => {
                if !member.name.is_empty() {
                    person.name = member.name;
                }
            }
            None => people.push(member),
        }
    }
    people
}

/// Whether the messages that arrived in `space` are announced: not while the person reads it, not in a request, not when the
/// notifications are off; a conversation that is muted announces only what mentions this device.
pub(crate) fn should_notify(space: &Space, notifications: bool, is_open: bool, mentioned: bool) -> bool {
    notifications && !is_open && space.state != SpaceState::Request && (!space.muted || mentioned)
}

/// The most characters of a message a notification shows.
const NOTIFICATION_CHARS: usize = 120;

/// What a notification says: the last sender and the start of the text, and how many more arrived.
pub(crate) fn notification_body(name: &str, text: &str, count: usize) -> String {
    let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut shown: String = flat.chars().take(NOTIFICATION_CHARS).collect();
    if flat.chars().count() > NOTIFICATION_CHARS {
        shown.push('…');
    }
    let head = if name.is_empty() { shown } else { format!("{name}: {shown}") };
    if count > 1 {
        format!("{head} (+{})", count - 1)
    } else {
        head
    }
}

#[cfg(test)]
#[path = "net_test.rs"]
mod net_test;
