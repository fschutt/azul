//! Who asks the service for a room, and how often: one rule for AzChat and AzMeet. Plain bookkeeping: no socket, no clock, no window.
//!
//! Among the devices of a room that are connected to each other exactly one asks: the one with the lowest device id, those on battery
//! last. There is no vote. Every connected device says in a [`Word`] how the room is asked for on its side, and each one works out the
//! same choice from that, as the plan for the media of a call does (AzMeet's `routes.rs`). One device asks for all rooms in one
//! request, so the same choice in every room is the cheapest.
//!
//! - The others rely on it only as long as it says so: a word comes every [`BEAT_MS`], and after [`SILENT_MS`] without one, or when the
//!   connection ends, the next device takes over.
//! - A device relies only on one that comes before it in that order. So nobody waits for somebody who waits for them, and what one
//!   hears travels along: whoever relies on another says the age of what that one knows as its own.
//! - Two halves of a room that do not see each other have a device each that asks. A device that is connected to nobody asks itself. An
//!   older app says no word: it asks by itself, and nobody relies on it.
//!
//! A word is a hint and never a fact. It can only make a device ask the service itself: members, admissions and keys come from there
//! and are checked by their signatures. Whoever claims to ask and holds something back delays it, and cannot suppress it: each device
//! asks by itself once in a while ([`LOOK_MS`], [`CALL_LOOK_MS`]), every one at a time of its own, and what one of them finds all of
//! them hear. A device that is caught, or that sends the others to the service for nothing, is not listened to for [`IGNORED_MS`].
//!
//! A hint counts only when its device read the service later than this one did ([`Word::read`]): an honest one then knows more. It is
//! followed again as often as it is said, or a false hint could switch off a true one that comes later.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use crate::watch::Need;

/// Kind byte of the words, between peers.
pub const KIND_DUTY: u8 = 14;
const DUTY_VERSION: u8 = 1;
/// The most rooms one message speaks of, and the most ids of messages a word names.
const MAX_WORDS: usize = 64;
const MAX_NEWS: usize = 8;
/// The longest texts of a word: a name or a hash, and a room or a host.
const MAX_NAME: usize = 64;
const MAX_PLACE: usize = 255;
/// How often a device says its word when nothing changed, and how long it is believed (ms).
pub const BEAT_MS: u64 = 20_000;
pub const SILENT_MS: u64 = 50_000;
/// How long a member may be gone before the room is asked for because of it (ms): most come back at once.
const UNLINKED_MS: u64 = 20_000;
/// How soon after a connection ended the service is asked once, by the first of the devices (ms), and how often at the most: whoever
/// left the room closes the connections, and the next message needs a new key.
const LOST_MS: u64 = 2_000;
const LOST_AGAIN_MS: u64 = 10_000;
/// How long the devices that come before this one have to say that they ask (ms): the need of all of them came at the same moment.
const FIRST_COME_MS: u64 = 3_000;
/// How often a device that relies on another asks by itself (ms): at least, and in a call.
const LOOK_MS: u64 = 55 * 60_000;
const CALL_LOOK_MS: u64 = 40 * 60_000;
/// In a call one of those who do not ask looks about this often (ms), however many they are.
const CALL_CHECK_MS: u64 = 10 * 60_000;
/// How old the last answer behind a word may be (ms): with a request that is held, and with one now and then.
const HELD_AGE_MS: u64 = 330_000;
const QUIET_AGE_MS: u64 = 35 * 60_000;
/// So many hints within that time that led to nothing, and the device is not listened to for as long (ms).
const STRIKES: u32 = 3;
const IGNORED_MS: u64 = 60 * 60_000;
/// How long after a change a device that asks must know of it (ms).
const BEHIND_MS: u64 = 60_000;
/// How long before its answer came a held request looked at the room at the latest (ms).
const ANSWER_MS: u64 = 3_000;
/// The most hints that are looked up at the same time.
const MAX_CLAIMS: usize = 16;

/// How a device hears of a room from the service, and what it knows from there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Word {
    pub room: String,
    /// The service it asks: a room of the same name elsewhere is another one.
    pub host: String,
    /// How the service is asked, by itself or by the device it relies on: 0 not, 1 now and then, 2 the same with a window in front, 3 for
    /// guests, 4 for everything.
    pub covers: u8,
    /// Since the last answer that rests on (seconds).
    pub age: u32,
    /// Since the service answered this device itself (seconds).
    pub read: u32,
    /// The service's count of the changes of the members, as this device read it last.
    pub rev: u64,
    /// The messages the service had for this device ([`crate::chatroom::record_name`]), the newest last, whoever has them already.
    #[serde(default)]
    pub news: Vec<String>,
    /// Who is in the call ([`crate::watch::Watch::here`]); empty outside one.
    #[serde(default)]
    pub here: String,
    /// It runs on battery.
    #[serde(default)]
    pub saves: bool,
}

impl Word {
    fn is_short(&self) -> bool {
        let names = self.news.len() <= MAX_NEWS && self.news.iter().chain([&self.here]).all(|name| name.len() <= MAX_NAME);
        names && self.room.len() <= MAX_PLACE && self.host.len() <= MAX_PLACE
    }
}

/// The words of a device for the rooms it shares with another.
#[must_use]
pub fn encode(words: &[Word]) -> Vec<u8> {
    let mut bytes = vec![KIND_DUTY, DUTY_VERSION];
    bytes.extend(serde_json::to_vec(&words[..words.len().min(MAX_WORDS)]).unwrap_or_default());
    bytes
}

/// Words read back; `None` for any other kind, another version, or more than one message holds.
#[must_use]
pub fn decode(bytes: &[u8]) -> Option<Vec<Word>> {
    match bytes {
        [KIND_DUTY, DUTY_VERSION, json @ ..] => serde_json::from_slice(json)
            .ok()
            .filter(|words: &Vec<Word>| words.len() <= MAX_WORDS && words.iter().all(Word::is_short)),
        _ => None,
    }
}

/// How a room stands, as the app sees it.
#[derive(Debug, Clone, Copy)]
pub struct Facts<'a> {
    /// This device is a member (else it asks to be let in).
    pub member: bool,
    /// A record waits for its key, or more follows.
    pub reads_again: bool,
    /// It is the room of the call, or of the waiting room.
    pub in_call: bool,
    /// The app connects to the members of this room while they are online.
    pub connects: bool,
    /// The devices of the other members, those that are connected, and those that asked the service a moment ago.
    pub others: &'a [&'a str],
    pub linked: &'a BTreeSet<String>,
    pub recent: &'a BTreeSet<String>,
}

/// This device: its id, the service it asks, and whether that answers.
#[derive(Debug, Clone, Copy)]
pub struct Me<'a> {
    pub device: &'a str,
    pub host: &'a str,
    pub answers: bool,
    /// The window is in front: this device asks more often, and relies only on one that does too.
    pub front: bool,
}

/// What to do for a room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    /// What this device asks for by itself.
    pub need: Need,
    /// The service is to be asked now.
    pub ask: bool,
}

/// What an answer of the service said about a room.
#[derive(Debug, Clone, Copy)]
pub struct Read<'a> {
    /// When the request went out. A claim that came later is not judged by it.
    pub sent_at: u64,
    /// The answer held everything (nothing more follows).
    pub whole: bool,
    pub rev: Option<u64>,
    /// Who is in the call, for everybody who read the list, also one who only looks at the room.
    pub here: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum What {
    Rev(u64),
    News(String),
    /// Somebody came to the call or left it; with what this device knew then.
    Here { claimed: String, known: String },
}

/// A hint that is being looked up.
#[derive(Debug, Clone)]
struct Claim {
    device: String,
    what: What,
    key: String,
    at: u64,
    /// The service has answered since.
    looked: bool,
}

#[derive(Debug, Default)]
struct Room {
    /// The last word of each connected device, and when it came.
    heard: BTreeMap<String, (Word, u64)>,
    /// What was said to each last, and when.
    said: BTreeMap<String, (Word, u64)>,
    /// Since when somebody is gone, and since when everybody is there. An app whose person left the room may take a connection again and
    /// again for a moment: somebody is back only after a while.
    unlinked_at: Option<u64>,
    whole_since: Option<u64>,
    /// The members that were connected, and since when one of them is not.
    had: BTreeSet<String>,
    lost_at: Option<u64>,
    /// When the service answered this device last, and when it first said the count of changes known now.
    answered_at: Option<u64>,
    /// When the service said something last, and how old that may be at the most: what others read before then is known here.
    told_at: u64,
    read_at: u64,
    /// When it was last to be asked because of what [`Plan::ask`] says.
    asked_at: u64,
    /// The device this one relies on, and since when nobody asks who could.
    relies: Option<String>,
    open_since: Option<u64>,
    rev: u64,
    rev_at: u64,
    news: VecDeque<String>,
    here: String,
    /// How the room is asked for here, and since when that is so.
    covers: u8,
    basis: Option<u64>,
    host: String,
    claims: Vec<Claim>,
    /// The connected devices that are members.
    listeners: BTreeSet<String>,
}

/// The rooms of a device, and whom it does not listen to.
#[derive(Debug, Default)]
pub struct Duty {
    rooms: BTreeMap<String, Room>,
    /// How often each device was wrong of late, when last, and until when it is not listened to.
    strikes: BTreeMap<String, (u32, u64, u64)>,
    saves: bool,
}

fn level(need: Need, front: bool) -> u8 {
    match need {
        Need::None => 0,
        Need::Quiet => 1 + u8::from(front),
        Need::Guests => 3,
        Need::Live | Need::Soon => 4,
    }
}

/// How long the last answer behind a word that covers `need` may be ago.
fn oldest(need: Need) -> u64 {
    if need == Need::Quiet {
        QUIET_AGE_MS
    } else {
        HELD_AGE_MS
    }
}

/// A number of its own for each device: those that rely on the same one look at different times. The same in every room, as one request
/// looks at all of them.
fn phase(device: &str) -> u64 {
    let step = |hash: u64, byte: u8| (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    device.bytes().fold(0xcbf2_9ce4_8422_2325, step)
}

impl Room {
    /// What the room needs, whoever asks for it.
    fn need(&mut self, facts: &Facts, now: u64) -> Need {
        if facts.reads_again {
            return Need::Soon;
        }
        if facts.in_call {
            return Need::Guests;
        }
        if !facts.member {
            return Need::Live;
        }
        // Nobody else is known: somebody with the link may join, and one who cannot connect is only known to the service.
        if facts.others.is_empty() {
            return Need::Quiet;
        }
        let mut away = facts.others.iter().filter(|d| !facts.linked.contains(**d)).peekable();
        if away.peek().is_none() {
            if now.saturating_sub(*self.whole_since.get_or_insert(now)) >= UNLINKED_MS {
                self.unlinked_at = None;
            }
            return Need::None;
        }
        self.whole_since = None;
        if !facts.connects {
            return Need::Quiet;
        }
        if now.saturating_sub(*self.unlinked_at.get_or_insert(now)) < UNLINKED_MS {
            return Need::None;
        }
        // Online and not to be reached: what it writes comes through the service only.
        if away.any(|d| facts.recent.contains(*d)) {
            Need::Live
        } else {
            Need::Quiet
        }
    }

    fn word(&self, room: &str, saves: bool, now: u64) -> Word {
        Word {
            room: room.to_string(),
            host: self.host.clone(),
            covers: if self.basis.is_some() { self.covers } else { 0 },
            age: self.basis.map_or(0, |at| u32::try_from(now.saturating_sub(at) / 1000).unwrap_or(u32::MAX)),
            read: self.answered_at.map_or(u32::MAX, |_| u32::try_from(now.saturating_sub(self.told_at) / 1000).unwrap_or(u32::MAX)),
            rev: self.rev,
            news: self.news.iter().cloned().collect(),
            here: self.here.clone(),
            saves,
        }
    }

}

impl Duty {
    /// Whether this device runs on battery: then the others ask first.
    pub fn set_saves(&mut self, saves: bool) {
        self.saves = saves;
    }

    /// The room is let go.
    pub fn forget(&mut self, room: &str) {
        self.rooms.remove(room);
    }

    fn ignored(&self, device: &str, now: u64) -> bool {
        self.strikes.get(device).is_some_and(|(_, _, until)| now < *until)
    }

    /// `device` was wrong `times` times over.
    fn strike(&mut self, device: &str, times: u32, now: u64) {
        let (count, last, until) = self.strikes.entry(device.to_string()).or_insert((0, 0, 0));
        if now.saturating_sub(*last) >= IGNORED_MS {
            *count = 0;
        }
        *last = now;
        *count += times;
        if *count >= STRIKES {
            (*count, *until) = (0, now + IGNORED_MS);
        }
    }

    /// Member `device` said its word over its connection. The app has made sure who is behind it.
    pub fn heard(&mut self, device: &str, word: Word, now: u64) {
        // Only a room this device is in: nobody fills the list with others.
        let Some(room) = self.rooms.get_mut(&word.room) else { return };
        let relied = room.relies.as_deref() == Some(device);
        // It heard from the service after this device did, and does not know what this one read there.
        let contact = now.saturating_sub(u64::from(word.age) * 1000);
        let behind = relied && word.host == room.host && word.covers > 0 && word.rev < room.rev && contact > room.rev_at + BEHIND_MS;
        room.heard.insert(device.to_string(), (word, now));
        if behind {
            self.strike(device, STRIKES, now);
        }
    }

    /// The service answered this device about `room`.
    pub fn answered(&mut self, room: &str, read: &Read, now: u64) {
        let Some(entry) = self.rooms.get_mut(room) else { return };
        if let Some(rev) = read.rev.filter(|rev| *rev != entry.rev) {
            (entry.rev, entry.rev_at) = (rev, now);
        }
        read.here.clone_into(&mut entry.here);
        // An answer that was full may have left this room out.
        if read.whole {
            entry.answered_at = Some(now);
            entry.told_at = now;
            entry.read_at = read.sent_at.max(now.saturating_sub(ANSWER_MS));
            entry.claims.iter_mut().filter(|c| read.sent_at >= c.at).for_each(|c| c.looked = true);
        }
    }

    /// The service had these messages for this device ([`crate::chatroom::ChatRoom::take_brought`]), whichever request brought them.
    pub fn brought(&mut self, room: &str, names: &[String], now: u64) {
        let Some(entry) = self.rooms.get_mut(room).filter(|_| !names.is_empty()) else { return };
        for name in names.iter().filter(|name| !entry.news.contains(name)).cloned().collect::<Vec<String>>() {
            if entry.news.len() == MAX_NEWS {
                entry.news.pop_front();
            }
            entry.news.push_back(name);
        }
        entry.told_at = now;
        entry.read_at = entry.read_at.max(now.saturating_sub(ANSWER_MS));
    }

    /// What this device does for `room` now. `has`: whether the message of this name was here.
    pub fn plan(&mut self, me: &Me, room: &str, facts: &Facts, has: impl Fn(&str) -> bool, now: u64) -> Plan {
        // The hints the service has answered since: were they true?
        let mut wrong = Vec::new();
        if let Some(entry) = self.rooms.get_mut(room) {
            let (looked, open): (Vec<Claim>, Vec<Claim>) = std::mem::take(&mut entry.claims).into_iter().partition(|c| c.looked);
            entry.claims = open;
            wrong.extend(looked.into_iter().filter(|c| match &c.what {
                What::Rev(rev) => entry.rev < *rev,
                What::News(id) => !has(id),
                What::Here { claimed, known } => entry.here != *claimed && entry.here == *known,
            }));
        }
        for claim in wrong {
            self.strike(&claim.device, 1, now);
        }
        let ignored: BTreeSet<String> = facts.linked.iter().filter(|d| self.ignored(d, now)).cloned().collect();
        let saves = self.saves;
        let entry = self.rooms.entry(room.to_string()).or_default();
        me.host.clone_into(&mut entry.host);
        // Who left the room is not heard any more, also when the connection is still there.
        entry.listeners = facts.others.iter().filter(|d| facts.linked.contains(**d)).map(|d| (*d).to_string()).collect();
        let Room { heard, said, listeners, .. } = &mut *entry;
        heard.retain(|device, _| listeners.contains(device));
        said.retain(|device, _| listeners.contains(device));
        if entry.had.iter().any(|d| !entry.listeners.contains(d) && facts.others.contains(&d.as_str())) {
            entry.lost_at.get_or_insert(now);
        }
        entry.had.clone_from(&entry.listeners);
        let need = entry.need(facts, now);
        let listened = |device: &str, word: &Word| word.host == me.host && !ignored.contains(device);

        // The one that asks: the first of those that say so, when it comes before this device.
        let covering = |word: &Word, at: u64| {
            word.covers >= level(need, me.front) && now.saturating_sub(at) < SILENT_MS && u64::from(word.age) * 1000 + now.saturating_sub(at) < oldest(need)
        };
        let delegable = facts.member && matches!(need, Need::Quiet | Need::Guests | Need::Live);
        let first = entry
            .heard
            .iter()
            .filter(|(device, (word, at))| delegable && listened(device, word) && covering(word, *at))
            .map(|(device, (word, at))| ((word.saves, device.as_str()), word, *at))
            .min_by(|a, b| a.0.cmp(&b.0))
            .filter(|(rank, ..)| *rank < (saves, me.device))
            .map(|((_, device), word, at)| (device.to_string(), word.covers, at.saturating_sub(u64::from(word.age) * 1000)));
        let answered = entry.answered_at;
        entry.relies = first.as_ref().map(|(device, ..)| device.clone());
        // Nobody asks yet, and somebody who comes before this device is there: a moment for them to say so.
        let mut waits = false;
        if first.is_some() || !delegable {
            entry.open_since = None;
        } else {
            let since = *entry.open_since.get_or_insert(now);
            let earlier = |device: &str, word: &Word, at: u64| {
                listened(device, word) && now.saturating_sub(at) < SILENT_MS && (word.saves, device) < (saves, me.device)
            };
            waits = now.saturating_sub(since) < FIRST_COME_MS && entry.heard.iter().any(|(device, (word, at))| earlier(device, word, *at));
        }
        (entry.covers, entry.basis) = match &first {
            Some((_, covers, since)) => (*covers, Some(*since)),
            None if waits => (0, None),
            None => (level(need, me.front), answered.filter(|_| me.answers)),
        };

        // Somebody's connection ended: gone for a moment, or for good. The first of the devices looks, and tells the others.
        let mut lost = false;
        if entry.lost_at.is_some_and(|at| now.saturating_sub(at) >= LOST_MS) {
            entry.lost_at = None;
            let first_of_all = !entry.heard.iter().any(|(device, (word, at))| {
                listened(device, word) && now.saturating_sub(*at) < SILENT_MS && (word.saves, device.as_str()) < (saves, me.device)
            });
            lost = first_of_all && now.saturating_sub(entry.asked_at) >= LOST_AGAIN_MS;
        }

        // By itself once in a while, whatever the other one says.
        let knowing = entry.heard.len() as u64;
        let every = if need == Need::Guests { (CALL_CHECK_MS * knowing.max(1)).min(CALL_LOOK_MS) } else { LOOK_MS };
        let shift = phase(me.device);
        let turn = |at: u64| (at + shift % every) / every;
        let mut ask = lost || first.is_some() && answered.is_some_and(|at| turn(at.max(entry.asked_at)) != turn(now));

        // What the others heard from the service and this device does not know: it looks for itself.
        let mut claims = Vec::new();
        let later = |word: &Word, at: u64| at.saturating_sub(u64::from(word.read) * 1000) > entry.read_at;
        for (device, (word, _)) in
            entry.heard.iter().filter(|(device, (word, at))| answered.is_some() && listened(device, word) && later(word, *at))
        {
            if word.rev > entry.rev {
                claims.push((device.clone(), What::Rev(word.rev), format!("rev {}", word.rev)));
            }
            for id in word.news.iter().filter(|id| !has(id)) {
                claims.push((device.clone(), What::News(id.clone()), format!("news {id}")));
            }
            if facts.in_call && !word.here.is_empty() && word.here != entry.here {
                claims.push((device.clone(), What::Here { claimed: word.here.clone(), known: entry.here.clone() }, format!("here {}", word.here)));
            }
        }
        for (device, what, key) in claims {
            if entry.claims.len() < MAX_CLAIMS && !entry.claims.iter().any(|c| c.key == key) {
                entry.claims.push(Claim { device, what, key, at: now, looked: false });
                ask = true;
            }
        }
        if ask {
            entry.asked_at = now;
        }
        Plan { need: if first.is_some() || waits { Need::None } else { need }, ask }
    }

    /// This device's word for `room` now.
    #[must_use]
    pub fn word(&self, room: &str, now: u64) -> Option<Word> {
        let saves = self.saves;
        self.rooms.get(room).map(|entry| entry.word(room, saves, now))
    }

    /// Which of the connected devices are to hear `word` now: one that is new, all when something changed, and all every [`BEAT_MS`].
    /// They count as told.
    pub fn listeners(&mut self, word: &Word, linked: &BTreeSet<String>, now: u64) -> Vec<String> {
        let Some(entry) = self.rooms.get_mut(&word.room) else { return Vec::new() };
        let same = |said: &Word| Word { age: 0, read: 0, ..said.clone() } == Word { age: 0, read: 0, ..word.clone() };
        let due: Vec<String> = linked
            .iter()
            .filter(|device| entry.listeners.contains(*device))
            .filter(|device| entry.said.get(*device).is_none_or(|(said, at)| !same(said) || now.saturating_sub(*at) >= BEAT_MS))
            .cloned()
            .collect();
        for device in &due {
            entry.said.insert(device.clone(), (word.clone(), now));
        }
        due
    }
}

#[cfg(test)]
#[path = "duty_test.rs"]
mod duty_test;
