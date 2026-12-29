//! The records of one conversation folded into what the window shows.
//!
//! Every device folds the same records the same way, whichever order they arrived in:
//! - messages are listed by when they were written, the id between equal times;
//! - an edit or a delete counts only from the writer of the message; of two edits the later one wins;
//! - a reaction is one person's choice per message and name: the later of their records wins, put on or taken back;
//! - an edit, a delete or a reaction that arrives before its message waits for it (a few hundred wait at most);
//! - what the conversation says about itself (a team's name and channels, a topic, the pinned messages) is [`Places`]: the later
//!   record of the same thing wins, whoever wrote it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use azul_room_core::{
    entry::{place, Attachment, Kind},
    limits::AHEAD_MS,
};

use crate::limits::{MAX_FACES, MAX_KEPT, MAX_ORPHANS, MAX_PINS, MAX_PLACES, MAX_REACTORS, MAX_SEARCH_HITS, MAX_TEAM_CHANNELS};
use crate::record::Record;

/// A message as the window shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub id: String,
    pub sender: String,
    /// The writer's name when it wrote.
    pub name: String,
    pub ts: u64,
    pub text: String,
    /// The message this answers: this one is in its thread.
    pub reply_to: Option<String>,
    /// The message this one quotes (it stands in the list all the same).
    pub quote: Option<String>,
    pub mentions: Vec<String>,
    pub files: Vec<Attachment>,
    /// The meeting of a call record.
    pub call: Option<String>,
    /// When the last edit was written.
    pub edited: Option<u64>,
    /// Deleted by its writer: only the place is left.
    pub deleted: bool,
    /// Who reacted, by reaction.
    pub reactions: BTreeMap<String, BTreeSet<String>>,
}

/// How far a person has read: the last message they saw.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Marker {
    pub ts: u64,
    pub id: String,
}

/// What is unread after a marker.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unread {
    /// Messages of others.
    pub count: usize,
    /// Of those, the ones that mention this device.
    pub mentions: usize,
}

/// What applying a record did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// A message (or a call) is listed now.
    New,
    /// A message is changed (an edit, a delete, a reaction).
    Changed,
    /// This record was applied before.
    Duplicate,
    /// A record that counts for nothing (a stranger's edit, an empty message, a kind this version does not know).
    Ignored,
    /// An edit, delete or reaction whose message has not arrived.
    Waiting,
}

type Order = (u64, String);

/// A channel a team's home names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub name: String,
    /// `azlin://chat/...` of a text channel, `azlin://meet/...` of a voice channel.
    pub link: String,
    pub voice: bool,
}

/// What a conversation says about itself.
#[derive(Debug, Clone, Default)]
pub struct Places {
    team: Option<(Order, String)>,
    topic: Option<(Order, String, String)>,
    /// By link without its secret; `None` for a channel that was taken away.
    channels: BTreeMap<String, (Order, Option<Place>)>,
    pins: BTreeMap<String, (Order, bool)>,
    /// The picture of each writer (base64 of a small image).
    faces: BTreeMap<String, (Order, String)>,
}

/// A link without its fragment: the same channel, whatever secret it carries.
fn bare(link: &str) -> &str {
    link.split('#').next().unwrap_or(link)
}

impl Places {
    /// The name of the team this conversation is the home of.
    pub fn team(&self) -> Option<&str> {
        self.team.as_ref().map(|(_, name)| name.as_str())
    }

    /// The conversation's own name and topic (either can be empty).
    pub fn topic(&self) -> Option<(&str, &str)> {
        self.topic.as_ref().map(|(_, name, text)| (name.as_str(), text.as_str()))
    }

    /// The channels of the team, in the order they were made.
    pub fn channels(&self) -> Vec<&Place> {
        let mut out: Vec<(&Order, &Place)> = self.channels.values().filter_map(|(at, p)| p.as_ref().map(|p| (at, p))).collect();
        out.sort_by(|a, b| a.0.cmp(b.0));
        out.into_iter().map(|(_, p)| p).collect()
    }

    /// The channels that were taken away, by their links without the secret.
    pub fn gone(&self) -> impl Iterator<Item = &str> {
        self.channels.iter().filter(|(_, (_, p))| p.is_none()).map(|(link, _)| link.as_str())
    }

    /// The picture of a person (base64 of a small image).
    pub fn face(&self, device: &str) -> Option<&str> {
        self.faces.get(device).map(|(_, data)| data.as_str()).filter(|data| !data.is_empty())
    }

    /// Takes in a record of [`Kind::Place`]. Whether it changed something.
    fn take(&mut self, record: &Record) -> bool {
        let e = &record.entry;
        let at: Order = (e.ts, record.id.clone());
        match e.r.as_deref() {
            Some(place::TEAM) => {
                let newer = self.team.as_ref().is_none_or(|(old, _)| *old < at);
                if newer {
                    self.team = Some((at, e.title.clone()));
                }
                newer
            }
            Some(place::TOPIC) => {
                let newer = self.topic.as_ref().is_none_or(|(old, _, _)| *old < at);
                if newer {
                    self.topic = Some((at, e.title.clone(), e.text.clone()));
                }
                newer
            }
            Some(what @ (place::TEXT | place::VOICE)) => {
                let link = e.link.clone().unwrap_or_default();
                let key = bare(&link).to_string();
                let known = self.channels.get(&key);
                if known.is_some_and(|(old, _)| *old >= at) || (known.is_none() && self.channels.len() >= MAX_PLACES) {
                    return false;
                }
                // the limit is for the channels a team has, not for the ones it ever had
                let is_new = e.on && known.is_none_or(|(_, place)| place.is_none());
                if is_new && self.channels.values().filter(|(_, place)| place.is_some()).count() >= MAX_TEAM_CHANNELS {
                    return false;
                }
                let made = e.on.then(|| Place { name: e.title.clone(), link, voice: what == place::VOICE });
                // told again (a newcomer was let in): the channel keeps its place in the list
                let at = match known {
                    Some((old, Some(was))) if made.as_ref() == Some(was) => old.clone(),
                    _ => at,
                };
                self.channels.insert(key, (at, made));
                true
            }
            Some(place::FACE) => {
                let known = self.faces.get(&record.sender);
                if known.is_some_and(|(old, _)| *old >= at) || (known.is_none() && self.faces.len() >= MAX_FACES) {
                    return false;
                }
                let data = if e.on { e.files.first().map(|f| f.data.clone()).unwrap_or_default() } else { String::new() };
                self.faces.insert(record.sender.clone(), (at, data));
                true
            }
            Some(place::PIN) => {
                let Some(id) = e.to.clone() else { return false };
                if self.pins.get(&id).is_some_and(|(old, _)| *old >= at) {
                    return false;
                }
                self.pins.insert(id, (at, e.on));
                if self.pins.len() > MAX_PINS {
                    let oldest = self.pins.iter().min_by(|a, b| a.1 .0.cmp(&b.1 .0)).map(|(id, _)| id.clone());
                    if let Some(oldest) = oldest {
                        self.pins.remove(&oldest);
                    }
                }
                true
            }
            _ => false,
        }
    }
}

/// One conversation's messages.
#[derive(Debug)]
pub struct Log {
    messages: BTreeMap<Order, Message>,
    by_id: HashMap<String, Order>,
    seen: HashSet<String>,
    replies: HashMap<String, Vec<Order>>,
    orphans: Vec<Record>,
    edit_at: HashMap<String, Order>,
    react_at: HashMap<(String, String, String), Order>,
    places: Places,
    /// The people this device blocked: what they write is kept and not shown (unblocked, it is there again).
    hidden: BTreeSet<String>,
    kept: usize,
}

impl Default for Log {
    /// An empty log that keeps at most `MAX_KEPT` messages, as [`Log::new`] makes it.
    fn default() -> Log {
        Log {
            messages: BTreeMap::new(),
            by_id: HashMap::new(),
            seen: HashSet::new(),
            replies: HashMap::new(),
            orphans: Vec::new(),
            edit_at: HashMap::new(),
            react_at: HashMap::new(),
            places: Places::default(),
            hidden: BTreeSet::new(),
            kept: MAX_KEPT,
        }
    }
}

impl Log {
    pub fn new() -> Log {
        Log::default()
    }

    /// A log that keeps at most `kept` messages (the settings can raise or lower it).
    pub fn with_kept(kept: usize) -> Log {
        Log { kept: kept.max(1), ..Log::default() }
    }

    pub fn len(&self) -> usize {
        self.messages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    pub fn get(&self, id: &str) -> Option<&Message> {
        self.by_id.get(id).and_then(|o| self.messages.get(o))
    }

    /// Whether a record of this id was applied.
    pub fn has(&self, id: &str) -> bool {
        self.seen.contains(id)
    }

    /// Every message, oldest first.
    pub fn messages(&self) -> impl Iterator<Item = &Message> {
        self.messages.values()
    }

    /// The newest message.
    pub fn latest(&self) -> Option<&Message> {
        self.messages.values().next_back()
    }

    /// Applies `records` in the order given; what changed, in that order.
    pub fn apply_all<'a>(&mut self, records: impl IntoIterator<Item = &'a Record>) -> Vec<(String, Applied)> {
        records.into_iter().map(|r| (r.id.clone(), self.apply(r))).collect()
    }

    /// Applies one record.
    pub fn apply(&mut self, record: &Record) -> Applied {
        if !self.seen.insert(record.id.clone()) {
            return Applied::Duplicate;
        }
        let Some(entry) = record.entry.clone().limited() else {
            return Applied::Ignored;
        };
        let record = Record { id: record.id.clone(), sender: record.sender.clone(), entry };
        match record.entry.kind {
            Kind::Msg | Kind::Call => {
                self.insert(&record);
                let waiting = self.take_orphans_of(&record.id);
                for orphan in waiting {
                    self.change(&orphan);
                }
                Applied::New
            }
            Kind::Edit | Kind::Del | Kind::React => {
                let target = record.entry.to.clone().unwrap_or_default();
                if self.by_id.contains_key(&target) {
                    self.change(&record)
                } else {
                    if self.orphans.len() >= MAX_ORPHANS {
                        self.orphans.remove(0);
                    }
                    self.orphans.push(record);
                    Applied::Waiting
                }
            }
            Kind::Place => {
                if self.places.take(&record) {
                    Applied::Changed
                } else {
                    Applied::Ignored
                }
            }
            Kind::Other => Applied::Ignored,
        }
    }

    /// What the conversation says about itself.
    pub fn places(&self) -> &Places {
        &self.places
    }

    /// The people whose messages are not shown from now on.
    pub fn hide(&mut self, people: &BTreeSet<String>) {
        if self.hidden != *people {
            self.hidden = people.clone();
        }
    }

    /// Whether message `m` is shown: its writer is not blocked.
    pub fn shows(&self, m: &Message) -> bool {
        self.hidden.is_empty() || !self.hidden.contains(&m.sender)
    }

    /// Whether message `id` is pinned.
    pub fn is_pinned(&self, id: &str) -> bool {
        self.places.pins.get(id).is_some_and(|(_, on)| *on)
    }

    /// The pinned messages, the one pinned last first.
    pub fn pinned(&self) -> Vec<&Message> {
        let mut out: Vec<(&Order, &Message)> = self
            .places
            .pins
            .iter()
            .filter(|(_, (_, on))| *on)
            .filter_map(|(id, (at, _))| self.get(id).filter(|m| !m.deleted && self.shows(m)).map(|m| (at, m)))
            .collect();
        out.sort_by(|a, b| b.0.cmp(a.0));
        out.into_iter().map(|(_, m)| m).collect()
    }

    /// The newest message of `me` that can be edited (Up in an empty composer).
    pub fn last_own(&self, me: &str) -> Option<&Message> {
        self.messages.values().rev().find(|m| m.sender == me && !m.deleted && m.call.is_none() && !m.text.is_empty() && m.reply_to.is_none())
    }

    /// The messages that have answers, the one answered last first, at most `limit`.
    pub fn threads(&self, limit: usize) -> Vec<&Message> {
        let mut out: Vec<(&Order, &Message)> = self
            .replies
            .iter()
            .filter_map(|(root, answers)| {
                let last = answers.iter().filter(|o| self.messages.contains_key(*o)).max()?;
                self.get(root).filter(|m| !m.deleted && self.shows(m)).map(|m| (last, m))
            })
            .collect();
        out.sort_by(|a, b| b.0.cmp(a.0));
        out.truncate(limit);
        out.into_iter().map(|(_, m)| m).collect()
    }

    fn take_orphans_of(&mut self, id: &str) -> Vec<Record> {
        let (mine, rest): (Vec<Record>, Vec<Record>) = std::mem::take(&mut self.orphans)
            .into_iter()
            .partition(|o| o.entry.to.as_deref() == Some(id));
        self.orphans = rest;
        mine
    }

    fn insert(&mut self, record: &Record) {
        let e = &record.entry;
        let order: Order = (e.ts, record.id.clone());
        // An answer to an answer belongs to the thread of the message above both: a thread has one level.
        let reply_to = if e.kind == Kind::Msg {
            e.to.as_ref().map(|parent| {
                self.get(parent).and_then(|p| p.reply_to.clone()).unwrap_or_else(|| parent.clone())
            })
        } else {
            None
        };
        let message = Message {
            id: record.id.clone(),
            sender: record.sender.clone(),
            name: e.name.clone(),
            ts: e.ts,
            text: e.text.clone(),
            reply_to,
            quote: if e.kind == Kind::Msg { e.re.clone() } else { None },
            mentions: e.mentions.clone(),
            files: e.files.clone(),
            call: if e.kind == Kind::Call { e.link.clone() } else { None },
            edited: None,
            deleted: false,
            reactions: BTreeMap::new(),
        };
        if let Some(parent) = &message.reply_to {
            self.replies.entry(parent.clone()).or_default().push(order.clone());
        }
        self.by_id.insert(record.id.clone(), order.clone());
        self.messages.insert(order, message);
        while self.messages.len() > self.kept {
            let Some((_, gone)) = self.messages.pop_first() else { break };
            self.by_id.remove(&gone.id);
            self.edit_at.remove(&gone.id);
            self.replies.remove(&gone.id);
        }
    }

    /// An edit, a delete or a reaction of a message that is here.
    fn change(&mut self, record: &Record) -> Applied {
        let e = &record.entry;
        let Some(target) = e.to.as_ref() else { return Applied::Ignored };
        let Some(order) = self.by_id.get(target).cloned() else { return Applied::Ignored };
        let at: Order = (e.ts, record.id.clone());
        let Some(message) = self.messages.get_mut(&order) else { return Applied::Ignored };
        if message.deleted {
            return Applied::Ignored;
        }
        match e.kind {
            Kind::Edit => {
                if message.sender != record.sender || message.call.is_some() {
                    return Applied::Ignored;
                }
                if self.edit_at.get(target).is_some_and(|old| *old >= at) {
                    return Applied::Ignored;
                }
                message.text = e.text.clone();
                message.edited = Some(e.ts);
                self.edit_at.insert(target.clone(), at);
                Applied::Changed
            }
            Kind::Del => {
                if message.sender != record.sender {
                    return Applied::Ignored;
                }
                message.deleted = true;
                message.text.clear();
                message.files.clear();
                message.mentions.clear();
                message.reactions.clear();
                message.call = None;
                Applied::Changed
            }
            Kind::React => {
                let Some(name) = e.r.as_ref() else { return Applied::Ignored };
                let key = (record.sender.clone(), target.clone(), name.clone());
                if self.react_at.get(&key).is_some_and(|old| *old >= at) {
                    return Applied::Ignored;
                }
                self.react_at.insert(key, at);
                if e.on {
                    let who = message.reactions.entry(name.clone()).or_default();
                    if who.len() < MAX_REACTORS {
                        who.insert(record.sender.clone());
                    }
                } else if let Some(who) = message.reactions.get_mut(name) {
                    who.remove(&record.sender);
                    if who.is_empty() {
                        message.reactions.remove(name);
                    }
                }
                Applied::Changed
            }
            _ => Applied::Ignored,
        }
    }

    // ---- what the window reads ----

    /// The newest `limit` messages that are not in a thread (a reply whose message is gone is shown here too), oldest first.
    pub fn top_level(&self, limit: usize) -> Vec<&Message> {
        let mut out: Vec<&Message> = self
            .messages
            .values()
            .rev()
            .filter(|m| self.shows(m) && m.reply_to.as_ref().is_none_or(|p| !self.by_id.contains_key(p)))
            .take(limit)
            .collect();
        out.reverse();
        out
    }

    /// The answers to a message, oldest first.
    pub fn thread(&self, root: &str) -> Vec<&Message> {
        let mut out: Vec<&Message> = self
            .replies
            .get(root)
            .into_iter()
            .flatten()
            .filter_map(|o| self.messages.get(o))
            .filter(|m| self.shows(m))
            .collect();
        out.sort_by(|a, b| (a.ts, &a.id).cmp(&(b.ts, &b.id)));
        out
    }

    /// How many answers a message has (deleted ones count: the place is there).
    pub fn reply_count(&self, root: &str) -> usize {
        self.replies
            .get(root)
            .map_or(0, |v| v.iter().filter(|o| self.messages.get(*o).is_some_and(|m| self.shows(m))).count())
    }

    /// The newest answer of a message.
    pub fn last_reply(&self, root: &str) -> Option<&Message> {
        self.thread(root).into_iter().next_back()
    }

    /// What `me` has not read after `marker`: the messages of others, not deleted.
    pub fn unread(&self, marker: &Marker, me: &str) -> Unread {
        let mut out = Unread::default();
        for (order, m) in self.messages.iter().rev() {
            if (order.0, order.1.as_str()) <= (marker.ts, marker.id.as_str()) {
                break;
            }
            if m.sender == me || m.deleted || !self.shows(m) {
                continue;
            }
            out.count += 1;
            if m.mentions.iter().any(|d| d == me) {
                out.mentions += 1;
            }
        }
        out
    }

    /// The marker after the newest message that is not dated ahead of time: a marker that stands in the future counts everything that is
    /// written until then as read. Such a message is this device's own, from a day when its clock was wrong (the room dates those of
    /// others when they arrive).
    pub fn marker_at_end(&self, now_ms: u64) -> Marker {
        let last = now_ms.saturating_add(AHEAD_MS);
        self.messages
            .keys()
            .rev()
            .find(|(ts, _)| *ts <= last)
            .map(|(ts, id)| Marker { ts: *ts, id: id.clone() })
            .unwrap_or_default()
    }

    /// The loaded messages that contain `query` (any case) in their text or the writer's name, newest first, at most
    /// [`MAX_SEARCH_HITS`]. A deleted message is not found.
    pub fn search(&self, query: &str) -> Vec<&Message> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        self.messages
            .values()
            .rev()
            .filter(|m| !m.deleted && self.shows(m) && (m.text.to_lowercase().contains(&q) || m.name.to_lowercase().contains(&q)))
            .take(MAX_SEARCH_HITS)
            .collect()
    }
}

#[cfg(test)]
#[path = "log_test.rs"]
mod log_test;
