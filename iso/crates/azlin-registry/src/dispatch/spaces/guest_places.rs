//! How far whoever made a new key had read the team logs of the guests' accounts.
//!
//! Example: Carol of another company reads in "plans". The newest key was made when its author had read 38 entries of her company's log. She leaves the company
//! with entry 40. A device that sees this knows by the table that the key went to her, and makes the next one. The table of that one says 40 or more, so
//! nobody makes a third key because of her.
//!
//! A table that names an entry which does not exist would hide that: with the place 9,000 every later loss looks as if the author had known of it. So
//! each place has to be in the log as it is here. An account may be missing: whoever made the key could not read its log, and then a loss there makes the
//! next key due.

use std::collections::BTreeSet;

use azlin_known::Read;
use azlin_regbase::{AccountId, Fits};
use azlin_spaces::Grantee;
use azlin_wire::verbs::GuestPlaces;

use super::ends::{no_entry, Now};
use super::refused::{ListSays, Refused};
use super::take::{failed, Stop};
use crate::store::RegistryRead;

/// Compares the table with the list and with the logs of these accounts. That its hash is the one in the entry was asked before.
pub(super) fn check<R: RegistryRead + ?Sized>(
    by: &Now<'_, R>,
    table: &GuestPlaces,
) -> Result<(), Stop> {
    let accounts: BTreeSet<AccountId> = by
        .list
        .active_grants()
        .filter_map(|grant| match grant.grantee {
            Grantee::External { account, .. } => Some(account),
            Grantee::Member(_) | Grantee::Group(_) | Grantee::Capability(_) => None,
        })
        .collect();
    for named in table.places.as_slice() {
        // The entry follows the newest one of the list, so the device knows who is a guest.
        if !accounts.contains(&named.account) {
            return Err(no_entry());
        }
        let not_known = |says: Refused| match by.guests.failure() {
            Some(why) => failed(why),
            None => says.into(),
        };
        match by.guests.team(named.account) {
            Read::Known(_) => {}
            // Another metadata group keeps this account by now. The device leaves it out of the table: to read on would not help it.
            Read::NotThere | Read::NotKnown(_) => return Err(not_known(Refused::OtherAccount)),
        }
        match by.guests.fits(named.account, &named.place) {
            Fits::Same => {}
            // The device reads that log again and makes its entry once more.
            Fits::OtherHash | Fits::NotReadYet | Fits::LostWithRestore => {
                return Err(Refused::ReadOn(by.places).into());
            }
            Fits::NotKnown => return Err(not_known(Refused::List(ListSays::NotKnown))),
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "guest_places_test.rs"]
mod tests;
