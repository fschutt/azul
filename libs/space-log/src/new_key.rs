//! What a new key of a space names: how whoever makes the key finds it ([`to_name`]), and what a node asks before it takes the key
//! ([`may_name`]).
//!
//! After somebody was taken out a manager makes a new key, and names the last entry of the log that he has seen. Entries after that one
//! count only when their author still had the right to write when the key changed.
//!
//! # Whoever makes the key
//!
//! He names the newest entry. Among the entries up to there may be some of the person who was taken out. The ones that his program had
//! taken before it read of the removal are beyond doubt. What it sees of that person only afterwards can be honest work that came late,
//! or a change that he made after the removal with the help of a hacked server. Nobody can tell the two apart. The key does not wait until
//! somebody has decided it, and it does not hide the question either: [`ToName::seen_late`] lists these entries, and the managers get to
//! see them. Example: "Bob's last changes: 3 files, seen only after he was removed", with a button that sets them back. That is an
//! ordinary entry of the log.
//!
//! # The node
//!
//! The node takes the new key when nothing honest is lost by it:
//!
//! - The named entry is in the log, or an earlier key of the space named it.
//! - Every entry after it still counts with the key ([`WithTheKey`]). When somebody wrote one who may not write any more, his last entry has
//!   to be named, or one after it. He made it while he still had the right, so it is honest work. Every device has taken it, and none could
//!   read past an entry that falls afterwards.
//!
//! **The named entry need not be the newest.** In a busy space somebody writes every second, and a key that has to name the newest entry
//! would come too late each time. Example: Anna looks at the log at entry 100 and makes the new key. Until it arrives, Carol has written
//! 101 and 102. Carol is still in the space, so her entries count as well with the new key, and the node takes it.
//!
//! **A key that the node sends back comes through the second time.** From the moment the node knows of a removal it takes no more entry of
//! that person, whatever key it is sealed with. So the entry to name does not move on, and nobody can hold up the new key by writing.
//!
//! **After a restore the newest key can name an entry that is gone.** Example: key 2 names entry 100. The server burns down, and the copy
//! ends with entry 90. No later key may name an entry before 100, and there is none after it until somebody writes. So key 3 names entry
//! 100 once more. That loses nothing: the entries up to 90 count as before, and those after the restore have higher numbers than 100.

use std::collections::BTreeMap;

use azlin_known::Read;
use azlin_seams::UnixTime;

use crate::body::{Author, Position};
use crate::check::{read_ours, Checked, NotTaken, Unknown};
use crate::links::{all_aside, each_before, one_more, only_as_a_state, read_named, Link, OnTheWay};
use crate::names::{EntryNumber, EntryRef, LogPoint, UpTo};
use crate::space::{KeyChange, Space};
use crate::walk::{Entries, Remembered, MOST_OPENED};

/// Whether somebody may write in the space now, by everything that is known now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MayWrite {
    /// Yes.
    Still,
    /// Not any more: he was taken out, may only read now, or his right ended on its day.
    NoMore {
        /// Since when, by the time that the server gave to the entry that says so.
        since: UnixTime,
    },
    /// Yes, but since the newest key there was a time in which he was out, and the entry that somebody asks about names a place from before
    /// he came back. Example: Bob's laptop was gone for two days, so he was suspended, and since this morning he may write again. A server
    /// that somebody has broken into has a change that the thief made in between. It names a place from last week, when Bob was still in.
    WasOut {
        /// Since when he was out.
        since: UnixTime,
    },
}

/// What a new key names, and what the managers get to see with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToName {
    /// The entry that the key names: the newest one.
    pub after: UpTo,
    /// Entries of people who may not write any more or were out for a while ([`MayWrite::WasOut`]), and which this program saw only after it
    /// knew that. The oldest comes first.
    pub seen_late: Vec<SeenLate>,
    /// Whether every such entry is in the list.
    pub looked_back: LookedBack,
}

/// How far back [`to_name`] has looked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LookedBack {
    /// To the last entry that was taken before the removal. Without one: to the beginning of the log.
    ToTheEnd,
    /// To the entry after this one. This one and older ones may be missing in the list, because the storage says that it does not have this
    /// one any more, or because [`MOST_OPENED`] entries were read. The managers get to see that. The key does not wait for it: a prune
    /// deletes old entries, and a new computer would never make the key otherwise.
    NotTo(EntryNumber),
}

/// An entry of somebody who may not write any more or was out for a while, seen only after he had lost the right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeenLate {
    /// The entry. It says who made it, and the entry before it has the files as they were.
    pub entry: Checked,
    /// What the clock of its author said.
    pub dated: Dated,
}

/// The time that an entry gives for itself, against the time at which its author lost the right to write. It proves nothing: a clock can
/// run ahead, and somebody who cheats writes another time. It is a hint for the person who looks at the changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dated {
    /// Before it.
    BeforeTheRemoval,
    /// After it.
    AfterTheRemoval,
}

/// An entry on the way back from the newest one.
struct Open {
    entry: EntryRef,
    /// What the later ones say about it.
    links: Vec<Link>,
    /// It is the last entry that was taken before the removal, or stands before it.
    taken: bool,
}

impl Open {
    const fn at(entry: EntryRef) -> Open {
        Open {
            entry,
            links: Vec::new(),
            taken: false,
        }
    }
}

/// Finds what a new key names, and the entries that the managers should look at.
///
/// `taken` is what the program wrote down about the last entry that it took before it read of the removal; `None` when it had taken none.
/// With an older one the list gets longer and nothing is missing in it. `newest` is the entry of the head now. `still` says whether an
/// author may write now, for an entry of his that names this place (`azlin_spaces::Writers::still_at`).
///
/// It reads every entry since `taken`, also those in the list of a checkpoint. Otherwise one of Bob's could hide there: Anna, who has not
/// heard of the removal, makes a checkpoint after it, and with her entry nothing is wrong.
///
/// An entry that somebody has set the files back over is not listed: whatever it did does not count any more. So a bad entry in between does
/// not keep a space from its new key either. When the newest entry itself is bad, the program sets the files back over it first
/// ([`crate::last_good`]).
///
/// # Errors
///
/// [`NotTaken`]: an entry on the way is wrong, or something could not be read now. Then the program tries again before it makes the key.
///
/// A new computer that has never taken an entry gives `None` and reads the log as far as it is there, at most [`MOST_OPENED`] entries.
pub fn to_name(
    space: Space<'_>,
    taken: Option<&Remembered>,
    newest: &Checked,
    still: impl Fn(&Author, &Position) -> Read<MayWrite>,
    entries: &dyn Entries,
) -> Result<ToName, NotTaken> {
    let mut seen_late = Vec::new();
    let mut looked_back = LookedBack::ToTheEnd;
    let mut opened = 0usize;
    // What is still to be read. Whatever names an entry has a higher number, so the highest one comes first.
    let mut open: BTreeMap<LogPoint, Open> = BTreeMap::new();
    open.insert(newest.entry().point, Open::at(*newest.entry()));
    if let Some(entry) = taken.map(Remembered::entry) {
        let of_ours = Open {
            taken: true,
            ..Open::at(*entry)
        };
        open.insert(entry.point, of_ours);
    }
    // Every entry up to the one that was taken lies on the way through the entries before. Where the files are set back over a bad one the
    // way goes on at an earlier one, and that can lie at the taken one or before it.
    let taken_up_to = taken.map(|taken| taken.entry().number());
    let is_new = |open: &Open| {
        let is_older = Some(open.entry.number()) <= taken_up_to;
        !open.taken && !(is_older && only_as_a_state(&open.links))
    };
    while open.values().any(is_new) {
        let Some((point, next)) = open.pop_last() else {
            break;
        };
        if !next.taken && !is_new(&next) {
            continue;
        }
        if opened >= MOST_OPENED {
            looked_back = LookedBack::NotTo(point.number);
            break;
        }
        opened = opened.saturating_add(1);
        let bytes = if point == newest.entry().point {
            None
        } else {
            Some(entries.opened(&next.entry))
        };
        let is_aside = all_aside(&next.links);
        if matches!(bytes, Some(Read::NotThere)) && (next.taken || !is_aside) {
            // Of an entry that was taken earlier only the ones before it stay unknown. So more is shown and not less.
            if !next.taken && looked_back == LookedBack::ToTheEnd {
                looked_back = LookedBack::NotTo(point.number);
            }
            continue;
        }
        let bytes = bytes
            .as_ref()
            .map(|bytes| bytes.as_ref().map(Vec::as_slice));
        if let (true, Some(bytes)) = (next.taken, bytes) {
            let ours = match read_ours(bytes, &space, &next.entry) {
                Ok(ours) => ours,
                // The same as for one that is not there.
                Err(why) if why.leaves_it_out() => continue,
                Err(why) => return Err(why),
            };
            for earlier in ours.before.entries() {
                let known = open.entry(earlier.point);
                known.or_insert_with(|| Open::at(*earlier)).taken = true;
            }
            continue;
        }
        let entry = match bytes {
            Some(bytes) => match read_named(bytes, &space, &next.entry, &next.links)? {
                OnTheWay::Taken(entry) => entry,
                OnTheWay::LeftOut(_) => continue,
            },
            None => newest.clone(),
        };
        for (earlier, link) in each_before(&entry, &space, &next.links) {
            let earlier = open
                .entry(earlier.point)
                .or_insert_with(|| Open::at(earlier));
            one_more(&mut earlier.entry, &mut earlier.links, link);
        }
        if !is_aside {
            seen_late.extend(late(entry, &still)?);
        }
    }
    seen_late.reverse();
    Ok(ToName {
        after: UpTo::Entry(newest.entry().point),
        seen_late,
        looked_back,
    })
}

/// The entry, when its author may not write any more, or was out and names a place from before he came back.
fn late(
    entry: Checked,
    still: &impl Fn(&Author, &Position) -> Read<MayWrite>,
) -> Result<Option<SeenLate>, Unknown> {
    let author = &entry.body().author;
    match still(author, &entry.body().position) {
        Read::Known(MayWrite::Still) => Ok(None),
        Read::Known(MayWrite::NoMore { since } | MayWrite::WasOut { since }) => {
            let dated = if entry.body().made_at > since {
                Dated::AfterTheRemoval
            } else {
                Dated::BeforeTheRemoval
            };
            Ok(Some(SeenLate { entry, dated }))
        }
        Read::NotThere => Err(Unknown::Author {
            member: author.member,
            device: author.device,
        }),
        Read::NotKnown(why) => Err(Unknown::Members(why)),
    }
}

/// One move of the head of a space, as the node remembers it. The node cannot read the entry. It knows its number and hash from the value
/// of the head, and who sent it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HeadMove {
    /// The entry to which the head points since then.
    pub entry: LogPoint,
    /// Whether the entry counts with the new key when the key does not name it (`azlin_spaces::Writers::with_a_new_key`).
    pub with_the_key: WithTheKey,
}

/// Whether an entry counts with a new key that names an entry before it.
///
/// Every device asks this about each entry after the named one: could its author write at the place that the key names? So the node asks the
/// same. "May he write now" would be another question. Example: Carol wrote entry 101, was taken out of the project at place 50 of the team
/// log, and is in it again since place 55. The new key names place 52 and entry 100. Now she may write, at place 52 she could not. With this
/// key every device would refuse entry 101, and nobody could read past it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WithTheKey {
    /// Its author may write now, and could at the place that the key names.
    Counts,
    /// He may not, or could not. The key has to name this entry or a later one.
    Falls,
}

/// The moves of the head that a node remembers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moves<'a> {
    /// Every move to an entry with this number or a higher one is in the list, except those that a restore has set back. A node that has
    /// forgotten none says 1.
    pub all_from: EntryNumber,
    /// The moves, in any order.
    pub list: &'a [HeadMove],
}

/// Why a new key has to name another entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum NameAnother {
    /// The node does not remember any more who moved the head so long ago. One of them may have been taken out since, and his honest work
    /// would be lost without a word. Nor can it say whether the log has the named entry.
    #[error("this server knows who wrote the entries from {all_from} on, and the new key names an older one")]
    Forgotten {
        /// The oldest entry whose writer the node still knows.
        all_from: EntryNumber,
    },
    /// The log does not have the named entry, and no earlier key named it.
    #[error("the log of the space does not have the entry {0} that the new key names")]
    NotInTheLog(LogPoint),
    /// With this key an entry would not count any more that every device has taken. The new key names it, or a later one.
    #[error("the new key has to name entry {0} or a later one, or honest work would be lost")]
    AtLeast(LogPoint),
}

/// Whether a new key of a space may name `after`.
///
/// `keys` are the new keys of the space so far (`SpaceState::key_changes` of `azlin-spaces`).
///
/// That a key names nothing older than the key before it is asked elsewhere, by the check of the member list (`azlin_spaces::admit`).
///
/// # Errors
///
/// [`NameAnother`]. The manager's device looks at the log again, names the newest entry and signs the key once more.
pub fn may_name(after: &UpTo, keys: &[KeyChange], moves: &Moves<'_>) -> Result<(), NameAnother> {
    let named = match after {
        UpTo::Nothing => 0,
        UpTo::Entry(point) => point.number.get(),
    };
    let forgotten = NameAnother::Forgotten {
        all_from: moves.all_from,
    };
    // The entry directly before the oldest remembered one is enough: everybody who wrote after it is in the list.
    if named.saturating_add(1) < moves.all_from.get() {
        return Err(forgotten);
    }
    if let UpTo::Entry(point) = after {
        let in_the_log = moves.list.iter().any(|moved| moved.entry == *point);
        let named_before = keys.iter().any(|key| key.after == *after);
        if !in_the_log && !named_before {
            return Err(if point.number < moves.all_from {
                forgotten
            } else {
                NameAnother::NotInTheLog(*point)
            });
        }
    }
    let last_that_falls = moves
        .list
        .iter()
        .filter(|moved| moved.with_the_key == WithTheKey::Falls)
        .map(|moved| moved.entry)
        .max_by_key(|entry| entry.number);
    match last_that_falls {
        Some(entry) if entry.number.get() > named => Err(NameAnother::AtLeast(entry)),
        Some(_) | None => Ok(()),
    }
}
