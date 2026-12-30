//! A signed head that a device has seen, and what it says about the entries that come later (planning/architecture.md
//! section 5.9 "The team log and the space chains").
//!
//! The leader gives each entry its time, the stamp, and nobody signs it. A head is signed after all entries that it
//! covers. So an entry that a head does not cover came after that head, and its stamp says so too.
//!
//! An example. Anna lets a new laptop in with her paper, on a Monday. It waits for two days, and then she writes with it
//! for a month. She gives it away and takes it out. Servers that somebody has broken into write "Tuesday of the first
//! week" beside that entry. By this stamp the laptop was taken out while it still waited, so it never counted, and every
//! device would throw away what Anna has written in the month. But her telephone has seen a head of last night, and in
//! that one the laptop is still there.
//!
//! Once the telephone has read that entry, a head covers it. A device reads each list from its first entry after every
//! start, so the servers could give the entry its false time then. For that a head also holds one hash over the times of
//! all entries that it covers ([`list_times`](crate::list_times)), and the telephone remembers it.

use azlin_cbor::Value;
use azlin_regbase::written::{case, case_of, fields, group, parts};
use azlin_regbase::{Beside, NotRead, Place, Written};
use azlin_seams::{mutant, ChainSeq, Hash48, RestoreEpoch, Span, Stamp};

use crate::heads::{SpaceHead, TeamHead};
use crate::text;

/// How far the stamp of an entry may lie before a head that does not cover it. When the metadata group gets another
/// leader, the clock of the new one can be some seconds behind the clock of the old one.
///
/// Implements planning/architecture.md section 5.9 and section 2.4 (the leader's time).
///
/// Caller: `SeenHead::check`.
pub const LEADER_CHANGE: Span = Span::minutes(1);

/// How far a list went at one moment, as a device remembers it from a signed head.
///
/// As text for the disk the fields have the numbers 1 to 3.
///
/// Implements planning/architecture.md section 5.9 and section 5.13 (what a device remembers of a head).
///
/// Caller: the client, which makes it of a head whose signature it has checked, keeps the newest one of each list and
/// writes it to its disk; `azlin_teamlog::replay` and `azlin_spaces::replay`, which hold every entry against it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SeenHead {
    /// The newest entry that the head covers, and the newest restore of the metadata.
    pub place: Place,
    /// The times of all entries that the head covers ([`TeamHead::times`], [`SpaceHead::times`]). `None`: somebody told
    /// this device the place alone. Example: an invitation names the entry that let Bob in.
    pub times: Option<Hash48>,
    /// When it was signed.
    pub signed: Stamp,
}

/// An entry says that it came before a signed head, and the head does not cover it. An alarm, like two histories: the
/// servers have kept the entry back when they signed the head, or they give it a false time now.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: `SeenHead::check`; the refusals of the team log and of the member list hold it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "the server says that the entry came at {} (seconds since 1970), and it is missing in the list that was signed at {}",
    .stamp.as_secs(),
    .head.as_secs()
)]
pub struct StampedBeforeHead {
    /// The leader's stamp of the entry.
    pub stamp: Stamp,
    /// The time of the head that does not cover it.
    pub head: Stamp,
}

/// The list has an entry that a signed head names, and the times of the entries up to it are not those that the head
/// names. An alarm, like two histories: the servers have changed the time of an entry since they signed the head, or
/// one of them does so now.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: `SeenHead::check_times`; the refusals of the team log and of the member list hold it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error(
    "the list up to entry {} has other times than the head that was signed at {} (seconds since 1970)",
    .at.get(),
    .head.as_secs()
)]
pub struct OtherTimes {
    /// The entry that both have.
    pub at: ChainSeq,
    /// The time of the head.
    pub head: Stamp,
}

impl SeenHead {
    /// Whether an entry fits this head: it is covered, or its stamp is not before the head. [`LEADER_CHANGE`] is left
    /// free.
    ///
    /// A list covers the entries up to its newest one that were written before its newest restore. Example: this device
    /// has seen entry 900. The servers lose their disks and go back to a copy that ends at entry 850. The next entry
    /// has the number 851 and names the restore, so it is a new one, although 851 is less than 900.
    ///
    /// # Errors
    ///
    /// [`StampedBeforeHead`].
    pub fn check(
        &self,
        seq: ChainSeq,
        restores: RestoreEpoch,
        stamp: Stamp,
    ) -> Result<(), StampedBeforeHead> {
        let is_covered = seq <= self.place.seq && restores <= self.place.restores;
        let is_before = stamp
            .checked_add(LEADER_CHANGE)
            .is_some_and(|latest| latest < self.signed);
        if is_covered || !is_before || mutant!("chain_seen_old_stamp_accepted") {
            Ok(())
        } else {
            Err(StampedBeforeHead {
                stamp,
                head: self.signed,
            })
        }
    }

    /// Whether the entries of a list have the times that this head names. `seq` and `entry` are an entry of the list and its
    /// hash, and `times` is the value of [`list_times`](crate::list_times) up to it ([`crate::Tip::times`]). It is a
    /// question only for the newest entry of the head: for every other one the answer is yes. So a reader asks at the
    /// place of the head, or after each entry.
    ///
    /// Ask it for two heads, because each of them stops somebody else. Example: one server gives a true entry another time.
    /// The head that came with the list says so, also to a telephone that is new here. If somebody holds the keys of the
    /// whole group, that head fits the false time, and the one that this device has seen last night does not.
    ///
    /// After a restore the list can end before the entry that this head names. Then the head from before says nothing any
    /// more, and the next one that is read takes its place.
    ///
    /// # Errors
    ///
    /// [`OtherTimes`], also for `None`: nobody read the list from its first entry, so nobody can say that the times are
    /// right.
    pub fn check_times(
        &self,
        seq: ChainSeq,
        entry: &Hash48,
        times: Option<Hash48>,
    ) -> Result<(), OtherTimes> {
        let is_here = seq == self.place.seq && *entry == self.place.hash;
        let Some(signed) = self.times.filter(|_| is_here) else {
            return Ok(());
        };
        if times == Some(signed) || mutant!("chain_seen_other_times_accepted") {
            Ok(())
        } else {
            Err(OtherTimes {
                at: self.place.seq,
                head: self.signed,
            })
        }
    }

    /// Which of two heads of one list a device keeps: the one that goes further, and of two that go equally far the
    /// later one. Call it only when every entry up to `now` was read and checked against `known`, its time too
    /// ([`SeenHead::check_times`]).
    #[must_use]
    pub fn newer(known: Option<SeenHead>, now: SeenHead) -> SeenHead {
        let Some(known) = known else {
            return now;
        };
        match now.place.beside(&known.place) {
            Beside::After | Beside::LaterRestore => now,
            Beside::Same if now.signed > known.signed && now.has_the_times_of(&known) => now,
            // Two histories are the question of whoever compares the places. Here the first one stays.
            Beside::Same | Beside::Before | Beside::EarlierRestore | Beside::OtherHash => known,
        }
    }

    /// Whether this head says the same about the times as one from before, or `known` says nothing.
    fn has_the_times_of(&self, known: &SeenHead) -> bool {
        known.times.is_none() || self.times == known.times
    }
}

impl From<&TeamHead> for SeenHead {
    fn from(head: &TeamHead) -> SeenHead {
        SeenHead {
            place: head.place,
            times: Some(head.times),
            signed: head.signed,
        }
    }
}

impl From<&SpaceHead> for SeenHead {
    fn from(head: &SpaceHead) -> SeenHead {
        SeenHead {
            place: head.place,
            times: Some(head.times),
            signed: head.signed,
        }
    }
}

impl Written for SeenHead {
    fn to_value(&self) -> Value {
        let times = match &self.times {
            None => case(1, []),
            Some(times) => case(2, [times.to_value()]),
        };
        group([
            self.place.to_value(),
            times,
            Value::Uint(self.signed.as_secs()),
        ])
    }

    fn from_value(value: &Value) -> Result<SeenHead, NotRead> {
        let [place, times, signed] = fields(value)?;
        let times = match case_of(times)? {
            (1, rest) => {
                let [] = parts(rest)?;
                None
            }
            (2, rest) => {
                let [times] = parts(rest)?;
                Some(Hash48::from_value(times)?)
            }
            _ => return Err(NotRead::UnknownCase),
        };
        Ok(SeenHead {
            place: Place::from_value(place)?,
            times,
            signed: Stamp::from_secs(text::number(signed)?),
        })
    }
}
