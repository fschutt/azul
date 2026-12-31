//! To which public key a key of a space is sealed, for everybody in its member list.
//!
//! A person or a group of the account has its key in the log of the team. A guest has his in the log of the team of his own company, and the metadata group
//! reads that log when it keeps his account too. The same functions answer for both, so a guest who left his company or lost a laptop gets no more than a
//! colleague would.
//!
//! Example: Dora works for another company and reads in "photos". Her phone was stolen this morning, so the log of her company says that her key is due.
//! The next key of the folder comes without a wrap for her. In the evening she has a new key, and the laptop of a manager brings her wrap (`keys_add`).
//!
//! **A guest never holds a change up.** Whoever makes a key for a space reads the logs of the companies of its guests, and one of them may not answer now.
//! So a wrap for a guest can be missing, and comes later. One that is there has to be for his newest key.

use std::collections::{BTreeMap, BTreeSet};

use azlin_known::Read;
use azlin_regbase::{AccountId, LeaderTime};
use azlin_seams::{KeyId, MemberId};
use azlin_spaces::Grantee;
use azlin_teamlog::{KeysNow, NewestKey, SealsTo, TeamState};

use super::keys::id_of;
use crate::dispatch::guests::OtherAccounts;
use crate::error::StoreError;
use crate::store::RegistryRead;

const NOT_ALL_READ: StoreError = StoreError::Corrupt("the state of a team without its past");

/// What the key of a space can be sealed to for one name of its list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sealing {
    /// To this public key, and to no other.
    To(KeyId),
    /// To none now: somebody who is out may have the last one, and the next one is not there yet.
    Due { last: Option<KeyId> },
    /// To none: he is not in his team, nobody is in the group, or there has never been a key.
    Nobody { last: Option<KeyId> },
    /// He is a guest, and another metadata group keeps his account. Nobody here can say which key is his.
    NotHere,
    /// Whoever has the link has the key in it.
    InTheLink,
}

/// Those of a member list who should have a key, with the logs of their teams as they are now.
pub(super) struct Receivers<'a> {
    team: &'a TeamState,
    now: KeysNow<'a>,
    guests: BTreeMap<(AccountId, MemberId), Sealing>,
    /// The keys of the guests to which nothing is sealed any more.
    outdated: BTreeMap<KeyId, Grantee>,
}

impl<'a> Receivers<'a> {
    /// `whom` are the names of the list who should have it, and `team` the team of the account that has the space.
    ///
    /// # Errors
    ///
    /// The log of a team cannot be read. That is never "he has no key".
    pub(super) fn of<R: RegistryRead + ?Sized>(
        whom: impl IntoIterator<Item = Grantee>,
        team: &'a TeamState,
        others: &OtherAccounts<'_, R>,
        now: LeaderTime,
    ) -> Result<Receivers<'a>, StoreError> {
        let mut receivers = Receivers {
            team,
            now: team.keys_now(now).map_err(|_| NOT_ALL_READ)?,
            guests: BTreeMap::new(),
            outdated: BTreeMap::new(),
        };
        let mut guests: BTreeMap<AccountId, BTreeSet<MemberId>> = BTreeMap::new();
        for name in whom {
            if let Grantee::External { account, member } = name {
                guests.entry(account).or_default().insert(member);
            }
        }
        for (account, members) in guests {
            receivers.add(others, account, members, now)?;
        }
        Ok(receivers)
    }

    /// The guests of one account.
    fn add<R: RegistryRead + ?Sized>(
        &mut self,
        others: &OtherAccounts<'_, R>,
        account: AccountId,
        members: BTreeSet<MemberId>,
        now: LeaderTime,
    ) -> Result<(), StoreError> {
        let theirs = match others.team(account) {
            Read::Known(team) => team,
            Read::NotThere | Read::NotKnown(_) => {
                if let Some(why) = others.failure() {
                    return Err(why);
                }
                let not_here = members
                    .into_iter()
                    .map(|member| ((account, member), Sealing::NotHere));
                self.guests.extend(not_here);
                return Ok(());
            }
        };
        let keys = theirs.keys_now(now).map_err(|_| NOT_ALL_READ)?;
        for member in members {
            let guest = Grantee::External { account, member };
            let sealing = sealing(&theirs, &keys, SealsTo::Member(member));
            let all = theirs.keys_of(&member).iter().map(|key| id_of(&key.keys));
            let outdated = all.filter(|id| sealing != Sealing::To(*id));
            self.outdated.extend(outdated.map(|id| (id, guest)));
            self.guests.insert((account, member), sealing);
        }
        Ok(())
    }

    pub(super) fn sealing(&self, to: &Grantee) -> Sealing {
        match to {
            Grantee::Member(member) => self.own(SealsTo::Member(*member)),
            Grantee::Group(group) => self.own(SealsTo::Group(*group)),
            Grantee::External { account, member } => {
                let guest = self.guests.get(&(*account, *member)).copied();
                // Whoever is not among `whom` gets no key.
                guest.unwrap_or(Sealing::Nobody { last: None })
            }
            Grantee::Capability(_) => Sealing::InTheLink,
        }
    }

    fn own(&self, whom: SealsTo) -> Sealing {
        sealing(self.team, &self.now, whom)
    }

    /// The guest who had this key once, and to whom nothing is sealed under it any more.
    pub(super) fn had(&self, key: &KeyId) -> Option<Grantee> {
        self.outdated.get(key).copied()
    }
}

fn sealing(team: &TeamState, now: &KeysNow<'_>, whom: SealsTo) -> Sealing {
    let last = || last_public_key(team, whom);
    match now.of(whom) {
        NewestKey::Good { id } => Sealing::To(id),
        NewestKey::Due => Sealing::Due { last: last() },
        NewestKey::NoneYet | NewestKey::Nobody => Sealing::Nobody { last: last() },
    }
}

/// The last public key that the log of a team names for somebody, also when nothing may be sealed to it any more.
pub(super) fn last_public_key(team: &TeamState, of: SealsTo) -> Option<KeyId> {
    match of {
        SealsTo::Member(member) => team.member(&member)?.keys.as_ref().map(id_of),
        SealsTo::Group(group) => {
            let newest = team.head()?.seq;
            let key = team.group_key_at(&group, newest).ok()??;
            let public = &key.key.public;
            Some(KeyId::of_sealing(public.suite(), public.keys()))
        }
    }
}

#[cfg(test)]
#[path = "receivers_test.rs"]
mod tests;
