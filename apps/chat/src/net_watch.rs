//! One request for all conversations of this device (`POST /sync`, [`azul_room_core::watch`]): the service holds it until something
//! changes, so nothing is asked for every few seconds. It takes the place of each conversation's reads, of the reads of its rendezvous
//! and of its announcements. What a conversation sends (a message, a key, its record) stays a request of its own.
//!
//! The voice channels that are shown have a second request without this device's id: their meetings are not tied to it.
//!
//! A service that does not know the request answers 404; then every conversation asks for itself as before (net.rs, net_peers.rs).

use azul_room_core::{
    chatroom::{Changes, Membership},
    crypto::Identity,
    watch::{Ask, Node, Request, Seen, Watch, PATH},
};

use super::{peers, Job, Net, What};

/// How often the devices that were listed are looked at again for a dial that found nobody (ms): no request goes out for it.
const LOOK_AGAIN_MS: u64 = 15_000;

/// The two requests, and whether the window is in front.
#[derive(Debug, Default)]
pub(super) struct Watches {
    rooms: Watch,
    voice: Watch,
    front: bool,
    looked_at: u64,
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

    /// The conversation is let go.
    pub(super) fn forget(&mut self, room: &str) {
        self.rooms.forget(room);
    }
}

/// The request as a job: signed when it lists this device's endpoint.
fn job(server: &str, request: Request, what: What, me: Option<(&Identity, u64)>) -> Job {
    let headers = match me {
        Some((me, ts)) if request.signed => Vec::from(me.request_headers("POST", PATH, ts, &request.body)),
        _ => Vec::new(),
    };
    Job { room: String::new(), what, method: "POST", url: format!("{server}{PATH}"), body: request.body, headers, timeout_secs: request.timeout_secs }
}

impl Net {
    /// The window came to the front or went behind: in front, a message is there within two seconds, behind within fifteen.
    pub(crate) fn set_front(&mut self, front: bool) {
        self.watches.front = front;
    }

    /// The one request for the conversations, when it is due.
    pub(super) fn watch_jobs(&mut self, me: &Identity, now: u64) -> Vec<Job> {
        let node = self.links.announcing().then(|| Node { id: self.links.node().to_string(), ticket: self.links.ticket().to_string() });
        let asks: Vec<Ask> = self
            .slots
            .values()
            .filter(|slot| slot.register.is_none() && slot.chat.is_watchable())
            .map(|slot| Ask {
                room: slot.chat.room.clone(),
                seen: slot.chat.seen(),
                // Only a member's device announces: the others would not accept the signature.
                announce: slot.chat.state == Membership::Member,
                chat_only: true,
                soon: slot.chat.reads_again(),
            })
            .collect();
        let front = self.watches.front;
        let sign = |room: &str| node.as_ref().map(|n| me.sign_peer(room, &n.id, &n.ticket)).unwrap_or_default();
        let request = self.watches.rooms.next(now, front, Some(me.device()), node.as_ref(), &asks, sign);
        if now.saturating_sub(self.watches.looked_at) >= LOOK_AGAIN_MS {
            self.watches.looked_at = now;
            self.links.look_again(now);
        }
        let ts = self.watches.rooms.server_now(now);
        request.map(|r| job(&self.server, r.clone(), What::Watch(r.id), Some((me, ts)))).into_iter().collect()
    }

    /// The one request for the voice channels that are shown, when it is due.
    pub(super) fn voice_watch_jobs(&mut self, now: u64) -> Vec<Job> {
        let asks: Vec<Ask> = self
            .voice
            .watched()
            .map(|room| Ask { room: room.to_string(), seen: Seen::default(), announce: false, chat_only: true, soon: false })
            .collect();
        let request = self.watches.voice.next(now, self.watches.front, None, None, &asks, |_| String::new());
        request.map(|r| job(&self.server, r.clone(), What::VoiceWatch(r.id), None)).into_iter().collect()
    }

    /// The service's answer to the one request: what it changed, by conversation.
    pub(super) fn watch_answer(&mut self, me: &Identity, id: u64, status: Option<u16>, body: &str, now: u64) -> Vec<(String, Changes)> {
        let answer = self.watches.rooms.on_answer(id, status, body, now);
        let mut news: std::collections::BTreeMap<String, _> = answer.news.into_iter().map(|n| (n.room, (n.status, n.sync))).collect();
        let mut out = Vec::new();
        for room in &answer.rooms {
            // The conversation may have been left while the request was on its way.
            let Some((key, slot)) = self.slots.iter_mut().find(|(_, slot)| slot.chat.room == *room) else { continue };
            let (status, sync) = news.remove(room).unwrap_or((200, None));
            let changes = slot.chat.on_watched(me, status, sync, now);
            if slot.chat.state == Membership::Member && self.links.announcing() {
                // Every conversation is listed again, also an empty one: a device that is not in the list went.
                if let Some(peers) = self.watches.rooms.peers_of(room) {
                    let verified = peers::verified_peers(&slot.chat, peers::parse_peers(&peers), self.links.node());
                    self.links.enter(key);
                    self.links.listed(key, &verified, now);
                }
            }
            if changes != Changes::default() {
                out.push((key.clone(), changes));
            }
        }
        out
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
