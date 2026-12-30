//! The team as the rules of a space ask about it, read from the log of the team.
//!
//! [`Account`] answers for one entry: the team at its newest place, the policy of whoever signed, and the time that the leader wrote. It
//! keeps nothing for the next entry, because in between somebody may have left.
//!
//! The rules ask for the hash of an old entry of the team log, and for that the store has to be read in the middle of a rule. When the store
//! does not answer, the rule gets "not known" and refuses, and the failure is kept beside it ([`Account::failure`]). Whoever called the rule
//! then gives the whole step up. Otherwise a server with a bad disk would refuse an entry that all others take, and from then on it would have
//! another member list than they.

use std::cell::Cell;

use azlin_keys::{DirectoryError, StrongKey};
use azlin_known::{Read, Why};
use azlin_policy::Policy;
use azlin_regbase::{EntryRead, Fits, Kept, PasskeyProof, Place, ReadList};
use azlin_seams::{
    AccountId, ChainSeq, DeviceDirectory, DeviceId, GroupId, Hash48, MemberId, MemberKind,
    RestoreEpoch, Stamp, VerifyAt, VerifyKey,
};
use azlin_spaces::{
    AccountView, Actor, Grantee, GuestSays, HistoryDays, PersonSays, SignerFacts, SpaceKind,
    StampsBy, TakenOut,
};
use azlin_teamlog::{Device, DeviceState, TeamState, Then};

use crate::dispatch::team_log::policy_of;
use crate::entries::{EntryKey, LogOf};
use crate::error::StoreError;
use crate::store::RegistryRead;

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
    then: Then<'a>,
    /// The number of the newest entry of the team log.
    newest: ChainSeq,
    policy: Policy,
    root: RootSpace,
    now: Stamp,
    rows: &'a R,
    failed: Cell<Option<StoreError>>,
}

impl<'a, R: RegistryRead + ?Sized> Account<'a, R> {
    /// # Errors
    ///
    /// The log is empty.
    pub fn new(
        rows: &'a R,
        team: &'a TeamState,
        signer: &DeviceId,
        root: RootSpace,
        now: Stamp,
    ) -> Result<Account<'a, R>, NoTeam> {
        let newest = team.head().ok_or(NoTeam)?.seq;
        let policy = match team.device(signer) {
            Some(device) => policy_of(team, &device.member, now),
            // Nobody knows the signer, so the entry is refused before a rule asks for his policy.
            None => team.policy().clone(),
        };
        Ok(Account {
            team,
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
        self.failed.get()
    }

    /// Whether a new key of the space goes to him. Somebody who left the team keeps his row in the list of the space until a manager takes it
    /// out, and gets no key any more. The same goes for a group that is gone.
    pub(super) fn gets_keys(&self, to: &Grantee) -> bool {
        match to {
            Grantee::Member(member) => self.is_member(*member),
            Grantee::Group(group) => self.has_group(*group),
            // This log does not know them. So nobody leaves them out here without a word.
            Grantee::External { .. } | Grantee::Capability(_) => true,
        }
    }

    fn found(&self, device: &DeviceId) -> Result<&'a Device, DirectoryError> {
        self.team.device(device).ok_or(DirectoryError::Unknown)
    }

    fn key_at(&self, device: &DeviceId, at: VerifyAt) -> Result<&'a Device, DirectoryError> {
        let time = match at {
            VerifyAt::Now => self.now,
            VerifyAt::Time(time) => time,
            // It does not say of which log.
            VerifyAt::ChainSeq(_) => return Err(DirectoryError::Unavailable),
        };
        let device = self.found(device)?;
        match device.state {
            DeviceState::Active => Ok(device),
            DeviceState::Pending { hold_until } if hold_until <= time => Ok(device),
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

    /// The rows do not say how much of the log a restore kept.
    fn kept_since(&self, _: RestoreEpoch) -> Kept {
        Kept::NotKnown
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
            // The log of another account is not at hand here.
            Fits::NotReadYet
        }
    }

    fn taken_out_after(&self, of: AccountId, place: ChainSeq) -> Read<Vec<TakenOut>> {
        if !self.same_account(of) {
            return Read::NotKnown(Why::NoAnswer);
        }
        let losses = self.then.taken_out_after(place);
        Read::Known(losses.map(|loss| TakenOut::new(loss, of, of)).collect())
    }

    fn member_kind(&self, member: MemberId) -> Read<MemberKind> {
        match self.team.member(&member) {
            Some(member) => Read::Known(member.kind),
            None => Read::NotThere,
        }
    }

    /// The team log does not say it yet. No rule asks before an entry can wait, and then "not known" lets nobody take out a manager.
    fn in_group_since(&self, _: MemberId, _: GroupId) -> Read<Stamp> {
        Read::NotKnown(Why::NoAnswer)
    }

    /// The policy has no field for it.
    fn history_days(&self) -> Read<HistoryDays> {
        Read::NotKnown(Why::NoAnswer)
    }

    /// The log of another account is not at hand here.
    fn guest(&self, _: AccountId, _: MemberId) -> Read<GuestSays> {
        Read::NotKnown(Why::NoAnswer)
    }

    /// Somebody without a passkey is told to set one up. The answer of a passkey is not looked at here yet, so an entry that needs one is
    /// refused.
    fn person_says(&self, who: &Actor, _: &Hash48, _: &[PasskeyProof]) -> PersonSays {
        if !self.same_account(who.account) {
            return PersonSays::NotKnown;
        }
        match self.team.member(&who.member) {
            Some(member) if member.passkeys.is_empty() => PersonSays::HasNone,
            Some(_) | None => PersonSays::NotKnown,
        }
    }
}

#[cfg(test)]
#[path = "account_test.rs"]
mod tests;
