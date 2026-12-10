//! The records of one conversation folded into what the window shows.
//!
//! Every device folds the same records the same way, whichever order they arrived in:
//! - messages are listed by when they were written, the id between equal times;
//! - an edit or a delete counts only from the writer of the message; of two edits the later one wins;
//! - a reaction is one person's choice per message and name: the later of their records wins, put on or taken back;
//! - an edit, a delete or a reaction that arrives before its message waits for it (a few hundred wait at most).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use azul_room_core::entry::{Attachment, Kind};

use crate::limits::{MAX_KEPT, MAX_ORPHANS, MAX_REACTORS, MAX_SEARCH_HITS};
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
            Kind::Other => Applied::Ignored,
        }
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
            .filter(|m| m.reply_to.as_ref().is_none_or(|p| !self.by_id.contains_key(p)))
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
            .collect();
        out.sort_by(|a, b| (a.ts, &a.id).cmp(&(b.ts, &b.id)));
        out
    }

    /// How many answers a message has (deleted ones count: the place is there).
    pub fn reply_count(&self, root: &str) -> usize {
        self.replies
            .get(root)
            .map_or(0, |v| v.iter().filter(|o| self.messages.contains_key(*o)).count())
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
            if m.sender == me || m.deleted {
                continue;
            }
            out.count += 1;
            if m.mentions.iter().any(|d| d == me) {
                out.mentions += 1;
            }
        }
        out
    }

    /// The marker after the newest message.
    pub fn marker_at_end(&self) -> Marker {
        self.messages
            .keys()
            .next_back()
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
            .filter(|m| !m.deleted && (m.text.to_lowercase().contains(&q) || m.name.to_lowercase().contains(&q)))
            .take(MAX_SEARCH_HITS)
            .collect()
    }
}

#[cfg(test)]
#[path = "log_test.rs"]
mod log_test;
