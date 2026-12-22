//! The most of everything. A limit caps and says so (a [`Cap`] the window shows as a notice), it never crashes and never
//! drops silently. The window's settings can raise the ones that are about memory (`History`, `Listed`).

pub use azul_room_core::entry::{MAX_ENTRY_BYTES, MAX_FILES, MAX_FILE_NAME_BYTES, MAX_INLINE_BYTES, MAX_MENTIONS};

/// The longest message a person can send, in bytes.
pub const MAX_MESSAGE_BYTES: usize = MAX_ENTRY_BYTES;
/// The most people in a direct group.
pub const MAX_GROUP_PEOPLE: usize = 50;
/// The most people in a channel.
pub const MAX_CHANNEL_PEOPLE: usize = 5_000;
/// The most messages a device keeps of one conversation; the oldest fall out of the list (the backup keeps them).
pub const MAX_KEPT: usize = 200_000;
/// The most messages the window lists of one conversation at a time (the newest; scrolling up loads more).
pub const MAX_LISTED: usize = 20_000;
/// The most text and voice channels one team holds.
pub const MAX_TEAM_CHANNELS: usize = 100;
/// The most channels of a team that are remembered, the ones that were taken away with them.
pub const MAX_PLACES: usize = 500;
/// The most teams a device lists.
pub const MAX_TEAMS: usize = 50;
/// The most people of a conversation whose pictures are kept.
pub const MAX_FACES: usize = 500;
/// The most pinned messages of a conversation that are kept.
pub const MAX_PINS: usize = 100;
/// The longest name of a person or a conversation, in bytes.
pub const MAX_NAME_BYTES: usize = 64;
/// The most hits a search lists.
pub const MAX_SEARCH_HITS: usize = 200;
/// The most conversations a device lists.
pub const MAX_SPACES: usize = 500;
/// The most conversations the device keeps in sync with the meeting service at one time (each is read every few seconds).
pub const MAX_LIVE_ROOMS: usize = 24;
/// The most devices the device is connected to directly at one time (the others get its messages through the meeting service).
pub const MAX_PEER_CONNECTIONS: usize = 48;
/// The most records one segment of the store holds.
pub const MAX_SEGMENT_RECORDS: usize = 200;
/// The most edits, deletes and reactions kept while the message they are about has not arrived.
pub const MAX_ORPHANS: usize = 500;
/// The most reactions of one name one message lists (people beyond it count but are not named).
pub const MAX_REACTORS: usize = 200;

/// What a limit is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    Message,
    File,
    GroupPeople,
    ChannelPeople,
    History,
    Name,
    Spaces,
    LiveRooms,
    PeerConnections,
}

impl Limit {
    /// The key of the notice in the window's resources (the app's l10n).
    pub fn key(self) -> &'static str {
        match self {
            Limit::Message => "azchat-limit-message",
            Limit::File => "azchat-limit-file",
            Limit::GroupPeople => "azchat-limit-group-people",
            Limit::ChannelPeople => "azchat-limit-channel-people",
            Limit::History => "azchat-limit-history",
            Limit::Name => "azchat-limit-name",
            Limit::Spaces => "azchat-limit-spaces",
            Limit::LiveRooms => "azchat-limit-live-rooms",
            Limit::PeerConnections => "azchat-limit-peers",
        }
    }
}

/// A limit that was hit: what, how much it allows, how much was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cap {
    pub limit: Limit,
    pub allowed: usize,
    pub asked: usize,
}

/// `text` as the longest message allows: trimmed, cut at a character boundary. With the cap when it was cut.
pub fn cap_message(text: &str) -> (String, Option<Cap>) {
    let text = text.trim();
    if text.len() <= MAX_MESSAGE_BYTES {
        return (text.to_string(), None);
    }
    let mut end = MAX_MESSAGE_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let cap = Cap { limit: Limit::Message, allowed: MAX_MESSAGE_BYTES, asked: text.len() };
    (text[..end].trim_end().to_string(), Some(cap))
}

/// `name` as a name may be: trimmed, cut at a character boundary, no control characters.
pub fn cap_name(name: &str) -> (String, Option<Cap>) {
    let clean: String = name.chars().filter(|c| !c.is_control()).collect();
    let clean = clean.trim();
    if clean.len() <= MAX_NAME_BYTES {
        return (clean.to_string(), None);
    }
    let mut end = MAX_NAME_BYTES;
    while !clean.is_char_boundary(end) {
        end -= 1;
    }
    let cap = Cap { limit: Limit::Name, allowed: MAX_NAME_BYTES, asked: clean.len() };
    (clean[..end].trim_end().to_string(), Some(cap))
}

/// Whether one more person fits a direct group of `now` people (a channel is `channel`).
pub fn room_for_one_more(now: usize, channel: bool) -> Result<(), Cap> {
    let allowed = if channel { MAX_CHANNEL_PEOPLE } else { MAX_GROUP_PEOPLE };
    if now < allowed {
        return Ok(());
    }
    Err(Cap {
        limit: if channel { Limit::ChannelPeople } else { Limit::GroupPeople },
        allowed,
        asked: now + 1,
    })
}

/// Whether a file of `size` bytes can travel inside a message; a bigger one is shared as a link into the drive.
pub fn fits_inline(size: u64) -> bool {
    size <= MAX_INLINE_BYTES as u64
}

#[cfg(test)]
#[path = "limits_test.rs"]
mod limits_test;
