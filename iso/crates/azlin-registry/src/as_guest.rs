//! In which spaces of other accounts somebody is a guest.
//!
//! A grant stands beside the space, under the account that has it. So nobody finds the spaces of Dora there, who belongs to another company, without
//! reading the grants of all accounts. This is the same thing sorted by her. The store makes it out of the grants in the step in which it keeps them, as
//! it does with [`RegistryRead::space_owner`](crate::RegistryRead::space_owner): so it goes with the end of the grant, and no order can forget it.
//!
//! Example: Alice's company lets Dora into the folder "photos". From that entry on `spaces_as_guest` names the folder for Dora. When Alice takes her
//! out, it does not any more.
//!
//! Each store keeps the list in its own way. What a row of a space says about a guest is asked here by all of them: [`said_by`] and [`taken`].

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use azlin_regbase::{AccountId, MemberId, SpaceId};
use azlin_spaces::Grantee;

use crate::error::StoreError;
use crate::space_rows::{SpaceFact, SpacePart, SpaceRowKey, SpaceRowOf};
use crate::store::PageLimit;

/// Somebody of one account in a space of another one. They sort by the person, and then by the space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct AsGuest {
    /// His own account.
    pub account: AccountId,
    pub member: MemberId,
    /// The space of the other account.
    pub space: SpaceId,
}

/// Whether he has a grant there that counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stands {
    There,
    Gone,
}

/// What a row of a space says about a guest. `None`: it is about something else.
#[must_use]
pub fn said_by(row: &SpaceRowOf) -> Option<(AsGuest, Stands)> {
    let SpaceFact::Grant(space, grant) = &row.fact else {
        return None;
    };
    let stands = if grant.is_active() {
        Stands::There
    } else {
        Stands::Gone
    };
    Some((guest(*space, &grant.grantee)?, stands))
}

/// What it says that this row was taken away, for example with the account that had the space.
#[must_use]
pub fn taken(key: &SpaceRowKey) -> Option<(AsGuest, Stands)> {
    match key {
        SpaceRowKey::Of(space, SpacePart::Grant(grantee)) => {
            Some((guest(*space, grantee)?, Stands::Gone))
        }
        SpaceRowKey::Of(
            _,
            SpacePart::Now | SpacePart::Key { .. } | SpacePart::Took(_) | SpacePart::Moved(_),
        )
        | SpaceRowKey::Root => None,
    }
}

const fn guest(space: SpaceId, grantee: &Grantee) -> Option<AsGuest> {
    match grantee {
        Grantee::External { account, member } => Some(AsGuest {
            account: *account,
            member: *member,
            space,
        }),
        Grantee::Member(_) | Grantee::Group(_) | Grantee::Capability(_) => None,
    }
}

/// The places of one person behind `after`, up to `last` when there is one.
fn between(
    (account, member): (&AccountId, &MemberId),
    after: Option<&SpaceId>,
    last: Option<&SpaceId>,
) -> (Bound<AsGuest>, Bound<AsGuest>) {
    let at = |space: SpaceId| AsGuest {
        account: *account,
        member: *member,
        space,
    };
    let from = match after {
        Some(after) => Bound::Excluded(at(*after)),
        None => Bound::Included(at(SpaceId::from_bytes([0; 16]))),
    };
    let last = last.copied().unwrap_or(SpaceId::from_bytes([0xff; 16]));
    (from, Bound::Included(at(last)))
}

/// Whether there is something between two places. `BTreeMap::range` panics when the first one lies behind the second one.
fn is_empty((from, last): &(Bound<AsGuest>, Bound<AsGuest>)) -> bool {
    match (from, last) {
        (Bound::Excluded(from), Bound::Included(last)) => from >= last,
        (Bound::Included(from), Bound::Included(last)) => from > last,
        (_, Bound::Excluded(_) | Bound::Unbounded) | (Bound::Unbounded, Bound::Included(_)) => {
            false
        }
    }
}

/// Every guest of a store.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Guests(BTreeSet<AsGuest>);

impl Guests {
    pub(crate) fn put(&mut self, said: Option<(AsGuest, Stands)>) {
        match said {
            Some((guest, Stands::There)) => {
                self.0.insert(guest);
            }
            Some((guest, Stands::Gone)) => {
                self.0.remove(&guest);
            }
            None => {}
        }
    }

    pub(crate) fn page(
        &self,
        who: (&AccountId, &MemberId),
        after: Option<&SpaceId>,
        limit: PageLimit,
    ) -> Vec<SpaceId> {
        let range = between(who, after, None);
        if is_empty(&range) {
            return Vec::new();
        }
        let guests = self.0.range(range).take(limit.get());
        guests.map(|guest| guest.space).collect()
    }
}

/// What the changes of a step say about guests, before the store has them.
#[derive(Clone, Debug, Default)]
pub(crate) struct ChangedGuests(BTreeMap<AsGuest, Stands>);

impl ChangedGuests {
    pub(crate) fn put(&mut self, said: Option<(AsGuest, Stands)>) {
        self.0.extend(said);
    }

    /// The page of the store with these changes. `below` reads the store.
    pub(crate) fn page(
        &self,
        who: (&AccountId, &MemberId),
        after: Option<&SpaceId>,
        limit: PageLimit,
        below: impl Fn(Option<&SpaceId>) -> Result<Vec<SpaceId>, StoreError>,
    ) -> Result<Vec<SpaceId>, StoreError> {
        let mut spaces = BTreeSet::new();
        let mut from = after.copied();
        while spaces.len() < limit.get() {
            let page = below(from.as_ref())?;
            // `None`: the store has no more, so every change behind this place is in the page.
            let last = page.last().copied();
            spaces.extend(page);
            let range = between(who, from.as_ref(), last.as_ref());
            if !is_empty(&range) {
                for (guest, stands) in self.0.range(range) {
                    match stands {
                        Stands::There => spaces.insert(guest.space),
                        Stands::Gone => spaces.remove(&guest.space),
                    };
                }
            }
            match last {
                Some(last) => from = Some(last),
                None => break,
            }
        }
        Ok(spaces.into_iter().take(limit.get()).collect())
    }
}

#[cfg(test)]
#[path = "as_guest_test.rs"]
mod tests;
