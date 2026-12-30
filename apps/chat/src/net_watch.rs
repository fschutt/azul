//! What this device asks the service for all its conversations: one request (`POST /sync`, [`azul_room_core::watch`]), and only while it
//! is needed. A conversation whose members are all connected needs nothing (net_peers.rs carries it). While a member is away the
//! service is asked now and then. While one is online and cannot be reached, the service holds the request until something changes. The
//! same request lists this device's endpoint, so there are no announcements of their own. What a conversation sends (a message for
//! somebody who is away, a key, its record) stays a request of its own.
//!
//! The voice channels that are shown have a second request without this device's id: their meetings are not tied to it.
//!
//! What a conversation needs, and which of the connected devices asks for it, is said by [`azul_room_core::duty`], for AzMeet too. The
//! devices tell each other over their connections ([`Net::duty_out`], [`Net::duty_in`]).
//!
//! A service that does not know the request answers 404; then every conversation asks for itself as before (net.rs, net_peers.rs).

use std::collections::{BTreeMap, BTreeSet};

use azul_room_core::{
    chatroom::{Changes, Membership},
    crypto::{Identity, SignedRequest},
    duty::{self, Duty, Facts, Read, Word},
    watch::{host_of, Ask, Need, Node, Request, Seen, Watch, PATH},
};

use super::{peers::{self, Out}, Job, Net, What};

/// How often the devices that were listed are looked at again for a dial that found nobody (ms): no request goes out for it.
const LOOK_AGAIN_MS: u64 = 1_000;
/// How often the service is asked for somebody who connects and is not known (ms).
const STRANGERS_MS: u64 = 10_000;

/// The two requests, and whether the window is in front.
#[derive(Debug, Default)]
pub(super) struct Watches {
    rooms: Watch,
    voice: Watch,
    /// Which of the connected devices asks for each conversation.
    duty: Duty,
    front: bool,
    looked_at: u64,
    /// Somebody who is not known is connected, and when the service was last asked for that.
    stranger: bool,
    strangers_at: u64,
}

impl Watches {
    /// Whether the one request speaks for the conversations (false: the service does not know it).
    pub(super) fn covers(&self, now: u64) -> bool {
        self.rooms.covers(now)
    }

    /// The same for the voice channels.
    pub(super) fn covers_voice(&self, now: u64) -> bool {
        self.voice.covers(now)
    }

    /// The person starts to do something: the service is asked when its last answer is old.
    pub(super) fn active(&mut self, now: u64) {
        self.rooms.active(now);
    }

    /// The phone woke the app for a look: the service is asked now.
    pub(super) fn look_now(&mut self) {
        self.rooms.ask_now();
    }

    /// The app is not on the screen and sleeps but for such looks: the service holds no request for it.
    pub(super) fn set_brief(&mut self, brief: bool) {
        self.rooms.set_brief(brief);
    }

    /// The person wrote something: who is in the conversation is asked again when that was a while ago.
    pub(super) fn wrote(&mut self, now: u64) {
        self.rooms.wrote(now);
    }

    /// Somebody who is not known says that they are a member.
    pub(super) fn ask_for_strangers(&mut self) {
        self.stranger = true;
    }

    /// The conversation is let go.
    pub(super) fn forget(&mut self, room: &str) {
        self.rooms.forget(room);
        self.duty.forget(room);
    }

    /// This device runs on battery: the others ask first.
    pub(super) fn set_saves(&mut self, saves: bool) {
        self.duty.set_saves(saves);
    }
}

/// The request as a job: signed when it lists this device's endpoint.
fn job(server: &str, request: Request, what: What, me: Option<(&Identity, u64)>) -> Job {
    let headers = match me {
        Some((me, ts)) if request.signed => {
            Vec::from(me.request_headers(&SignedRequest { server, method: "POST", path: PATH, ts, body: &request.body }))
        }
        _ => Vec::new(),
    };
    Job { room: String::new(), what, method: "POST", url: format!("{server}{PATH}"), body: request.body, headers, timeout_secs: request.timeout_secs }
}

impl Net {
    /// The window came to the front or went behind.
    pub(crate) fn set_front(&mut self, front: bool) {
        self.watches.front = front;
    }

    /// The one request for the conversations, when it is due.
    pub(super) fn watch_jobs(&mut self, me: &Identity, now: u64) -> Vec<Job> {
        let node = self.links.announcing().then(|| Node { id: self.links.node().to_string(), ticket: self.links.ticket().to_string(), host: host_of(&self.server) });
        let host = host_of(&self.server);
        let answers = self.watches.rooms.covers(now) && !self.watches.rooms.failing();
        let duty_me = duty::Me { device: me.device(), host: &host, answers, front: self.watches.front };
        let mut asks = Vec::new();
        for (key, slot) in self.slots.iter_mut().filter(|(_, slot)| slot.register.is_none() && slot.chat.is_watchable()) {
            let brought = slot.chat.take_brought();
            if brought.new {
                self.watches.rooms.heard(now);
            }
            self.watches.duty.brought(&slot.chat.room, &brought.names, now);
            let member = slot.chat.state == Membership::Member;
            let others: Vec<&str> = slot.chat.members().map(|m| m.device.as_str()).filter(|d| *d != me.device()).collect();
            self.links.enter(key);
            let linked: BTreeSet<String> = self.links.devices_of(key).into_iter().map(String::from).collect();
            let facts = Facts {
                member,
                reads_again: slot.chat.reads_again(),
                in_call: false,
                connects: true,
                others: &others,
                linked: &linked,
                recent: &self.links.recent_of(key),
            };
            let plan = self.watches.duty.plan(&duty_me, &slot.chat.room, &facts, |name| slot.chat.has(name), now);
            if plan.ask {
                self.watches.rooms.ask_now();
            }
            asks.push(Ask {
                room: slot.chat.room.clone(),
                seen: slot.chat.seen(),
                stored: slot.chat.stored(),
                // Only a member's device announces: the others would not accept the signature.
                announce: member,
                chat_only: true,
                alias: String::new(),
                need: plan.need,
            });
        }
        self.watches.stranger |= self.links.wants_word(now);
        if self.watches.stranger && now.saturating_sub(self.watches.strangers_at) >= STRANGERS_MS {
            self.watches.stranger = false;
            self.watches.strangers_at = now;
            self.watches.rooms.ask_now();
        }
        if now.saturating_sub(self.watches.looked_at) >= LOOK_AGAIN_MS {
            self.watches.looked_at = now;
            self.links.look_again(now);
        }
        let front = self.watches.front;
        let (links, server) = (&mut self.links, self.server.as_str());
        let request = self.watches.rooms.next(now, front, Some(me.device()), node.as_ref(), &asks, |room| links.own_sig(me, server, room));
        let ts = self.watches.rooms.server_now(now);
        request.map(|r| job(&self.server, r.clone(), What::Watch(r.id), Some((me, ts)))).into_iter().collect()
    }

    /// The one request for the voice channels that are shown, when it is due: only while the window is in front.
    pub(super) fn voice_watch_jobs(&mut self, now: u64) -> Vec<Job> {
        let asks: Vec<Ask> = self
            .voice
            .watched()
            .map(|room| Ask { room: room.to_string(), seen: Seen::default(), stored: 0, announce: false, chat_only: true, alias: String::new(), need: Need::Guests })
            .collect();
        if !self.watches.front {
            return Vec::new();
        }
        let request = self.watches.voice.next(now, self.watches.front, None, None, &asks, |_| String::new());
        request.map(|r| job(&self.server, r.clone(), What::VoiceWatch(r.id), None)).into_iter().collect()
    }

    /// The service's answer to the one request: what it changed, by conversation.
    pub(super) fn watch_answer(&mut self, me: &Identity, id: u64, status: Option<u16>, body: &str, now: u64) -> Vec<(String, Changes)> {
        let answer = self.watches.rooms.on_answer(id, status, body, now);
        let mut news: BTreeMap<String, _> = answer.news.into_iter().map(|n| (n.room, (n.status, n.sync))).collect();
        let mut out = Vec::new();
        for room in &answer.rooms {
            // The conversation may have been left while the request was on its way.
            let Some((key, slot)) = self.slots.iter_mut().find(|(_, slot)| slot.chat.room == *room) else { continue };
            let (status, sync) = news.remove(room).unwrap_or((200, None));
            // Something was read, even if a connection had brought all of it: then it is on the disk, and the service hears so.
            let read = sync.is_some();
            let changes = slot.chat.on_watched(me, status, sync, now);
            let whole = !answer.more && !slot.chat.reads_again();
            let read_now = Read { sent_at: answer.sent_at, whole, rev: slot.chat.seen().members_rev, here: "" };
            self.watches.duty.answered(room, &read_now, now);
            if slot.chat.state == Membership::Member && self.links.announcing() {
                // Every conversation is listed again, also an empty one: a device that is not in the list went.
                if let Some(peers) = self.watches.rooms.peers_of(room) {
                    let listed = peers::parse_peers(&peers);
                    let recent: BTreeSet<String> = listed.iter().filter(|p| p.recent).filter_map(|p| p.device.clone()).collect();
                    let verified = peers::verified_peers(&slot.chat, listed, self.links.node());
                    self.links.enter(key);
                    self.links.only_members(key, &slot.chat.members().map(|m| m.device.as_str()).collect());
                    self.links.listed(key, &verified, now);
                    self.links.set_recent(key, recent);
                }
            }
            if read || changes != Changes::default() {
                out.push((key.clone(), changes));
            }
        }
        out
    }

    /// What this device says to the connected ones about asking the service: one message for each connection.
    pub(crate) fn duty_out(&mut self, now: u64) -> Vec<Out> {
        let mut words: BTreeMap<u64, Vec<Word>> = BTreeMap::new();
        if !self.watches.covers(now) {
            // Every conversation asks for itself: nobody may rely on this device.
            return Vec::new();
        }
        for (key, slot) in &self.slots {
            let Some(word) = self.watches.duty.word(&slot.chat.room, now) else { continue };
            let handles = self.links.handles_of(key);
            let linked: BTreeSet<String> = handles.iter().map(|(_, device)| device.clone()).collect();
            let listeners = self.watches.duty.listeners(&word, &linked, now);
            for (handle, _) in handles.iter().filter(|(_, device)| listeners.contains(device)) {
                words.entry(*handle).or_default().push(word.clone());
            }
        }
        words.into_iter().map(|(handle, words)| Out { handle, bytes: duty::encode(&words) }).collect()
    }

    /// What the device behind connection `handle` says about asking the service: heard only for the conversations the connection
    /// carries. False for any other message.
    pub(crate) fn duty_in(&mut self, handle: u64, bytes: &[u8], now: u64) -> bool {
        let Some(words) = duty::decode(bytes) else { return false };
        for word in words {
            let Some(key) = self.carried(handle, &word.room) else { continue };
            if let Some(device) = self.links.device_at(handle, &key) {
                self.watches.duty.heard(&device, word, now);
            }
        }
        true
    }

    /// Whether this device runs on battery.
    pub(crate) fn set_saves(&mut self, saves: bool) {
        self.watches.set_saves(saves);
    }

    /// The service's answer to the request for the voice channels.
    pub(super) fn voice_watch_answer(&mut self, id: u64, status: Option<u16>, body: &str, now: u64) {
        let answer = self.watches.voice.on_answer(id, status, body, now);
        for news in &answer.news {
            let peers = self.watches.voice.peers_of(&news.room).unwrap_or_default();
            self.voice_answer(&news.room, Some(news.status), &peers);
        }
    }
}

#[cfg(test)]
#[path = "net_watch_test.rs"]
mod net_watch_test;
