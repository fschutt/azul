//! The team as the rules of a space ask about it, read from the log of the team.
//!
//! [`Account`] answers for one entry: the team at its newest place, the policy of whoever signed, and the time that the
//! leader wrote. It keeps nothing for the next entry, because in between somebody may have left.

use azlin_keys::{DirectoryError, StrongKey};
use azlin_policy::{clamp, Policy};
use azlin_seams::{
    AccountId, AccountKind, ChainSeq, DeviceDirectory, DeviceId, GroupId, MemberId, Stamp,
    VerifyAt, VerifyKey,
};
use azlin_spaces::{AccountView, Grantee, SignerFacts, SpaceKind, TakenOut};
use azlin_teamlog::{Device, DeviceState, TeamState, Then};

use super::{Asker, With};

/// Whether the account has its root space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RootSpace {
    NotYet,
    There,
}

/// The log of the team has no entry here. Every account has one, so this server has not read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the log of the team is not read here")]
pub struct NoTeam;

/// The team at its newest place, for one entry.
pub struct Account<'a> {
    team: &'a TeamState,
    then: Then<'a>,
    policy: Policy,
    root: RootSpace,
    now: Stamp,
}

impl<'a> Account<'a> {
    /// # Errors
    ///
    /// The log is empty.
    pub fn new(
        team: &'a TeamState,
        signer: &DeviceId,
        root: RootSpace,
        now: Stamp,
    ) -> Result<Account<'a>, NoTeam> {
        let head = team.head().ok_or(NoTeam)?;
        Ok(Account {
            team,
            then: team.at_place(head.seq).map_err(|_| NoTeam)?,
            policy: policy_for(team, signer, now),
            root,
            now,
        })
    }

    /// Whether a new key of the space goes to him. Somebody who left the team keeps his row in the list of the space
    /// until a manager takes it out, and gets no key any more. The same goes for a group that is gone.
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

/// The strictest policy of the account and of all groups in which the signer is. Example: the account allows guests and
/// the group "legal" does not. Somebody of "legal" lets no guest in, whatever other groups he is in.
fn policy_for(team: &TeamState, signer: &DeviceId, now: Stamp) -> Policy {
    let member = team.device(signer).map(|device| device.member);
    let groups = member.map(|member| team.effective_groups(&member, now));
    let of_groups = groups.into_iter().flatten();
    of_groups
        .filter_map(|group| team.effective_policy_of(&group))
        .fold(team.policy().clone(), |strictest, of_group| {
            clamp(&strictest, &of_group)
        })
}

impl DeviceDirectory for Account<'_> {
    fn verify_key(&self, device: &DeviceId, at: VerifyAt) -> Result<VerifyKey, DirectoryError> {
        let device = self.key_at(device, at)?;
        Ok(VerifyKey::from_bytes(device.keys.sign))
    }

    fn strong_key(&self, device: &DeviceId, at: VerifyAt) -> Result<StrongKey, DirectoryError> {
        let device = self.key_at(device, at)?;
        Ok(match &device.keys.strong {
            Some(bundle) => StrongKey::Bundle(bundle.clone()),
            None => StrongKey::OnlyClassic,
        })
    }
}

impl AccountView for Account<'_> {
    fn policy(&self) -> &Policy {
        &self.policy
    }

    fn kind(&self) -> AccountKind {
        self.team.kind()
    }

    /// Everybody may share a folder and begin a conversation. The other kinds belong to the whole account, so an
    /// administrator makes them. The policy has no field for this.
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

    fn team_log(&self) -> ChainSeq {
        self.then.place()
    }

    fn taken_out_after(&self, place: ChainSeq) -> Vec<TakenOut> {
        let losses = self.then.taken_out_after(place);
        losses.map(TakenOut::from).collect()
    }
}

/// Whether the person and the device that ask are in the team now. A credential counts for hours, and a removal at once.
pub(super) fn is_there(by: &Asker, team: &TeamState, now: Stamp) -> bool {
    let Some(head) = team.head() else {
        return false;
    };
    let is_member = match team.at_place(head.seq) {
        Ok(then) => then.is_active(&by.member, now),
        Err(_) => false,
    };
    let device_counts = match by.with {
        With::Device(device) => {
            let is_his = team
                .device(&device)
                .is_some_and(|it| it.member == by.member);
            is_his && team.device_is_active_at(&device, now)
        }
        With::App => true,
    };
    by.account == team.account() && is_member && device_counts
}

#[cfg(test)]
#[path = "account_test.rs"]
mod tests;
