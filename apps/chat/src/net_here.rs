//! Who is here: the people whose device is reachable, the ones who write just now, and the ones in a voice channel. Nothing of it is a
//! record: it is true for some seconds and then forgotten.
//!
//! - A person is HERE while their device is connected, or was listed on a conversation's rendezvous a moment ago.
//! - A person WRITES when their device says so over its connection ([`typing_bytes`], every few seconds while they do). A device that is
//!   not connected says nothing: the sign is only for people who are here.
//! - A voice channel is a meeting of AzMeet; who is in it is on the meeting's rendezvous. AzMeet has a key of its own, so AzChat hands it a
//!   pseudonym with the link ([`entry_link`]), AzMeet announces it, and the conversation's members know whose it is ([`alias_of`]): to
//!   anybody else it is a random word.

use std::collections::BTreeMap;

use azul_room_core::{crypto::sha256_hex, watch::BACK_WAIT_SECS};

use super::{Job, Net, What, HTTP_TIMEOUT_SECS};

/// The kind and the version byte of a device's word that its person writes (1 and 2 are the records' and the list of records).
const KIND_TYPING: u8 = 0x54;
const TYPING_VERSION: u8 = 1;
/// How often a device says that its person writes (ms), and how long the others believe it.
pub(crate) const TYPING_EVERY_MS: u64 = 3_000;
pub(crate) const TYPING_FOR_MS: u64 = 6_000;
/// How long a device that is online but not connected counts as here after the last list (ms): longer than the service holds a request
/// with the window behind, and a second try.
const HERE_FOR_MS: u64 = (BACK_WAIT_SECS + 45) * 1000;
/// How often a voice channel that is shown is read (ms).
const VOICE_EVERY_MS: u64 = 6_000;
/// The most voice channels that are read, and the most people one is said to hold.
const MAX_VOICE: usize = 24;
const MAX_IN_VOICE: usize = 50;
/// The letters of a pseudonym.
const ALIAS_LEN: usize = 24;

/// What a device sends the others of conversation `room` while its person writes there.
#[must_use]
pub(crate) fn typing_bytes(room: &str) -> Vec<u8> {
    let mut out = vec![KIND_TYPING, TYPING_VERSION];
    out.extend_from_slice(room.as_bytes());
    out
}

/// The conversation a device says its person writes in.
pub(crate) fn read_typing(bytes: &[u8]) -> Option<&str> {
    match bytes {
        [KIND_TYPING, TYPING_VERSION, room @ ..] => std::str::from_utf8(room).ok().filter(|r| azul_room_core::crypto::is_id(r)),
        _ => None,
    }
}

/// The word that stands for device `device` in meeting `room`. The meeting's `secret` is in it: the service knows the room and the
/// devices, and could otherwise work the word out and learn whose AzMeet a person's is.
#[must_use]
pub(crate) fn alias_of(room: &str, secret: &str, device: &str) -> String {
    let mut word = sha256_hex(format!("azchat/voice/v1\n{room}\n{secret}\n{device}").as_bytes());
    word.truncate(ALIAS_LEN);
    word
}

/// The link of a meeting with how this person enters it: their pseudonym, the microphone, the sound and the camera. An AzMeet that does
/// not know these words passes them over.
#[must_use]
pub(crate) fn entry_link(link: &str, me: &str, mic: bool, sound: bool, camera: Option<bool>) -> String {
    let (place, secret) = link.split_once('#').unwrap_or((link, ""));
    let room = place.rsplit('/').next().unwrap_or_default();
    let mut out = format!("{place}?as={}", alias_of(room, secret, me));
    if !mic {
        out.push_str("&mic=off");
    }
    if !sound {
        out.push_str("&sound=off");
    }
    if let Some(on) = camera {
        out.push_str(if on { "&cam=on" } else { "&cam=off" });
    }
    if !secret.is_empty() {
        out.push('#');
        out.push_str(secret);
    }
    out
}

/// The voice channels that are watched, and who was last seen in each (their pseudonyms).
#[derive(Debug, Default)]
pub(crate) struct VoiceRooms {
    rooms: BTreeMap<String, VoiceRoom>,
}

#[derive(Debug, Default)]
struct VoiceRoom {
    /// The secret of the meeting's link.
    secret: String,
    read_at: u64,
    busy: bool,
    here: Vec<String>,
}

/// The pseudonyms of an answer of `GET /rooms/<room>/peers` for a meeting: one per device in the call, empty for one that gave none.
/// A device that only keeps the chat is not in the call.
fn in_call(body: &str) -> Vec<String> {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(body) else { return Vec::new() };
    json.get("peers")
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .filter(|p| !p.get("chat_only").and_then(|v| v.as_bool()).unwrap_or(false))
                .take(MAX_IN_VOICE)
                .map(|p| p.get("name").and_then(|v| v.as_str()).filter(|n| n.len() == ALIAS_LEN).unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

impl VoiceRooms {
    /// The meetings that are watched.
    pub(super) fn watched(&self) -> impl Iterator<Item = &str> {
        self.rooms.keys().map(String::as_str)
    }
}

impl Net {
    /// The voice channels the window shows, each with its link: only these are read.
    pub(crate) fn watch_voice(&mut self, rooms: &[(String, String)]) {
        self.voice.rooms.retain(|room, _| rooms.iter().any(|(r, _)| r == room));
        for (room, link) in rooms.iter().take(MAX_VOICE) {
            let secret = link.split_once('#').map_or("", |(_, secret)| secret);
            secret.clone_into(&mut self.voice.rooms.entry(room.clone()).or_default().secret);
        }
    }

    /// The reads of voice channels that are due.
    pub(super) fn voice_jobs(&mut self, now: u64) -> Vec<Job> {
        let server = self.server.clone();
        self.voice
            .rooms
            .iter_mut()
            .filter(|(_, v)| !v.busy && (v.read_at == 0 || now.saturating_sub(v.read_at) >= VOICE_EVERY_MS))
            .map(|(room, v)| {
                v.busy = true;
                v.read_at = now;
                Job { room: room.clone(), what: What::Voice, method: "GET", url: format!("{server}/rooms/{room}/peers"), body: Vec::new(), headers: Vec::new(), timeout_secs: HTTP_TIMEOUT_SECS }
            })
            .collect()
    }

    /// The answer to such a read. A meeting the service does not know (nobody was in it for long) is empty.
    pub(super) fn voice_answer(&mut self, room: &str, status: Option<u16>, body: &str) {
        let Some(voice) = self.voice.rooms.get_mut(room) else { return };
        voice.busy = false;
        match status {
            Some(200) => voice.here = in_call(body),
            Some(404 | 410) => voice.here.clear(),
            _ => {}
        }
    }

    /// Who is in the watched voice channels: for each person their device where one of `devices` stands behind the pseudonym.
    pub(crate) fn in_voice(&self, devices: &[String]) -> BTreeMap<String, Vec<String>> {
        self.voice
            .rooms
            .iter()
            .filter(|(_, v)| !v.here.is_empty())
            .map(|(room, v)| {
                let known: BTreeMap<String, &String> = devices.iter().map(|d| (alias_of(room, &v.secret, d), d)).collect();
                (room.clone(), v.here.iter().map(|alias| known.get(alias).map(|d| (*d).clone()).unwrap_or_default()).collect())
            })
            .collect()
    }

    /// The devices that are here now.
    pub(crate) fn present(&self, now: u64) -> std::collections::BTreeSet<String> {
        self.links.present(now, HERE_FOR_MS)
    }
}

#[cfg(test)]
#[path = "net_here_test.rs"]
mod net_here_test;
