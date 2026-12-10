//! The conversations of a device. Each one is a space: a sealed room (azlin-room-core) with a title, a kind, a read marker.

use std::collections::BTreeSet;

use azul_room_core::crypto::is_id;
use serde::{Deserialize, Serialize};

use crate::limits::MAX_SPACES;
use crate::log::Marker;

/// The scheme and host of an AzChat link.
pub const LINK_PREFIX: &str = "azlin://chat/";

/// What a conversation is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpaceKind {
    /// A named place for a team or a topic.
    #[default]
    Channel,
    /// Two people.
    Direct,
    /// A few people, no name needed.
    Group,
}

/// Whether a conversation is open to this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpaceState {
    #[default]
    Active,
    /// A message from someone this device does not know: nothing is shown or notified until it is accepted.
    Request,
    /// Blocked: nothing arrives, nothing is listed.
    Blocked,
}

/// One person of a conversation, as this device last saw them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub device: String,
    pub name: String,
}

/// A conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Space {
    /// The room's id.
    pub id: String,
    pub kind: SpaceKind,
    pub title: String,
    /// The link others join with (`azlin://chat/<room>#<secret>`); empty for a space this device cannot invite to.
    #[serde(default)]
    pub link: String,
    #[serde(default)]
    pub state: SpaceState,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub pinned: bool,
    /// How far this device has read.
    #[serde(default)]
    pub read: Marker,
    /// When the newest message was written (ms): what the list is ordered by.
    #[serde(default)]
    pub active: u64,
    #[serde(default)]
    pub people: Vec<Person>,
}

impl Space {
    pub fn new(id: &str, kind: SpaceKind, title: &str) -> Space {
        Space {
            id: id.to_string(),
            kind,
            title: title.to_string(),
            link: String::new(),
            state: SpaceState::Active,
            muted: false,
            pinned: false,
            read: Marker::default(),
            active: 0,
            people: Vec::new(),
        }
    }

    /// The name the list shows: the title, or for a space without one the names of the others.
    pub fn shown_title(&self, me: &str) -> String {
        if !self.title.is_empty() {
            return self.title.clone();
        }
        let names: Vec<&str> = self
            .people
            .iter()
            .filter(|p| p.device != me && !p.name.is_empty())
            .map(|p| p.name.as_str())
            .collect();
        names.join(", ")
    }
}

/// The index of a device's spaces and the people it blocked.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Index {
    #[serde(default)]
    pub spaces: Vec<Space>,
    #[serde(default)]
    pub blocked: BTreeSet<String>,
}

impl Index {
    pub fn find(&self, id: &str) -> Option<&Space> {
        self.spaces.iter().find(|s| s.id == id)
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut Space> {
        self.spaces.iter_mut().find(|s| s.id == id)
    }

    /// Adds `space` (or replaces the one of its id). `false` when the device lists as many as it may.
    pub fn put(&mut self, space: Space) -> bool {
        if let Some(old) = self.find_mut(&space.id) {
            *old = space;
            return true;
        }
        if self.spaces.len() >= MAX_SPACES {
            return false;
        }
        self.spaces.push(space);
        true
    }

    pub fn remove(&mut self, id: &str) {
        self.spaces.retain(|s| s.id != id);
    }

    /// The spaces of `kinds` in the order the list shows: pinned first, then the newest activity, then the title.
    pub fn listed(&self, state: SpaceState, kinds: &[SpaceKind], me: &str) -> Vec<&Space> {
        let mut out: Vec<&Space> = self.spaces.iter().filter(|s| s.state == state && kinds.contains(&s.kind)).collect();
        out.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then(b.active.cmp(&a.active))
                .then_with(|| a.shown_title(me).to_lowercase().cmp(&b.shown_title(me).to_lowercase()))
        });
        out
    }

    /// Blocks a person: their message requests are dropped and the spaces they started with only them are blocked.
    pub fn block(&mut self, device: &str) {
        self.blocked.insert(device.to_string());
        for s in &mut self.spaces {
            let only_them = s.kind == SpaceKind::Direct && s.people.iter().any(|p| p.device == device);
            if only_them {
                s.state = SpaceState::Blocked;
            }
        }
    }

    pub fn unblock(&mut self, device: &str) {
        self.blocked.remove(device);
    }

    pub fn is_blocked(&self, device: &str) -> bool {
        self.blocked.contains(device)
    }

    /// Takes in the index another device of this person wrote (the restore from the backup): a space that is not here is
    /// added; of one that is, the one written more recently gives its title, link and people, the further read marker
    /// stays and a block of either stays; the blocked people are joined.
    pub fn merge(&mut self, other: &Index) {
        for theirs in &other.spaces {
            let Some(mine) = self.find_mut(&theirs.id) else {
                self.put(theirs.clone());
                continue;
            };
            let read = if (theirs.read.ts, &theirs.read.id) > (mine.read.ts, &mine.read.id) { theirs.read.clone() } else { mine.read.clone() };
            let blocked = mine.state == SpaceState::Blocked || theirs.state == SpaceState::Blocked;
            if theirs.active > mine.active {
                let keep_state = mine.state;
                *mine = theirs.clone();
                mine.state = keep_state;
            }
            mine.read = read;
            if blocked {
                mine.state = SpaceState::Blocked;
            }
        }
        self.blocked.extend(other.blocked.iter().cloned());
    }

    /// Accepts a message request: the conversation opens.
    pub fn accept(&mut self, id: &str) {
        if let Some(s) = self.find_mut(id) {
            if s.state == SpaceState::Request {
                s.state = SpaceState::Active;
            }
        }
    }
}

/// `azlin://chat/<room>#<secret>`.
pub fn chat_link(room: &str, secret: &str) -> String {
    format!("{LINK_PREFIX}{room}#{secret}")
}

/// The room and the invite secret of a chat link; the secret is `None` for a link without its fragment (a knock).
pub fn read_chat_link(input: &str) -> Option<(String, Option<String>)> {
    let s = input.trim();
    let head = s.get(..LINK_PREFIX.len())?;
    if !head.eq_ignore_ascii_case(LINK_PREFIX) {
        return None;
    }
    let rest = &s[LINK_PREFIX.len()..];
    let (room, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let room = room.trim_end_matches('/').to_ascii_lowercase();
    if !is_id(&room) {
        return None;
    }
    let f = fragment.trim();
    let f = f.strip_prefix("k=").unwrap_or(f).to_ascii_lowercase();
    Some((room, azul_room_core::invite::is_secret(&f).then_some(f)))
}

#[cfg(test)]
#[path = "space_test.rs"]
mod space_test;

#[cfg(test)]
#[path = "space_secret_test.rs"]
mod space_secret_test;
