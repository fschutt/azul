//! What becomes of a message: how the service answered its post ([`PostEnd`]), where it stands ([`Standing`]), which listed devices this
//! app does not accept as members ([`NotAccepted`]), how this device's own record stands with the others ([`OwnRecord`]), and what a
//! reader sees of a record ([`Sight`]).
//!
//! The service takes a message only while its key is made for exactly the members of that moment ([`MessageRule::KeyForMembers`]). So a
//! message has its place in the log only under a key that everybody who is a member at that place has, and nobody else. A refused one is
//! sealed again under a key for the members as they are then, and posted under the id it has. Nothing in the log is ever sealed again.

use azul_appkit::phrase::{Phrase, Text};
use serde::Deserialize;

/// How often a message is posted to a room whose members keep changing before it stands as not sent.
pub const MAX_TRIES: u8 = 5;

/// How a post of a message ended.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub(crate) enum PostEnd {
    /// It is in the log, as it was posted now.
    Taken { seq: u64 },
    /// An earlier post of the same id is in the log, under the key `key_id` (`None`: the service does not say which).
    There { seq: u64, key_id: Option<String> },
    /// Its key is not the key of the members of this moment: it is not in the log.
    MembersChanged,
    /// The service has no record of its key: it is not in the log.
    KeyMissing,
    /// Another member's message has its id.
    IdTaken,
    /// This device is no member at the service.
    NotAMember,
    RoomClosed,
    /// The service carries no messages any more: the peers do.
    MovedToPeers,
    TooLarge,
    /// Nothing came back, or only that the service failed: it may be in the log.
    NoAnswer,
    /// Refused for another reason: it is not in the log.
    Refused,
}

#[derive(Debug, Deserialize)]
struct Posted {
    seq: u64,
    #[serde(default)]
    key_id: Option<String>,
    #[serde(default)]
    duplicate: bool,
}

impl PostEnd {
    /// The end that `status` (`None`: no answer) with the error word `error` and `body` stands for.
    pub(crate) fn read(status: Option<u16>, error: &str, body: &str) -> PostEnd {
        match (status, error) {
            (Some(200 | 201), _) => match serde_json::from_str::<Posted>(body) {
                Ok(Posted { seq, key_id, duplicate: true }) => PostEnd::There { seq, key_id },
                Ok(Posted { seq, key_id: _, duplicate: false }) => PostEnd::Taken { seq },
                Err(_) => PostEnd::NoAnswer,
            },
            (Some(403), _) => PostEnd::NotAMember,
            (Some(404), _) => PostEnd::RoomClosed,
            (Some(409), "members_changed") => PostEnd::MembersChanged,
            (Some(409), "id_taken") => PostEnd::IdTaken,
            (Some(409), _) => PostEnd::KeyMissing,
            (Some(410), _) => PostEnd::MovedToPeers,
            (Some(413), _) => PostEnd::TooLarge,
            (None | Some(500..), _) => PostEnd::NoAnswer,
            (Some(_), _) => PostEnd::Refused,
        }
    }
}

/// Why the service did not take a message that may go again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum NotTaken {
    #[default]
    MembersChanged,
    KeyMissing,
}

impl NotTaken {
    pub(crate) const ALL: [NotTaken; 2] = [NotTaken::MembersChanged, NotTaken::KeyMissing];

    /// Where a message stands that was not taken for this reason at every try.
    pub(crate) const fn stands(self) -> NotSent {
        match self {
            NotTaken::MembersChanged => NotSent::MembersKeepChanging,
            NotTaken::KeyMissing => NotSent::KeyNotKept,
        }
    }

    /// The words over the message field for `count` such messages.
    pub(crate) fn text(self, count: usize) -> Text {
        let key = match self {
            NotTaken::MembersChanged => "azmeet-not-sent-count",
            NotTaken::KeyMissing => "azmeet-not-sent-key",
        };
        Phrase::new(key).arg("count", count).into()
    }
}

/// How often the service did not take a message, why the last time, and when it is posted again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Tries {
    refused: u8,
    again_at: u64,
    why: NotTaken,
}

impl Tries {
    /// Not taken once more at `now_ms`. The first time it goes again at once: somebody joined. Then after 1, 2 and 4 seconds.
    pub(crate) fn refuse(&mut self, now_ms: u64, why: NotTaken) {
        self.why = why;
        self.refused = self.refused.saturating_add(1);
        let pause = match self.refused {
            0 | 1 => 0,
            n => 1000u64 << u32::from(n - 2).min(8),
        };
        self.again_at = now_ms + pause;
    }

    /// Whether it was refused [`MAX_TRIES`] times: it goes again only when the person says so.
    pub(crate) fn is_over(self) -> bool {
        self.refused >= MAX_TRIES
    }

    /// Why, the last time.
    pub(crate) fn why(self) -> NotTaken {
        self.why
    }

    /// From when on it may be posted again (ms).
    pub(crate) fn again_at(self) -> u64 {
        self.again_at
    }

    /// Whether it may be posted at `now_ms`.
    pub(crate) fn may_go(self, now_ms: u64) -> bool {
        !self.is_over() && now_ms >= self.again_at
    }
}

/// Where a record of this device stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Standing {
    /// Every member has it, or the service carries it for those who do not.
    Sent,
    OnItsWay,
    NotSent(NotSent),
}

/// Why a record of this device was not sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotSent {
    /// The members changed at each of [`MAX_TRIES`] tries. [`WayOut::SendAgain`] starts anew.
    MembersKeepChanging,
    /// The service had no record of its key at the last of [`MAX_TRIES`] tries. [`WayOut::SendAgain`] starts anew.
    KeyNotKept,
    /// Too large for the service: a connected device can still get it.
    TooLarge,
    /// The room ended first.
    RoomClosed,
}

/// The rule by which the service takes messages.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum MessageRule {
    /// A service that does not name one.
    #[default]
    AnyKey,
    /// Only under a key for exactly the members of that moment.
    KeyForMembers,
}

impl MessageRule {
    pub(crate) fn read(word: Option<&str>) -> MessageRule {
        match word {
            Some("key_for_members") => MessageRule::KeyForMembers,
            Some(_) | None => MessageRule::AnyKey,
        }
    }
}

/// Why this app does not accept a device the service lists as a member. It gets no key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotAccepted {
    /// Its record is not signed by the keys it shows, or only by one half of them.
    BadSignature,
    /// The record is from before the device left.
    OldRecord,
    /// Its keys are no keys.
    Unreadable,
    /// It showed other keys before.
    OtherKeys,
    /// Neither the link's proof nor the admission of a member who has one.
    NotLetIn,
    /// Its app speaks another version of the keys.
    OtherVersion,
}

impl NotAccepted {
    /// The word of the reason in the post of a message.
    #[must_use]
    pub fn word(self) -> &'static str {
        match self {
            NotAccepted::BadSignature => "bad_signature",
            NotAccepted::OldRecord => "old_record",
            NotAccepted::Unreadable => "unreadable",
            NotAccepted::OtherKeys => "other_keys",
            NotAccepted::NotLetIn => "not_let_in",
            NotAccepted::OtherVersion => "other_version",
        }
    }

    /// The reason for the person.
    #[must_use]
    pub fn text(self) -> Text {
        Text::key(match self {
            NotAccepted::BadSignature => "azmeet-not-accepted-signature",
            NotAccepted::OldRecord => "azmeet-not-accepted-old",
            NotAccepted::Unreadable => "azmeet-not-accepted-unreadable",
            NotAccepted::OtherKeys => "azmeet-not-accepted-keys",
            NotAccepted::NotLetIn => "azmeet-not-accepted-not-let-in",
            NotAccepted::OtherVersion => "azmeet-not-accepted-version",
        })
    }
}

/// A listed device this app does not accept as a member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub device: String,
    /// The name its record gives, which nothing vouches for.
    pub name: String,
    pub why: NotAccepted,
}

/// How this device's own record stands with the other members.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[must_use]
pub enum OwnRecord {
    #[default]
    Fine,
    /// As the service lists it, it does not pass the check every member makes.
    NotAccepted(NotAccepted),
    /// The service does not list this device any more.
    NotListed,
    /// A member wrote after this device had joined and made no key for it.
    LeftOut,
}

/// What this device sees of a record of the room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum Sight {
    Readable,
    /// Sealed, and its key may still come: a member handed it over before the writer's device had seen this one.
    OnItsWay,
    /// Sealed for others, from before this device joined. That it is there is nothing to tell.
    ForOthers,
    /// It failed a check: its signature, its sender or its seal.
    Damaged,
}

/// The records a room holds that this device cannot read, as far as there is something to tell ([`Sight::ForOthers`] is not in it).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Unopened {
    pub on_their_way: u32,
    pub damaged: u32,
}

impl Unopened {
    /// The lines for the person, none when there is nothing to tell. AzMeet and AzChat show these.
    #[must_use]
    pub fn texts(self) -> Vec<Text> {
        let line = |key: &'static str, count: u32| (count > 0).then(|| Text::from(Phrase::new(key).arg("count", count)));
        [line("azmeet-messages-on-their-way", self.on_their_way), line("azmeet-messages-damaged", self.damaged)].into_iter().flatten().collect()
    }
}

/// A line a room's window shows over the message field: what is wrong here, and what the person can do about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomLine {
    pub text: Text,
    pub way_out: Option<WayOut>,
}

/// What a button of a [`RoomLine`] does ([`crate::chatroom::ChatRoom::take`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WayOut {
    /// What stands as not sent because the members kept changing goes again.
    SendAgain,
    /// This device registers again with a new record.
    RegisterAgain,
}

impl WayOut {
    /// The words of its button.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            WayOut::SendAgain => "azmeet-send-again",
            WayOut::RegisterAgain => "azmeet-register-again",
        }
    }
}

#[cfg(test)]
#[path = "posting_test.rs"]
mod posting_test;
