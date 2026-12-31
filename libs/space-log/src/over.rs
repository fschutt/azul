//! How a space goes on when the newest entry of its log is a bad one.
//!
//! Example: Eve is an editor. Her program writes an entry 101 that nobody can read. The server cannot see that, because it cannot open the
//! entry, and from then on every device refuses the head. So one of the others makes entry 102. It stands on 101, because the storage knows no
//! other head, and it sets the files back to entry 100 ([`crate::Kind::SetBack`]). Everybody leaves 101 out and goes on from 102
//! ([`crate::links`]).
//!
//! [`last_good`] finds the entry to go back to, and [`Next::over`] says what the new entry takes from the head. The two answer the questions
//! that every device has to answer in the same way. Whether this device may write is asked elsewhere.
//!
//! # Who does it, and when
//!
//! One device is enough for all, and it does not matter which one ([`LastGood::who`]):
//!
//! - **At once,** when everybody sees the same fault and this device has the entry that was directly before the bad ones. Example: this
//!   computer stands on entry 98. Anna has written 99 and 100, and Eve the unreadable 101. The head 101 says by a hash which head it has
//!   replaced ([`EntryRef::replaced`]). The storage still has its older heads, and the one with this hash is that of entry 100
//!   ([`Entries::replaced_by`]).
//! - **After [`OTHERS_FIRST_SECS`],** when the storage does not have that older head any more. Then this computer knows that there was one
//!   after 98, and not which. Anna's laptop knows. When it is online it goes back to 100 before the time is over. When it is not, this
//!   computer goes back to 98, and Anna's laptop finds out later that its 100 was passed over ([`Refusal::OverOurs`]) and brings it back in
//!   the same way.
//! - **When a person says so,** when the fault can be one of the server, or of this device. Example: the storage says that it does not have
//!   entry 101.
//!
//! # The first entry of a space
//!
//! When the very first entry of a space is bad there is nothing to go back to, and [`last_good`] says so with `None`. Whoever made that entry
//! has made the space, and nobody has put a file into it yet. So the person makes a new one.

use std::collections::BTreeMap;

use azlin_known::Read;
use azlin_regbase::LeaderTime;

use crate::body::Before;
use crate::check::{
    check, check_named, named_body, still_counts, Ahead, Checked, Contradiction, Next, NotTaken,
    Refusal, Taken, TAKEN_BY_US,
};
use crate::links::LeftOut;
use crate::names::{EntryRef, LogPoint, Replaced, ShownHead, UpTo};
use crate::part::part;
use crate::space::{Place, Space};
use crate::walk::{to_the_end, Entries, GoesOn, Remembered, Walk, MOST_OPENED};

/// So many seconds a device waits before it sets the files back when another one can know of a later good entry. A device that is online
/// reads the head several times in this time.
pub const OTHERS_FIRST_SECS: u64 = 600;

/// The newest entry that counts, below one or more that do not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LastGood {
    /// The entry. The new one sets the files back to it and has its root.
    pub entry: Checked,
    /// The bad ones after it, the newest first, each with what is wrong. The person gets to see them with the name in each.
    pub over: Vec<LeftOut>,
    /// How this device knows that no good entry lies in between.
    pub in_between: InBetween,
}

/// Whether good entries can lie between the last good one that a device has found and the bad ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InBetween {
    /// No. The lowest of the bad ones has replaced the head of the last good one, and this device has read that one.
    Nothing,
    /// The lowest of the bad ones has replaced another head, and nobody could say which entry that was.
    Perhaps,
}

/// Who decides that the files are set back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WhoDecides {
    /// The program, at once.
    Program,
    /// The program, when the head is still the same after [`OTHERS_FIRST_SECS`].
    ProgramLater,
    /// A person.
    Person,
}

impl LastGood {
    /// Whether the program makes the new entry by itself.
    #[must_use]
    pub fn who(&self) -> WhoDecides {
        // The head says one entry before it and its own entry another. When this device has read the one that the head says, the entry is the
        // false one.
        let is_clear = |why: &NotTaken| {
            let says_another = matches!(
                why,
                NotTaken::Refused(Refusal::Contradiction(Contradiction::Replaced { .. }))
            );
            why.is_final() || (says_another && self.in_between == InBetween::Nothing)
        };
        if !self.over.iter().all(|it| is_clear(&it.why)) {
            return WhoDecides::Person;
        }
        match self.in_between {
            InBetween::Nothing => WhoDecides::Program,
            InBetween::Perhaps => WhoDecides::ProgramLater,
        }
    }
}

impl Next {
    /// What an entry says that sets the files back over the head, whatever the head points to; `None` after the largest number.
    ///
    /// It names the entry of the head under the number of the head. An entry that says another number for itself is one of those that
    /// everybody leaves out, and our own storage takes no such head. There is one exception: after a restore a good head has another number
    /// than its entry.
    #[must_use]
    pub fn over(head: &ShownHead, space: &Space<'_>) -> Option<Next> {
        let is_the_restored = space.set_back().is_some_and(|(epoch, end)| {
            epoch == head.restore_epoch && end == UpTo::Entry(head.entry.point)
        });
        let before = if is_the_restored {
            head.entry
        } else {
            named_by_the_head(head)
        };
        Some(Next {
            number: head.number.next()?,
            before: Before::After(before),
            restore_epoch: head.restore_epoch,
        })
    }
}

/// The entry of a head, under the number at which the head stands.
const fn named_by_the_head(head: &ShownHead) -> EntryRef {
    EntryRef {
        point: LogPoint {
            number: head.number,
            hash: head.entry.point.hash,
        },
        ..head.entry
    }
}

/// Finds the newest good entry below a head that is not taken.
///
/// The program calls it when [`check`] or [`crate::goes_on`] has refused the head, or could not judge it, or when the rows of a new entry do not
/// name what it did ([`Checked::names_the_difference`]). `ours` is its note about the last entry that it took; `None` for a device that has
/// taken none. `found` are the entries in which the program itself has found a fault, for example false rows.
///
/// `None`: the head is good by now, there is no good entry below it, or this device cannot say which one it is. In the last case another
/// device does it.
///
/// # Errors
///
/// [`NotTaken`]: the head cannot be judged now, or its fault is not one of the entry. Example: the storage shows a state from before a restore.
/// The program asks again later and sets nothing back.
pub fn last_good(
    space: Space<'_>,
    ours: Option<&Remembered>,
    head: &ShownHead,
    found: &[LeftOut],
    entries: &dyn Entries,
) -> Result<Option<LastGood>, NotTaken> {
    if space.place == Place::AtTheSameTime {
        // Nobody sets anything back there. Whoever brings two states together makes a merge.
        return Ok(None);
    }
    let mut search = Search {
        space,
        ours,
        entries,
        bad: found.iter().map(|it| (it.entry.point, it.why)).collect(),
        over: Vec::new(),
        opened: 0,
        since: None,
    };
    search.go_down(head)
}

/// The way down from the head.
struct Search<'a> {
    space: Space<'a>,
    ours: Option<&'a Remembered>,
    entries: &'a dyn Entries,
    /// The entries that are known to be bad, or to stand on a bad one, before the way has come to them.
    bad: BTreeMap<LogPoint, NotTaken>,
    over: Vec<LeftOut>,
    opened: usize,
    /// When this device had the first of the entries that were passed.
    since: Option<LeaderTime>,
}

/// What the way has found at one entry.
enum Found {
    /// This is the last good one.
    Good(Checked),
    /// It is bad, and it says that this one was before it.
    Below(EntryRef),
    /// It is bad, and it does not say what was before it.
    End,
}

impl Search<'_> {
    fn go_down(&mut self, head: &ShownHead) -> Result<Option<LastGood>, NotTaken> {
        let mut at = named_by_the_head(head);
        let mut found = match self.look_at_the_head(head)? {
            Found::Good(_) => return Ok(None),
            found @ (Found::Below(_) | Found::End) => found,
        };
        loop {
            let lowest_bad = at;
            at = match found {
                // It is the one that the lowest bad one has replaced: each step down was compared with the hash.
                Found::Good(entry) => return Ok(Some(self.answer(entry, InBetween::Nothing))),
                Found::Below(before) => before,
                Found::End => match self.replaced_by(&lowest_bad) {
                    Some(before) => before,
                    None => return self.go_back_to_ours(&lowest_bad),
                },
            };
            let ours = self.ours.map(|ours| ours.entry().number());
            if Some(at.number()) <= ours || self.opened > MOST_OPENED {
                return self.go_back_to_ours(&lowest_bad);
            }
            found = self.look_at(&at)?;
        }
    }

    /// The entry before a bad one, when the storage still has its head.
    fn replaced_by(&self, bad: &EntryRef) -> Option<EntryRef> {
        let Read::Known(before) = self.entries.replaced_by(bad) else {
            return None;
        };
        let is_it = bad.replaced == Replaced::Head(before.value_hash());
        (is_it && before.number() < bad.number()).then_some(before)
    }

    /// The entry of the head. Here the storage says the number and the restore epoch too, so the two are compared.
    fn look_at_the_head(&mut self, head: &ShownHead) -> Result<Found, NotTaken> {
        let entry = head.entry;
        self.passes(&entry.point);
        let opened = self.entries.opened(&entry);
        let opened = opened.as_ref().map(Vec::as_slice);
        let checked = check(opened, &self.space, head);
        let judged = match checked {
            Ok(Taken::Newest(entry)) => self.goes_on(entry)?,
            // A good entry that a signed restore names. Somebody has called the search without a reason.
            Ok(Taken::Restored { entry, .. }) => Ok(entry),
            Err(why) => Err(why),
        };
        let why = match judged {
            Ok(entry) => return Ok(Found::Good(entry)),
            Err(why) => why,
        };
        self.is_bad(&named_by_the_head(head), why)?;
        if entry.number() != head.number {
            // The head points to an old entry. What was before that one was not before the head.
            return Ok(Found::End);
        }
        Ok(self.below(opened, &entry))
    }

    fn look_at(&mut self, entry: &EntryRef) -> Result<Found, NotTaken> {
        self.passes(&entry.point);
        let opened = self.entries.opened(entry);
        let opened = opened.as_ref().map(Vec::as_slice);
        let ahead = Ahead {
            vouched: false,
            since: self.since,
        };
        let judged = match self.bad.get(&entry.point).copied() {
            Some(why) => Err(why),
            None => match check_named(opened, &self.space, entry, ahead) {
                Ok(entry) => self.goes_on(entry)?,
                Err(why) => Err(why),
            },
        };
        let why = match judged {
            Ok(entry) => return Ok(Found::Good(entry)),
            Err(why) => why,
        };
        self.is_bad(entry, why)?;
        Ok(self.below(opened, entry))
    }

    fn passes(&mut self, point: &LogPoint) {
        self.opened = self.opened.saturating_add(1);
        self.since = self
            .since
            .into_iter()
            .chain(self.space.waits.since(point))
            .min();
    }

    /// Notes an entry that is passed over, or ends the search when nobody can say that yet.
    fn is_bad(&mut self, entry: &EntryRef, why: NotTaken) -> Result<(), NotTaken> {
        if why.asks_again() {
            return Err(why);
        }
        self.over.push(LeftOut { entry: *entry, why });
        Ok(())
    }

    /// What a bad entry says about the one before it, when that is the one that its head has replaced.
    fn below(&self, opened: Read<&[u8]>, entry: &EntryRef) -> Found {
        let before = named_body(opened, self.space.id, entry).map(|body| body.before);
        match before {
            Ok(Before::After(before)) => Found::Below(before),
            Ok(Before::First | Before::Merged(..)) | Err(_) => Found::End,
        }
    }

    /// Whether an entry that is good by itself also goes on from the last one of this device, over good ones.
    fn goes_on(&mut self, entry: Checked) -> Result<Result<Checked, NotTaken>, NotTaken> {
        if let Some(why) = self.bad.get(&entry.entry().point).copied() {
            return Ok(Err(why));
        }
        let Some(ours) = self.ours else {
            return Ok(Ok(entry));
        };
        let mut walk = Walk::new(self.space, ours, &entry);
        let answer = to_the_end(&mut walk, self.entries);
        self.opened = self.opened.saturating_add(walk.way().len());
        let why: NotTaken = match answer {
            GoesOn::Yes => return Ok(Ok(entry)),
            // Ours is gone or false, and that is no fault of this one. Its own way back is checked with the search for the common one.
            GoesOn::OursFell(_) | GoesOn::SetBack { .. } => {
                return match part(self.space, ours, &entry, self.entries) {
                    Ok(_) => Ok(Ok(entry)),
                    Err(why) if why.asks_again() => Err(why),
                    Err(why) => Ok(Err(why)),
                };
            }
            GoesOn::No => Refusal::WithoutOurs {
                number: entry.entry().number(),
                ours: ours.entry().number(),
            }
            .into(),
            GoesOn::Refused(why) => why.into(),
            GoesOn::NotKnown(why) => why.into(),
        };
        if why.asks_again() {
            return Err(why);
        }
        // Every entry from the bad one up to this one stands on it, so none of them has to be tried by itself.
        let from = match &why {
            NotTaken::Refused(why) => why.number(),
            NotTaken::NotKnown(_) => None,
        };
        let on_the_way = walk.in_the_log().map(|entry| entry.entry().point);
        let bad = on_the_way.filter(|point| Some(point.number) >= from);
        self.bad.extend(bad.map(|point| (point, why)));
        Ok(Err(why))
    }

    fn answer(&mut self, entry: Checked, in_between: InBetween) -> LastGood {
        LastGood {
            entry,
            over: core::mem::take(&mut self.over),
            in_between,
        }
    }

    /// The way has come to the last entry of this device, or ends above it.
    fn go_back_to_ours(&mut self, lowest_bad: &EntryRef) -> Result<Option<LastGood>, NotTaken> {
        let Some(ours) = self.ours else {
            return Ok(None);
        };
        let Some(known) = self.newest_known(ours)? else {
            return Ok(None);
        };
        let opened = self.entries.opened(&known);
        let opened = opened.as_ref().map(Vec::as_slice);
        let entry = check_named(opened, &self.space, &known, TAKEN_BY_US)?;
        let in_between = if lowest_bad.replaced == Replaced::Head(known.value_hash()) {
            InBetween::Nothing
        } else {
            InBetween::Perhaps
        };
        Ok(Some(self.answer(entry, in_between)))
    }

    /// The newest good entry that this device knows without the storage: its last one, or the one to which a restore has set the log back
    /// since; `None` when it does not have that one, or when its own does not count any more.
    fn newest_known(&self, ours: &Remembered) -> Result<Option<EntryRef>, NotTaken> {
        let restored = self
            .space
            .set_back()
            .filter(|(epoch, _)| *epoch > ours.restore_epoch);
        let mut had = ours.history.read();
        match restored.map(|(_, end)| end) {
            Some(UpTo::Nothing) => return Ok(None),
            Some(UpTo::Entry(end)) if end.number < ours.entry().number() => {
                return Ok(had.find(|entry| entry.point == end));
            }
            Some(UpTo::Entry(_)) | None => {}
        }
        match still_counts(&self.space, &ours.claim()) {
            Ok(()) => Ok(Some(*ours.entry())),
            Err(why) if why.asks_again() => Err(why),
            Err(_) => Ok(None),
        }
    }
}
