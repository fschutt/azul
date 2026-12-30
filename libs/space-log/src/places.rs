//! Whether the places that an entry names are in the lists of today.
//!
//! An entry says how far its author had read the lists that say who may write: the member list of the space, the log of the team, and for a
//! guest the log of his own account. Each of these is a [`Place`]: a number, the hash of what stands there, and the number of the newest
//! restore. A device asks its own copy of the list how that fits, and gets one of five answers ([`Fits`]):
//!
//! | the answer | what becomes of the entry |
//! |---|---|
//! | the same | the author is looked up there |
//! | another hash | [`Refusal::NoSuchPlace`]: nobody has read such a list, so the author has invented it |
//! | not read yet | [`Unknown::NotReadYet`]: the device reads on and asks again |
//! | lost with a restore | it counts when something signed names it or an entry after it, otherwise [`Refusal::LostPlace`] |
//! | not known | [`Unknown::ListNotRead`] |
//!
//! **"Not read yet" has an end.** Example: Eve, an editor, writes entry 101 and names place 9,000 of a team log that has 40 entries. The
//! entry is sealed, so no server sees it. If every device waited for place 9,000, nobody could write any more. Whoever signs can only have
//! read what was there before. So a device notes when it has first had the entry ([`Waits`]), and the next signed head of the team log
//! that is younger decides: when it does not reach place 9,000 either, there never was one. That takes ten minutes at most.
//!
//! **Lost with a restore.** Example: the servers burn down, and the lists come back as they were at noon, with 80 places. Anna's entry 95
//! names place 85. Nobody can look her up there any more. But the signed record of the restore says that the log of the files ends with
//! entry 95, so it was there and every device had taken it. It counts, and so does every entry below it. An entry that names such a place
//! and that nothing signed names is a new one, and it does not count.

use core::fmt;
use std::collections::BTreeMap;

pub use azlin_regbase::{EndOfList, FirstHad, Fits, Place};
use azlin_regbase::{LeaderTime, Waiting};
use azlin_seams::AccountId;

use crate::body::{Author, Home, Position};
use crate::check::{NotTaken, Refusal, Unknown};
use crate::names::LogPoint;
use crate::space::Space;

/// The most entries for which a device notes since when it waits. An entry that names a place which this device does not know stops the way
/// back to the entries below it, so there are few of them.
pub const MOST_WAITS: usize = 1_024;

/// One of the lists in which an entry names a place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WhichList {
    /// The member list of the space.
    Members,
    /// The log of the team of the account that the space belongs to.
    Team,
    /// The log of the account of a guest.
    Guest(AccountId),
}

impl fmt::Display for WhichList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            WhichList::Members => "the member list of the space",
            WhichList::Team => "the log of the team",
            WhichList::Guest(_) => "the log of the account that the guest comes from",
        })
    }
}

/// The places that an entry names, each with its list.
pub(crate) fn named(
    author: &Author,
    position: &Position,
) -> impl Iterator<Item = (WhichList, Place)> {
    let guest = match author.home {
        Home::Here => None,
        Home::Elsewhere { account, log } => Some((WhichList::Guest(account), log)),
    };
    let ours = [
        (WhichList::Members, position.space_chain),
        (WhichList::Team, position.team_log),
    ];
    ours.into_iter().chain(guest)
}

/// How the places of an entry stand in the lists of today, when nothing is wrong with them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stand {
    /// All of them are there.
    Today,
    /// A restore has taken this one away, or more of them.
    Lost {
        /// The list.
        list: WhichList,
        /// The place.
        place: Place,
    },
}

/// Looks the places of an entry up. `since`: when this device had the entry, or a later one that names it.
///
/// An invented place in one list is said before anything about the others. Otherwise a guest could name his own account in a way that
/// nobody can read, and hide the other one behind it.
pub(crate) fn look(
    space: &Space<'_>,
    point: LogPoint,
    author: &Author,
    position: &Position,
    since: Option<LeaderTime>,
) -> Result<Stand, NotTaken> {
    let mut lost = Stand::Today;
    let mut not_known = None;
    for (list, place) in named(author, position) {
        let invented = Refusal::NoSuchPlace {
            number: point.number,
            member: author.member,
            device: author.device,
            list,
            place,
        };
        match space.members.fits(list, &place) {
            Fits::Same => {}
            Fits::OtherHash => return Err(invented.into()),
            Fits::NotReadYet => {
                if is_over(space, list, &place, since) {
                    return Err(invented.into());
                }
                let entry = point;
                not_known.get_or_insert(Unknown::NotReadYet { entry, list, place });
            }
            Fits::LostWithRestore => {
                if lost == Stand::Today {
                    lost = Stand::Lost { list, place };
                }
            }
            Fits::NotKnown => {
                not_known.get_or_insert(Unknown::ListNotRead { list });
            }
        }
    }
    not_known.map_or(Ok(lost), |why| Err(why.into()))
}

/// Whether the newest head of the list says that there never was such a place.
fn is_over(
    space: &Space<'_>,
    list: WhichList,
    place: &Place,
    since: Option<LeaderTime>,
) -> bool {
    match (since, space.members.end(list)) {
        (Some(since), Some(end)) => match place.waiting(FirstHad::At(since), &end) {
            Waiting::OtherHash => true,
            Waiting::GoesOn => false,
        },
        (None, _) | (_, None) => false,
    }
}

/// Whether all places of an entry are in the lists of today. Only then its position can be compared with another one: the numbers of two
/// places say which came first when both are in the same list.
pub(crate) fn all_there(space: &Space<'_>, author: &Author, position: &Position) -> bool {
    named(author, position).all(|(list, place)| is_there(space, list, &place))
}

/// The same for one place.
pub(crate) fn is_there(space: &Space<'_>, list: WhichList, place: &Place) -> bool {
    match space.members.fits(list, place) {
        Fits::Same => true,
        Fits::OtherHash | Fits::NotReadYet | Fits::LostWithRestore | Fits::NotKnown => false,
    }
}

/// Since when this device has the entries that name a place which it has not read yet.
///
/// It lies in memory only. A device that is started again waits once more, at most ten minutes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Waits {
    since: BTreeMap<LogPoint, LeaderTime>,
}

impl Waits {
    /// The device waits for nothing.
    #[must_use]
    pub const fn new() -> Waits {
        Waits {
            since: BTreeMap::new(),
        }
    }

    /// The program calls this with every [`Unknown`] that it gets. It notes the entry when that is a [`Unknown::NotReadYet`], and does
    /// nothing otherwise. The first time counts. `now` is the time by a signature of the servers and never the clock of the computer:
    /// without such a time the device goes on waiting.
    pub fn heard(&mut self, why: &Unknown, now: FirstHad) {
        let (Unknown::NotReadYet { entry, .. }, FirstHad::At(now)) = (why, now) else {
            return;
        };
        if self.since.contains_key(entry) {
            return;
        }
        if self.since.len() >= MOST_WAITS {
            // The one that waits for the longest time is the first to be decided.
            let first = self.since.iter().min_by_key(|(_, since)| **since);
            if let Some(first) = first.map(|(entry, _)| *entry) {
                self.since.remove(&first);
            }
        }
        self.since.insert(*entry, now);
    }

    /// Since when this device has had an entry that it waits for.
    pub(crate) fn since(&self, entry: &LogPoint) -> Option<LeaderTime> {
        self.since.get(entry).copied()
    }
}
