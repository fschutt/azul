//! The places that guests have named in the logs of their own accounts.
//!
//! A guest's device is looked up in the log of his own account, at the place that he names. When his account takes a device out at place 20,
//! that device can still name place 10 and is found there. So along the log of a space the places of one account never fall: after an entry
//! that names place 25 nobody of that account can name 10 any more.
//!
//! A device writes down the places that it has seen, each with the entry that named it. When its last entry was lost with a restore, or was
//! false, only the places up to the entry that both histories have still count. Example: entry 88 names place 25, entry 91 names place 26,
//! and the storage is set back to entry 90. The 26 is forgotten, because every device that was not ahead of the copy takes a 25 next. The
//! 25 stays.
//!
//! The account of the guest can be set back itself. Then some places are gone from its log and the numbers are given out again, so a place is
//! compared only when it is in the log of today ([`crate::Members::fits`]).
//!
//! An entry that somebody has set the files back over names no place either. Example: entry 104 of a guest names place 25, and entry 105 sets
//! the files back to 103. A device that comes later reads 104 only in passing, and one that cannot open it leaves it out. So a device that
//! stood on 104 forgets the 25 with entry 105, and all of them take the same entries afterwards.

use std::collections::BTreeMap;

use azlin_regbase::Place;
use azlin_seams::AccountId;

use crate::body::{Author, Body, Home, Kind};
use crate::check::Refusal;
use crate::names::EntryNumber;
use crate::places::{is_there, Fits, WhichList};
use crate::space::Space;

/// The most accounts of guests whose places a device keeps. It takes entries of further ones and does not notice when their place falls.
pub const MOST_GUESTS: usize = 1_024;

/// The most places that a device keeps for one account. When there are more it drops the one that was the newest for the shortest stretch of
/// entries. Example: entry 88 names place 25, and the entries 91 to 94 name 26 to 29. The 26 goes, so after a restore to entry 90 the 25 is
/// still there.
pub const MOST_PLACES: usize = 4;

/// A place in the log of a guest's account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GuestPlace {
    pub(crate) log: Place,
    /// The first entry that named it.
    pub(crate) named_by: EntryNumber,
}

/// The places of the guests, for each account the older one first. Each is a later one than the one before it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GuestPlaces(BTreeMap<AccountId, Vec<GuestPlace>>);

impl Author {
    /// The account of a guest and the place that he names in its team log.
    pub(crate) fn guest_place(&self) -> Option<(AccountId, Place)> {
        match self.home {
            Home::Here => None,
            Home::Elsewhere { account, log } => Some((account, log)),
        }
    }
}

impl GuestPlaces {
    /// Notes what an entry names, when a guest made it. The entries come in the order of the log.
    pub(crate) fn note_entry(&mut self, body: &Body, space: &Space<'_>) {
        let Some((account, log)) = body.author.guest_place() else {
            return;
        };
        if !is_there(space, WhichList::Guest(account), &log) {
            return;
        }
        if let Some(places) = self.0.get_mut(&account) {
            places.retain(
                |it| match space.members.fits(WhichList::Guest(account), &it.log) {
                    Fits::Same | Fits::NotReadYet | Fits::NotKnown => true,
                    Fits::OtherHash | Fits::LostWithRestore => false,
                },
            );
        }
        let named_by = body.number;
        self.note(account, GuestPlace { log, named_by });
    }

    /// Forgets what the entries have named that this one sets the files back over.
    pub(crate) fn set_back_by(&mut self, body: &Body) {
        match &body.kind {
            Kind::SetBack { to, .. } => *self = self.up_to(Some(to.number())),
            Kind::Change { .. }
            | Kind::Compaction { .. }
            | Kind::Checkpoint { .. }
            | Kind::Yes { .. } => {}
        }
    }

    /// Notes a place that comes after all those that are here, or is no later one than the last of them.
    pub(crate) fn note(&mut self, account: AccountId, place: GuestPlace) {
        if self.0.len() >= MOST_GUESTS && !self.0.contains_key(&account) {
            return;
        }
        let places = self.0.entry(account).or_default();
        if places
            .last()
            .is_some_and(|last| place.log.seq <= last.log.seq)
        {
            return;
        }
        if places.len() >= MOST_PLACES {
            let next = places.iter().skip(1).chain([&place]);
            let stretches = places.iter().zip(next).map(|(this, next)| {
                let (from, to) = (this.named_by.get(), next.named_by.get());
                to.saturating_sub(from)
            });
            let shortest = stretches.enumerate().min_by_key(|(_, stretch)| *stretch);
            if let Some((at, _)) = shortest {
                places.remove(at);
            }
        }
        places.push(place);
    }

    /// Whether the place of an entry is no earlier one than those that the entries before it have named.
    pub(crate) fn check(&self, body: &Body, space: &Space<'_>) -> Result<(), Refusal> {
        let Some((account, log)) = body.author.guest_place() else {
            return Ok(());
        };
        let is_there = |log: &Place| is_there(space, WhichList::Guest(account), log);
        if !is_there(&log) {
            return Ok(());
        }
        let places = self.0.get(&account).into_iter().flatten();
        let mut before = places
            .rev()
            .filter(|it| it.named_by < body.number && is_there(&it.log));
        match before.next() {
            Some(last) if log.seq < last.log.seq => Err(Refusal::GuestFell {
                number: body.number,
                named: log,
                before: last.log,
            }),
            Some(_) | None => Ok(()),
        }
    }

    /// What the entries up to this one have named; nothing for `None`.
    pub(crate) fn up_to(&self, end: Option<EntryNumber>) -> GuestPlaces {
        let mut kept = GuestPlaces::default();
        for (account, place) in self.iter() {
            if end.is_some_and(|end| place.named_by <= end) {
                kept.note(*account, *place);
            }
        }
        kept
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&AccountId, &GuestPlace)> {
        let all = self.0.iter();
        all.flat_map(|(account, places)| places.iter().map(move |place| (account, place)))
    }
}
