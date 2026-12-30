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

use std::collections::BTreeMap;

use azlin_chain::is_earlier;
use azlin_regbase::Place;
use azlin_seams::AccountId;

use crate::body::{Author, Body, Home};
use crate::check::Refusal;
use crate::names::EntryNumber;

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

/// The places of the guests, for each account the older one first. Each is a later one than the one before it, by the number of the restore
/// first and then by its own number.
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
    pub(crate) fn note_entry(&mut self, body: &Body) {
        if let Some((account, log)) = body.author.guest_place() {
            let named_by = body.number;
            self.note(account, GuestPlace { log, named_by });
        }
    }

    pub(crate) fn note(&mut self, account: AccountId, place: GuestPlace) {
        if self.0.len() >= MOST_GUESTS && !self.0.contains_key(&account) {
            return;
        }
        let places = self.0.entry(account).or_default();
        // With one number and another hash one of the two guests has invented his place. The first one stays, and no later one is refused
        // for it.
        if places
            .last()
            .is_some_and(|last| !is_earlier(&last.log, &place.log))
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
    pub(crate) fn check(&self, body: &Body) -> Result<(), Refusal> {
        let Some((account, log)) = body.author.guest_place() else {
            return Ok(());
        };
        let places = self.0.get(&account).into_iter().flatten();
        match places.rev().find(|it| it.named_by < body.number) {
            Some(last) if is_earlier(&log, &last.log) => Err(Refusal::GuestFell {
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
