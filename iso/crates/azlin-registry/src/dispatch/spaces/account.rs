//! The team as the rules of a space ask about it, read from the log of the team.
//!
//! [`Account`] answers for one entry: the team at its newest place, the policy of whoever signed, and the time that the leader wrote. It
//! keeps nothing for the next entry, because in between somebody may have left. What it is asked about a guest it reads in the log of his own company
//! ([`OtherAccounts`]).
//!
//! The rules ask for the hash of an old entry of the team log, and for that the store has to be read in the middle of a rule. When the store
//! does not answer, the rule gets "not known" and refuses, and the failure is kept beside it ([`Account::failure`]). Whoever called the rule
//! then gives the whole step up. Otherwise a server with a bad disk would refuse an entry that all others take, and from then on it would have
//! another member list than they.

use std::cell::Cell;
use std::collections::BTreeSet;

use azlin_keys::{DirectoryError, Span, StrongKey};
use azlin_known::{Read, Why};
use azlin_policy::Policy;
use azlin_regbase::{EntryRead, Fits, Kept, PasskeyProof, Place, ReadList};
use azlin_seams::{
    AccountId, ChainSeq, DeviceDirectory, DeviceId, GroupId, Hash48, MemberId, MemberKind,
    RestoreEpoch, Stamp, VerifyAt, VerifyKey,
};
use azlin_spaces::{
    AccountView, Actor, GuestSays, HistoryDays, PersonSays, SignerFacts, SignerThen, SpaceKind,
    StampsBy, TakenOut,
};
use azlin_teamlog::{Device, DeviceState, PasskeyParty, TeamState, Then};

use crate::dispatch::guests::OtherAccounts;
use crate::dispatch::Checks;
use crate::entries::{EntryKey, LogOf};
use crate::error::StoreError;
use crate::restore::history::kept_since;
use crate::store::RegistryRead;

/// Longer than any time in a group for which a rule of the member lists asks. The longest is seven days: so long somebody manages a space before he
/// takes out a manager who was there before him.
const LONG_AGO: Span = Span::days(30);

/// Whether the account has its root space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootSpace {
    NotYet,
    There,
}

/// The log of the team has no entry. Every account has one, so nobody has opened this one yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the log of the team has no entry")]
pub struct NoTeam;

/// The team at its newest place, for one entry.
pub struct Account<'a, R: ?Sized> {
    team: &'a TeamState,
    /// For whom the passkeys of our people are made.
    passkeys: &'a PasskeyParty,
    then: Then<'a>,
    /// The number of the newest entry of the team log.
    newest: ChainSeq,
    policy: Policy,
    root: RootSpace,
    now: Stamp,
    rows: &'a R,
    others: OtherAccounts<'a, R>,
    failed: Cell<Option<StoreError>>,
}

impl<'a, R: RegistryRead + ?Sized> Account<'a, R> {
    /// `policy` are the rules that hold for whoever signed the entry.
    ///
    /// # Errors
    ///
    /// The log is empty.
    pub fn new(
        rows: &'a R,
        checks: &Checks<'a>,
        team: &'a TeamState,
        policy: Policy,
        root: RootSpace,
        now: Stamp,
    ) -> Result<Account<'a, R>, NoTeam> {
        let newest = team.head().ok_or(NoTeam)?.seq;
        Ok(Account {
            team,
            passkeys: checks.passkeys,
            others: OtherAccounts::new(rows, checks.teams, team.account(), now),
            then: team.at_place(newest).map_err(|_| NoTeam)?,
            newest,
            policy,
            root,
            now,
            rows,
            failed: Cell::new(None),
        })
    }

    /// The failure of the store behind an answer "not known", if there was one.
    pub fn failure(&self) -> Option<StoreError> {
        self.failed.get().or_else(|| self.others.failure())
    }

    /// The accounts of the guests.
    pub const fn others(&self) -> &OtherAccounts<'a, R> {
        &self.others
    }

    fn is_long_ago(&self, then: Stamp) -> bool {
        let since = self.now.elapsed_since(then);
        since.is_some_and(|since| since >= LONG_AGO)
    }

    fn found(&self, device: &DeviceId) -> Result<&'a Device, DirectoryError> {
        self.team.device(device).ok_or(DirectoryError::Unknown)
    }

    fn key_at(&self, device: &DeviceId, at: VerifyAt) -> Result<&'a Device, DirectoryError> {
        match at {
            VerifyAt::Now => {}
            VerifyAt::Time(time) if time == self.now => {}
            // This is the team at one time. A place does not say of which log it is.
            VerifyAt::Time(_) | VerifyAt::ChainSeq(_) => return Err(DirectoryError::Unavailable),
        }
        let device = self.found(device)?;
        match device.state {
            DeviceState::Active => Ok(device),
            DeviceState::Pending { hold_until } if hold_until <= self.now => Ok(device),
            DeviceState::Pending { .. } => Err(DirectoryError::NotYetActive),
            DeviceState::Revoked => Err(DirectoryError::Revoked),
        }
    }
}

impl<R: RegistryRead + ?Sized> DeviceDirectory for Account<'_, R> {
    /// The Ed25519 part of the keys, the first 32 bytes. Nobody checks an entry with this part alone: [`DeviceDirectory::strong_key`] always
    /// has the whole of them.
    fn verify_key(&self, device: &DeviceId, at: VerifyAt) -> Result<VerifyKey, DirectoryError> {
        let keys = self.key_at(device, at)?.keys.signer().keys();
        let first = keys.first_chunk::<32>();
        first
            .map(|key| VerifyKey::from_bytes(*key))
            .ok_or(DirectoryError::Unavailable)
    }

    fn strong_key(&self, device: &DeviceId, at: VerifyAt) -> Result<StrongKey, DirectoryError> {
        let device = self.key_at(device, at)?;
        Ok(StrongKey::Bundle(device.keys.signer().keys().to_vec()))
    }
}

/// The log of the team as far as this server has it.
impl<R: RegistryRead + ?Sized> ReadList for Account<'_, R> {
    fn restores(&self) -> RestoreEpoch {
        self.team.tip().epoch()
    }

    fn entry(&self, seq: ChainSeq) -> EntryRead {
        if seq > self.newest {
            return EntryRead::NotReadYet;
        }
        let key = EntryKey {
            log: LogOf::Team,
            seq,
        };
        match self.rows.log_entry(&self.team.account(), &key) {
            Ok(Some(row)) => EntryRead::Hash(row.hash),
            // The log has no gaps, so a missing row is a damaged store and not a short log.
            Ok(None) => {
                let gap = StoreError::Corrupt("a team log with a gap");
                self.failed.set(Some(gap));
                EntryRead::NotKnown
            }
            Err(why) => {
                self.failed.set(Some(why));
                EntryRead::NotKnown
            }
        }
    }

    fn kept_since(&self, restores: RestoreEpoch) -> Kept {
        match kept_since(self.rows, self.team, restores) {
            Ok(kept) => kept,
            Err(why) => {
                self.failed.set(Some(why));
                Kept::NotKnown
            }
        }
    }
}

impl<R: RegistryRead + ?Sized> AccountView for Account<'_, R> {
    fn policy(&self) -> &Policy {
        &self.policy
    }

    /// Everybody may share a folder and begin a conversation. The other kinds belong to the whole account, so an administrator makes them. The
    /// policy has no field for this.
    fn members_may_create(&self, kind: SpaceKind) -> bool {
        match kind {
            SpaceKind::Shared | SpaceKind::Conversation => true,
            SpaceKind::Root
            | SpaceKind::Team
            | SpaceKind::PrivateMember
            | SpaceKind::Inbox
            | SpaceKind::SystemAudit => false,
        }
    }

    fn is_member(&self, member: MemberId) -> bool {
        self.then.is_active(&member, self.now)
    }

    fn has_group(&self, group: GroupId) -> bool {
        self.then.has_group(&group)
    }

    fn groups_of(&self, member: MemberId) -> Vec<GroupId> {
        self.then.groups_of(&member, self.now)
    }

    fn same_account(&self, account: AccountId) -> bool {
        account == self.team.account()
    }

    fn has_root_space(&self) -> bool {
        match self.root {
            RootSpace::There => true,
            RootSpace::NotYet => false,
        }
    }

    fn signer_facts(&self, device: DeviceId) -> Option<SignerFacts> {
        let found = self.team.device(&device)?;
        let member = self.team.member(&found.member)?;
        Some(SignerFacts {
            device,
            member: member.id,
            account: self.team.account(),
            member_kind: member.kind,
            device_active: found.state.is_active_at(self.now),
            member_active: self.is_member(member.id),
            account_role: member.role,
        })
    }

    /// The time of an entry is the one that the leader of the group wrote.
    fn stamps_by(&self) -> StampsBy {
        StampsBy::Leader
    }

    fn fits(&self, of: AccountId, place: &Place) -> Fits {
        if self.same_account(of) {
            place.fits(self)
        } else {
            self.others.fits(of, place)
        }
    }

    /// The signed records of the restores say how much of the log was kept. The log of another account is not at hand here.
    fn last_common(&self, of: AccountId, place: &Place) -> Read<ChainSeq> {
        if !self.same_account(of) {
            return Read::NotKnown(Why::NoAnswer);
        }
        match self.kept_since(place.restores) {
            Kept::UpTo(last) => Read::Known(last.min(place.seq)),
            Kept::Nothing => Read::NotThere,
            Kept::NotKnown => Read::NotKnown(Why::NoAnswer),
        }
    }

    fn taken_out_until(&self, place: ChainSeq, time: Stamp) -> Read<Vec<TakenOut>> {
        let here = self.team.account();
        let losses = self.team.taken_out_until(place, time);
        let losses = losses.iter().map(|loss| TakenOut::new(loss, here, here));
        Read::Known(losses.collect())
    }

    fn signer_at(&self, device: DeviceId, time: Stamp) -> Read<SignerThen> {
        let Some(place) = self.team.last_place_before(time) else {
            return Read::NotThere;
        };
        let Ok(then) = self.team.at_place(place) else {
            return Read::NotKnown(Why::NoAnswer);
        };
        let Some(found) = then.device(&device) else {
            return Read::NotThere;
        };
        let id = found.member;
        let (Some(member), Some(now)) = (then.member_at(&id, time), self.team.member(&id)) else {
            return Read::NotThere;
        };
        Read::Known(SignerThen {
            facts: SignerFacts {
                device,
                member: id,
                account: self.team.account(),
                member_kind: now.kind,
                device_active: found.state.is_active_at(time),
                member_active: then.is_active(&id, time),
                account_role: member.role,
            },
            groups: then.groups_of(&id, time),
            external_sharing: then.policy_for(&id, time).external_sharing,
        })
    }

    fn taken_out_after(&self, of: AccountId, place: ChainSeq) -> Read<Vec<TakenOut>> {
        if !self.same_account(of) {
            return self.others.taken_out_after(of, place);
        }
        let losses = self.then.taken_out_after(place);
        Read::Known(losses.map(|loss| TakenOut::new(loss, of, of)).collect())
    }

    fn admins(&self) -> Read<usize> {
        Read::Known(self.then.admins(self.now))
    }

    fn member_kind(&self, member: MemberId) -> Read<MemberKind> {
        match self.team.member(&member) {
            Some(member) => Read::Known(member.kind),
            None => Read::NotThere,
        }
    }

    /// Goes back over the places at which something about him or about the groups changed, until one before which he was not in the group, or to one
    /// that is old enough for every rule: then this is the answer, and he may have been in it longer. The log can have 50,000 entries, and between
    /// two of these places nothing changes.
    fn in_group_since(&self, member: MemberId, group: GroupId) -> Read<Stamp> {
        let is_in = |then: &Then<'_>| then.groups_of(&member, self.now).contains(&group);
        if !is_in(&self.then) {
            return Read::NotThere;
        }
        let of_him = self.team.places_of_member(&member);
        let mut places: BTreeSet<ChainSeq> = of_him.map(|(place, _)| place).collect();
        for any in self.team.groups().iter() {
            places.extend(self.team.places_of_group(&any.id));
            places.extend(self.team.places_in_group(&member, &any.id));
        }
        for place in places.into_iter().rev() {
            let before = place.get().checked_sub(1).map(ChainSeq::new);
            let was_in = match before.map(|before| self.team.at_place(before)) {
                Some(Ok(then)) => {
                    let was_in = is_in(&then);
                    // Whoever asks wants to know whether it is seven days. Which year it was changes nothing.
                    if was_in && self.is_long_ago(then.stamp()) {
                        return Read::Known(then.stamp());
                    }
                    was_in
                }
                Some(Err(_)) => return Read::NotKnown(Why::NoAnswer),
                // It is the first entry of the log.
                None => false,
            };
            if !was_in {
                return match self.team.at_place(place) {
                    Ok(then) => Read::Known(then.stamp()),
                    Err(_) => Read::NotKnown(Why::NoAnswer),
                };
            }
        }
        Read::NotKnown(Why::NoAnswer)
    }

    /// The account has no rule for it. So the first number that a space gets needs a passkey, and counts two days later.
    fn history_days(&self) -> Read<HistoryDays> {
        Read::NotThere
    }

    fn guest(&self, account: AccountId, member: MemberId) -> Read<GuestSays> {
        self.others.guest(account, member)
    }

    fn person_says(&self, who: &Actor, entry: &Hash48, passkeys: &[PasskeyProof]) -> PersonSays {
        if !self.same_account(who.account) {
            return PersonSays::NotKnown;
        }
        let Some(member) = self.team.member(&who.member) else {
            return PersonSays::NotKnown;
        };
        if member.passkeys.is_empty() {
            return PersonSays::HasNone;
        }
        let said_yes = passkeys.iter().any(|answer| {
            let key = member.passkeys.get(&answer.passkey);
            key.is_some_and(|key| {
                let said = key.said_yes(answer, entry.as_bytes(), self.passkeys);
                said.is_ok()
            })
        });
        if said_yes {
            PersonSays::Yes
        } else {
            PersonSays::No
        }
    }
}

#[cfg(test)]
#[path = "account_test.rs"]
mod tests;
