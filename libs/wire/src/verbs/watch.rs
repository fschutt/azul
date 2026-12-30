//! `watch`: a node tells a device what changes in its spaces, as long as the stream is open.
//!
//! 1. The device says where it stopped the last time ([`Watch`]), and then in the body which spaces it wants to hear of ([`Wish`]).
//! 2. The node answers, and its body is what happens ([`News`]). It sends [`News::Alive`] when nothing does, so a device notices a line that is dead.
//! 3. When the node cannot say what happened since the last time, it says [`News::Resync`]. The device then compares its list of spaces with the
//!    one of the node, by hashes over parts of it, until only the spaces are left that have changed.
//!
//! An event never says more than that something changed. What it is, the device reads itself, with its own rights.

use azlin_content::pack::pack_name;
use azlin_contract::native::{Right, Verb, SPACES_PER_WATCH};
use azlin_links::PublicLinkId;
use azlin_regbase::{
    AccountId, DeviceId, Exporter, LogIndex, MemberId, MetaGroupEpoch, MetaGroupId, SmallText,
    SpaceId, UserGroupId,
};
use azlin_seams::{ChainSeq, Epoch, PolicyEpoch};

use crate::{
    bad::Bad,
    body::{Body, BodyLength},
    head::Header,
    ids::{Fingerprint, HeadNumber, ObjectName, PeerAddress, RequestId},
    limits::{GROUPS_MOST, RANGES_MOST, WATCHED_MOST, WRITTEN_MOST},
    question::{Answer, Ask},
    values::{Amount, List, Seconds},
};

header! {
    /// How far the log of one metadata group was told. An older `epoch` than the one of the group means a restore or a move, and the numbers begin
    /// anew.
    #[derive(Copy)]
    Position {
        1 must group: MetaGroupId,
        2 must epoch: MetaGroupEpoch,
        3 must index: LogIndex,
    }
}

header! {
    /// Opens the stream. The body is a row of [`WatchWish`], and it goes on: the device says it when somebody opens another folder.
    Watch {
        /// One place for each metadata group that has spaces of this device, in the order of the groups. Without any the node begins with now.
        1 must cursor: List<Position, 0, GROUPS_MOST>,
        /// How many spaces the device names first. Until it has named so many, each piece of news has the place from `cursor` again. Otherwise a device
        /// with 3,000 spaces could name 1,000, keep the place of the first news, and lose its line: nobody would ever tell it what had changed in the
        /// other 2,000.
        2 must first: Amount,
    }
}

header! {
    /// The body is a row of [`WatchNews`] without an end.
    WatchAnswer {
        /// The node says something at least this often.
        1 must alive: Seconds,
    }
}

words! {
    /// How much a device wants to hear of a space. The words are those of `azlin_sync_node::Level`.
    Level {
        /// Nothing more.
        1 Off,
        /// Only what is for its owner, such as a new file in a file request.
        2 Notify,
        /// The space is on this device: at most one event every few seconds.
        3 Sync,
        /// The space is on the screen: every change at once.
        4 Live,
    }
}

header! {
    WantedSpace {
        1 must space: SpaceId,
        2 must level: Level,
    }
}

header! {
    /// A part of the list of spaces, from one id to another, both with it, and a hash over it, see [`SpaceRange::fingerprint_of`].
    SpaceRange {
        1 must from: SpaceId,
        2 must to: SpaceId,
        3 must fingerprint: Fingerprint,
    }
}

impl SpaceRange {
    /// The hash over a part of the list, as the device and the node both compute it: the XOR of BLAKE3(connection, space, number of its head). A space
    /// without a head has the number 0. The order does not matter.
    ///
    /// `connection` are the 64 bytes that only the two ends of this connection know, the exporter that the `hello` signs. Without them everybody
    /// could compute the hash of a space, and an XOR can be steered: somebody who shares some hundred spaces with Anna could choose the numbers of their
    /// heads so that a change in another space of hers does not show.
    #[must_use]
    pub fn fingerprint_of(
        connection: &[u8; Exporter::LEN],
        spaces: impl IntoIterator<Item = (SpaceId, Option<HeadNumber>)>,
    ) -> Fingerprint {
        let mut sum = [0; 32];
        for (space, head) in spaces {
            let mut row = [0; 88];
            row[..64].copy_from_slice(connection);
            row[64..80].copy_from_slice(space.as_bytes());
            row[80..].copy_from_slice(&head.map_or(0, HeadNumber::get).to_be_bytes());
            for (byte, one) in sum.iter_mut().zip(pack_name(&row).as_bytes()) {
                *byte ^= one;
            }
        }
        Fingerprint::from_bytes(sum)
    }
}

header! {
    /// A part of the list of spaces that is not the same on both sides.
    SpaceSpan {
        1 must from: SpaceId,
        2 must to: SpaceId,
    }
}

choice! {
    /// What a device says while it watches.
    Wish {
        /// What it wants to hear of these spaces from now on. The others stay as they are.
        1 Spaces { wanted: List<WantedSpace, 1, WATCHED_MOST> },
        /// Are these parts of the list the same? The answer is [`News::Differ`].
        2 Compare { ranges: List<SpaceRange, 1, RANGES_MOST> },
    }
}

header! {
    /// One message of the device. Its spaces stand there once and in order, and so do its parts of the list.
    WatchWish {
        1 must wish: Wish,
    }
}

impl Body for WatchWish {
    fn check(&self) -> Result<(), Bad> {
        match &self.wish {
            Wish::Spaces { wanted } => {
                let wanted = wanted.as_slice();
                if wanted.is_sorted_by(|one, next| one.space < next.space) {
                    Ok(())
                } else {
                    Err(Bad::NotAllowed { field: "wanted" })
                }
            }
            Wish::Compare { ranges } => {
                let parts = ranges.as_slice().iter().map(|range| (range.from, range.to));
                parts_rise(parts, "ranges")
            }
        }
    }
}

/// Whether these are parts of one list: none ends before it begins, and each begins behind the end of the one before. A space in two parts would be compared
/// twice, and a part from the last space to the first has none in it, so it would always be the same on both sides.
fn parts_rise(
    parts: impl Iterator<Item = (SpaceId, SpaceId)>,
    field: &'static str,
) -> Result<(), Bad> {
    let mut before: Option<SpaceId> = None;
    for (from, to) in parts {
        if from > to || before.is_some_and(|before| from <= before) {
            return Err(Bad::NotAllowed { field });
        }
        before = Some(to);
    }
    Ok(())
}

choice! {
    /// Whom an entry of the team log is about.
    #[derive(Copy)]
    Subject {
        1 Account,
        2 Member { member: MemberId },
        3 Device { device: DeviceId },
    }
}

choice! {
    /// What was taken back.
    #[derive(Copy)]
    Ended {
        1 Device { device: DeviceId },
        2 Member { member: MemberId },
    }
}

choice! {
    /// What has a new key.
    #[derive(Copy)]
    KeyOwner {
        1 Space { space: SpaceId },
        2 Group { group: UserGroupId },
    }
}

choice! {
    /// Where a device looks at its keys: those of the people, the groups and the names of an account, or those of one space.
    #[derive(Copy)]
    KeysAt {
        1 Account { account: AccountId },
        2 Space { space: SpaceId },
    }
}

choice! {
    /// What a node says while a device watches. The cases 4, 5 and 6 come to every device of the person, whatever it asked for, and none of them is
    /// ever left out. When a device is slow, the cases 8, 9 and 10 are left out first. The cases 14 and 15 are hints: a device that hears none of them
    /// still asks for its keys from time to time.
    ///
    /// All of it is only the server's word. After `Revoked` the device asks for the proof and does nothing before it has read it.
    News {
        1 HeadChanged { space: SpaceId, number: HeadNumber },
        /// The team log has a new entry. `op` is the name of what it does, such as `device_add`: it is to show, and the entry itself decides.
        2 TeamLog { account: AccountId, seq: ChainSeq, op: SmallText, subject: Subject },
        /// The chain of a space or one of its logs has a new entry.
        3 SpaceLog { space: SpaceId },
        4 Revoked { what: Ended },
        5 KeyEpoch { of: KeyOwner, epoch: Epoch },
        6 PolicyChanged { epoch: PolicyEpoch },
        /// Files came in through a file request. `waiting` is how many lie there now.
        7 InboxItem { request: RequestId, waiting: Amount },
        /// Another device sent these, and has not committed them yet. This one can fetch them in advance.
        8 ObjectsWritten { space: SpaceId, names: List<ObjectName, 1, WRITTEN_MOST> },
        /// Another device of the same people is there, and answers directly. It has signed its address itself.
        9 PeerOnline { address: PeerAddress },
        10 LinkUsed { link: PublicLinkId, downloads: Amount },
        /// The node does not know what happened in this group since the place that the device named.
        11 Resync,
        /// The answer to [`Wish::Compare`]: the parts that are not the same. An empty list says that all of them are.
        12 Differ { spans: List<SpaceSpan, 0, RANGES_MOST> },
        13 Alive,
        /// A sealed key has come for this person, to one of her devices, to herself, or to a group in which she is, and the key has no new number.
        /// Example: her phone has sealed her key to her new laptop. The device asks for its keys again. Which key it is and who sealed it, it reads and
        /// checks itself.
        14 KeyArrived { at: KeysAt },
        /// Somebody waits for a key here, because the one that lies there does not open ([`crate::verbs::CalledDamaged`]). Only devices that may give
        /// this key hear it. The node does not say who waits: the device asks with [`crate::verbs::KeysOf::Missing`]. It waits a random time before,
        /// at most ten minutes, so the thousand devices of a big group do not all ask at once.
        ///
        /// A node says this for the same place at most once an hour: the first time at once, and what comes in between together, when the hour is over.
        /// Otherwise one person who calls all the wraps to him damaged makes every device of a space ask some ninety times a day. No wait is lost by it,
        /// because the news names no person and no key, and the list that the device then reads has everybody in it.
        15 KeyAwaited { at: KeysAt },
    }
}

header! {
    /// One message of the node.
    WatchNews {
        /// Everything up to this place was told. The device keeps it for its next [`Watch`]. The place of [`News::Resync`] counts only after the device has
        /// compared its list of spaces. Whoever keeps it before that loses what happened in between when it stops there.
        1 must at: Position,
        2 must news: News,
    }
}

impl Body for WatchNews {
    fn check(&self) -> Result<(), Bad> {
        if let News::Differ { spans } = &self.news {
            let parts = spans.as_slice().iter().map(|span| (span.from, span.to));
            parts_rise(parts, "spans")?;
        }
        Ok(())
    }
}

impl Ask for Watch {
    const VERB: Verb = Verb::Watch;
    type Answer = WatchAnswer;

    fn right(&self) -> Right {
        Right::Own
    }

    fn body(&self) -> BodyLength {
        BodyLength::Frames {
            each: WatchWish::MOST,
        }
    }

    fn check(&self) -> Result<(), Bad> {
        if self.first.get() > SPACES_PER_WATCH {
            return Err(Bad::OverLimit { field: "first" });
        }
        let groups = self.cursor.as_slice();
        if groups.is_sorted_by(|one, next| one.group < next.group) {
            Ok(())
        } else {
            Err(Bad::NotAllowed { field: "cursor" })
        }
    }
}

impl Answer for WatchAnswer {
    fn body(&self) -> BodyLength {
        BodyLength::Frames {
            each: WatchNews::MOST,
        }
    }
}
