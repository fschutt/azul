//! What devices say about a wrapped key: it does not open.
//!
//! Example: a program on Mallory's laptop seals rubbish to Anna as "the key of the space". A wrap that lies there is never replaced, so nobody would
//! hear that Anna has no key. Her phone calls the wrap damaged, and the group notes it beside the wrap.
//!
//! | then | |
//! |---|---|
//! | the wrap is still given out | a false word takes nothing away from anybody |
//! | Anna is among those who miss the key | so another device seals it for her |
//! | the new wrap takes the place | when neither the device that called the old one damaged has sealed it, nor, for a day, whoever sealed the old one |
//!
//! **Why another device.** A thief has Anna's phone for an hour and calls every wrap of hers damaged. He cannot replace one of them, because the phone
//! that said it may not. The next honest device leaves a good one.
//!
//! **A wrap for a group** has many readers. Mallory is one of them and has a phone and a laptop. If another device were enough, her phone would say
//! that the wrap is damaged, her laptop would seal rubbish, and the good one would be gone for the whole group. So the new one has to come from
//! somebody who may change the key itself: a manager of the space, or an administrator for the key of a group.
//!
//! **Whoever sealed the damaged one waits for a day.** Mallory's laptop sealed the rubbish. If it could bring the next one as well, it would be the
//! first one each time, and after three times Anna would have to wait until tomorrow. So on this day and on the next one the new wrap comes from
//! somebody else ([`Before`]). After that Mallory may bring one again, and this is on purpose: perhaps a fault in a program made the bad one, and
//! nobody but Mallory has that old key.
//!
//! The wraps of the spaces ([`crate::space_rows`]) and those of persons, groups and names ([`crate::team_rows`]) follow this one rule.

use azlin_regbase::{DayStart, DeviceId, LeaderTime};
use azlin_seams::Span;

use crate::canon::{Canon, Reader, Writer};
use crate::error::CanonError;

/// So many times in one day a place can be called damaged. Each time costs a new wrap.
pub const DAMAGED_IN_A_DAY: u8 = 3;

/// So long after the day of the word whoever sealed the damaged wrap brings no other one.
const SEALER_WAITS: Span = Span::days(1);

/// How often a place was called damaged on the last day on which somebody said so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OnDay {
    day: DayStart,
    times: u8,
}

/// What stands beside a wrap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Called {
    /// Nobody has called it damaged.
    #[default]
    Never,
    /// It lies there, is given out, and counts as missing.
    Damaged { by: DeviceId, said: OnDay },
    /// An earlier one in this place was damaged. This is the one that came for it.
    Renewed { said: OnDay },
}

/// What becomes of the word that a wrap is damaged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Word {
    /// This is to be written beside the wrap.
    Noted(Called),
    /// It stands there already, so there is nothing to write. The first device that said it stays the one whose own wrap is refused.
    StandsAlready,
    /// It was said [`DAMAGED_IN_A_DAY`] times today.
    TooOften,
}

/// Who opens a wrap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose {
    /// One person, or one device of a person.
    OfAPerson,
    /// Everybody in a group. It matters who brings the new one.
    OfAGroup(Brings),
}

/// What somebody who brings a wrap may do with the key that is in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Brings {
    /// They may give the space or the group a new key at any time, so a wrong wrap from them is nothing new.
    MayChangeTheKey,
    /// They only have the key.
    HasTheKey,
}

/// What whoever brings the new wrap has to do with the one that lies there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Before {
    /// They sealed it. For a wrap that other people open, every device of the person who sealed it counts as the one that did.
    TheySealedIt,
    /// Somebody else did, or nobody can tell.
    SomebodyElse,
}

/// A new wrap for a place in which one lies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Next {
    /// The device that has sealed it.
    pub by: DeviceId,
    pub whose: Whose,
    pub before: Before,
}

/// Whether a new wrap can take the place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    /// It can, and this stands beside it from then on.
    Open(Called),
    /// What lies there stays.
    Taken,
}

impl OnDay {
    /// Whether it is the day of the word or the one after it.
    fn is_fresh(&self, now: LeaderTime) -> bool {
        let last = self.day.plus_days(SEALER_WAITS);
        last.is_none_or(|last| DayStart::of(now) <= last)
    }
}

impl Called {
    /// Whether whoever should open this wrap is among those who miss the key.
    #[must_use]
    pub const fn is_missing(&self) -> bool {
        match self {
            Called::Damaged { .. } => true,
            Called::Never | Called::Renewed { .. } => false,
        }
    }

    /// `by` calls the wrap damaged. That it is one of theirs was looked at before.
    #[must_use]
    pub fn damaged(&self, by: DeviceId, now: LeaderTime) -> Word {
        let day = DayStart::of(now);
        let times = match self {
            Called::Damaged { .. } => return Word::StandsAlready,
            Called::Renewed { said } if said.day == day => said.times.saturating_add(1),
            Called::Renewed { .. } | Called::Never => 1,
        };
        if times > DAMAGED_IN_A_DAY {
            return Word::TooOften;
        }
        let said = OnDay { day, times };
        Word::Noted(Called::Damaged { by, said })
    }

    /// Whether this new wrap can take the place of the one that lies there. That its sender may bring it at all was looked at before.
    #[must_use]
    pub fn takes(&self, next: &Next, now: LeaderTime) -> Room {
        let said = match self {
            Called::Damaged { said, .. } => said,
            Called::Never | Called::Renewed { .. } => return Room::Taken,
        };
        match next.before {
            Before::TheySealedIt if said.is_fresh(now) => Room::Taken,
            Before::TheySealedIt | Before::SomebodyElse => self.room_for(next.by, next.whose),
        }
    }

    /// [`Called::takes`] without the look at who sealed the one that lies there.
    #[must_use]
    pub fn room_for(&self, sealer: DeviceId, whose: Whose) -> Room {
        let (by, said) = match *self {
            Called::Damaged { by, said } => (by, said),
            Called::Never | Called::Renewed { .. } => return Room::Taken,
        };
        match whose {
            Whose::OfAGroup(Brings::HasTheKey) => Room::Taken,
            Whose::OfAPerson | Whose::OfAGroup(Brings::MayChangeTheKey) => {
                if sealer == by {
                    Room::Taken
                } else {
                    Room::Open(Called::Renewed { said })
                }
            }
        }
    }
}

impl Canon for OnDay {
    fn put(&self, w: &mut Writer) {
        self.day.put(w);
        w.u8(self.times);
    }

    fn get(r: &mut Reader<'_>) -> Result<OnDay, CanonError> {
        let day = DayStart::get(r)?;
        match r.u8()? {
            times @ 1..=DAMAGED_IN_A_DAY => Ok(OnDay { day, times }),
            _ => Err(CanonError::BadValue("OnDay")),
        }
    }
}

impl Canon for Called {
    fn put(&self, w: &mut Writer) {
        match self {
            Called::Never => w.u8(1),
            Called::Damaged { by, said } => {
                w.u8(2);
                by.put(w);
                said.put(w);
            }
            Called::Renewed { said } => {
                w.u8(3);
                said.put(w);
            }
        }
    }

    fn get(r: &mut Reader<'_>) -> Result<Called, CanonError> {
        match r.u8()? {
            1 => Ok(Called::Never),
            2 => Ok(Called::Damaged {
                by: DeviceId::get(r)?,
                said: OnDay::get(r)?,
            }),
            3 => Ok(Called::Renewed {
                said: OnDay::get(r)?,
            }),
            _ => Err(CanonError::BadTag("Called")),
        }
    }
}

#[cfg(test)]
#[path = "damaged_test.rs"]
mod tests;
