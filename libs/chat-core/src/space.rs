//! The conversations of a device. Each one is a space: a sealed room (azlin-room-core) with a title, a kind, a read marker.
//!
//! A team is a set of channels. Its first channel is its HOME: the records of that room name the team and list the other channels with
//! their links ([`crate::log::Places`]), so whoever is in the home is told of them, sealed under the home's key. [`Index::take_places`]
//! turns what a home says into the spaces and the team of this device.

use std::collections::BTreeSet;

use azlin_cluster_map::address::{App, AppText, AzlinText};
use azul_room_core::{
    crypto::is_id,
    entry::Kind,
    limits::{dated, Dated},
};
use serde::{Deserialize, Serialize};

use crate::limits::{MAX_SPACES, MAX_TEAMS};
use crate::log::{Marker, Places};
use crate::record::Record;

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
    /// When the newest message was written (ms): what the list is ordered by. The messages say it ([`Space::heard`]), so the list is not
    /// written again for each of them.
    #[serde(default)]
    pub active: u64,
    #[serde(default)]
    pub people: Vec<Person>,
    /// The team it is a channel of: the id of the team's home (the home names itself); empty for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub team: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub topic: String,
    /// The address of the meetings service that has its room. Empty: none has, as far as this device knows (it was made while no service was
    /// set or reached). Another service than the one in use does not count.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub registered: String,
}

/// A voice channel of a team: a meeting that is always there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Voice {
    /// The meeting's room id.
    pub id: String,
    pub name: String,
    /// `azlin://meet/<room>#<secret>`.
    pub link: String,
}

/// A team as this device lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Team {
    /// The room id of its home.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub voice: Vec<Voice>,
}

/// What became of a read marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Moved,
    Stays,
}

impl Space {
    /// Moves the read marker to `end` ([`crate::log::Log::marker_at_end`]): forward, and back only from a time that is still to come.
    pub fn read_to(&mut self, end: Marker, now_ms: u64) -> Mark {
        let forward = (end.ts, end.id.as_str()) > (self.read.ts, self.read.id.as_str());
        if !forward && dated(self.read.ts, now_ms) == Dated::Honest {
            return Mark::Stays;
        }
        self.read = end;
        Mark::Moved
    }

    /// `records` are of this conversation: the newest message or call among them is what the list is ordered by (a reaction, a picture of a
    /// person and what a conversation says of itself are none).
    pub fn heard<'a>(&mut self, records: impl IntoIterator<Item = &'a Record>) {
        let said = records.into_iter().filter(|r| matches!(r.entry.kind, Kind::Msg | Kind::Call));
        self.active = said.map(|r| r.entry.ts).fold(self.active, u64::max);
    }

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
            team: String::new(),
            topic: String::new(),
            registered: String::new(),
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
    #[serde(default)]
    pub teams: Vec<Team>,
    /// What this person let go on this device: the conversations they left and the people they unblocked. An older index (the copy in the
    /// drive) does not bring them back.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub gone: BTreeSet<String>,
}

impl Index {
    pub fn team(&self, id: &str) -> Option<&Team> {
        self.teams.iter().find(|t| t.id == id)
    }

    /// The text channels of team `id` in the order they were made, the home first; pinned ones before the others.
    pub fn channels_of(&self, id: &str) -> Vec<&Space> {
        let mut out: Vec<&Space> = self.spaces.iter().filter(|s| s.team == id && s.state == SpaceState::Active).collect();
        out.sort_by_key(|s| (!s.pinned, s.id != id));
        out
    }

    /// What the home `home` says about its team is taken in: the team's name, its voice channels, and a space for each text channel
    /// that is not here yet. The ids of the new spaces (the caller keeps them up to date). A conversation this device has already is
    /// never drawn into a team by a link somebody lists: leaving the team would erase it.
    /// A channel somebody took away is no longer the team's; the conversation itself stays (the caller decides), so nobody can erase what
    /// other people keep.
    pub fn take_places(&mut self, home: &str, places: &Places) -> Vec<String> {
        let mut made = Vec::new();
        if let Some((title, topic)) = places.topic() {
            if let Some(sp) = self.find_mut(home).filter(|sp| sp.kind == SpaceKind::Channel) {
                if !title.is_empty() {
                    sp.title = title.to_string();
                }
                sp.topic = topic.to_string();
            }
        }
        let Some(name) = places.team() else { return made };
        if self.find(home).is_none_or(|sp| sp.kind != SpaceKind::Channel || (!sp.team.is_empty() && sp.team != home)) {
            return made;
        }
        if self.team(home).is_none() {
            if self.teams.len() >= MAX_TEAMS {
                return made;
            }
            self.teams.push(Team { id: home.to_string(), name: String::new(), voice: Vec::new() });
        }
        if let Some(sp) = self.find_mut(home) {
            sp.team = home.to_string();
        }
        let mut voice = Vec::new();
        for place in places.channels() {
            if place.voice {
                if let Some(id) = read_meet_link(&place.link) {
                    voice.push(Voice { id, name: place.name.clone(), link: place.link.clone() });
                }
                continue;
            }
            let Some((id, Some(secret))) = read_chat_link(&place.link) else { continue };
            match self.find_mut(&id) {
                // the team's own channel has a new name; a conversation that was here before stays what it is
                Some(sp) => {
                    if sp.team == home && id != home {
                        sp.title = place.name.clone();
                    }
                }
                None => {
                    let mut sp = Space::new(&id, SpaceKind::Channel, &place.name);
                    sp.link = chat_link(&id, &secret);
                    sp.team = home.to_string();
                    if self.put(sp) {
                        made.push(id);
                    }
                }
            }
        }
        for gone in places.gone() {
            if let Some((id, _)) = read_chat_link(gone) {
                if let Some(sp) = self.find_mut(&id).filter(|sp| sp.team == home && id != home) {
                    sp.team.clear();
                }
            }
        }
        if let Some(team) = self.teams.iter_mut().find(|t| t.id == home) {
            team.name = name.to_string();
            team.voice = voice;
        }
        made
    }

    /// Team `id` goes from this device: its channels' ids, for the caller to let go.
    pub fn drop_team(&mut self, id: &str) -> Vec<String> {
        self.teams.retain(|t| t.id != id);
        self.spaces.iter().filter(|s| s.team == id).map(|s| s.id.clone()).collect()
    }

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
        self.gone.remove(&space.id);
        self.spaces.push(space);
        true
    }

    /// The person left conversation `id`.
    pub fn remove(&mut self, id: &str) {
        self.spaces.retain(|s| s.id != id);
        self.gone.insert(id.to_string());
    }

    /// What `before`, an index this device wrote, lists and this one has neither listed nor let go: the data folder was lost or its list did
    /// not read, and the copy in the drive is all there is of them.
    pub fn take_back(&mut self, before: &Index) {
        for space in &before.spaces {
            if self.find(&space.id).is_none() && !self.gone.contains(&space.id) {
                self.put(space.clone());
            }
        }
        // what was left stays left
        let left: Vec<String> = before.gone.iter().filter(|id| self.find(id).is_none() && !self.blocked.contains(*id)).cloned().collect();
        self.gone.extend(left);
        self.blocked.extend(before.blocked.difference(&self.gone).cloned().collect::<Vec<String>>());
        self.take_teams(before);
    }

    /// The teams of `other` whose home is listed here.
    fn take_teams(&mut self, other: &Index) {
        for theirs in &other.teams {
            if self.team(&theirs.id).is_none() && self.teams.len() < MAX_TEAMS && self.find(&theirs.id).is_some() {
                self.teams.push(theirs.clone());
            }
        }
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
        self.gone.remove(device);
        for s in &mut self.spaces {
            let only_them = s.kind == SpaceKind::Direct && s.people.iter().any(|p| p.device == device);
            if only_them {
                s.state = SpaceState::Blocked;
            }
        }
    }

    pub fn unblock(&mut self, device: &str) {
        if self.blocked.remove(device) {
            self.gone.insert(device.to_string());
        }
    }

    pub fn is_blocked(&self, device: &str) -> bool {
        self.blocked.contains(device)
    }

    /// Takes in the index another device of this person wrote (the restore from the backup): a space that is not here is
    /// added; of one that is, the one written more recently gives its title, link and people, the further read marker
    /// stays and a block of either stays; the blocked people are joined. What was let go here stays gone.
    pub fn merge(&mut self, other: &Index) {
        for theirs in &other.spaces {
            if self.gone.contains(&theirs.id) {
                continue;
            }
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
        self.blocked.extend(other.blocked.difference(&self.gone).cloned().collect::<Vec<String>>());
        self.take_teams(other);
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

/// The scheme and host of a meeting's link.
pub const MEET_PREFIX: &str = "azlin://meet/";

/// The link, when it is one for `app`. The other `azlin://` texts are for other apps, or name a storage.
fn text_for(app: App, link: &str) -> Option<AppText> {
    match AzlinText::read(link) {
        Ok(AzlinText::App(text)) if text.app() == app => Some(text),
        Ok(
            AzlinText::App(_)
            | AzlinText::Storage(_)
            | AzlinText::Account(_)
            | AzlinText::Person(_)
            | AzlinText::Invited(_),
        )
        | Err(_) => None,
    }
}

/// The room of a meeting's link that carries its secret.
pub fn read_meet_link(link: &str) -> Option<String> {
    let text = text_for(App::Meet, link)?;
    let (room, secret) = text.rest().split_once('#')?;
    let room = room.split('?').next().unwrap_or(room).trim_end_matches('/');
    (is_id(room) && azul_room_core::invite::is_secret(secret)).then(|| room.to_string())
}

/// The room and the invite secret of a chat link; the secret is `None` for a link without its fragment (a knock).
pub fn read_chat_link(input: &str) -> Option<(String, Option<String>)> {
    let text = text_for(App::Chat, input)?;
    let (room, fragment) = text.rest().split_once('#').unwrap_or((text.rest(), ""));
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
