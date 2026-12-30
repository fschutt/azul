//! What the rules of a space ask about the team, answered from the log that this device has read.

use azlin_keys::{DirectoryError, StrongKey};
use azlin_known::{Read, Why};
use azlin_policy::{clamp, Policy};
use azlin_regbase::{Fits, PasskeyProof, Place};
use azlin_seams::{
    AccountId, ChainSeq, DeviceDirectory, DeviceId, GroupId, Hash48, MemberId, MemberKind, Stamp,
    VerifyAt, VerifyKey,
};
use azlin_spaces::{
    AccountView, Actor, GuestSays, HistoryDays, PersonSays, SignerFacts, SpaceKind, StampsBy,
    TakenOut,
};
use azlin_teamlog::{Device, DeviceState, TeamState, Then};

use super::team::TeamLog;

/// The team for one entry of a member list: as it was when the servers took the entry.
pub(super) struct View<'a> {
    log: &'a TeamLog,
    team: &'a TeamState,
    then: Then<'a>,
    policy: Policy,
    time: Stamp,
}

impl<'a> View<'a> {
    /// `team` is the team at `time`, out of [`TeamLog::walk`]. `None`: it had no entry yet.
    pub(super) fn new(
        log: &'a TeamLog,
        team: &'a TeamState,
        signer: &DeviceId,
        time: Stamp,
    ) -> Option<View<'a>> {
        Some(View {
            log,
            team,
            then: team.at_place(team.head()?.seq).ok()?,
            policy: policy_for(team, signer, time),
            time,
        })
    }

    fn device_at(&self, device: &DeviceId, at: VerifyAt) -> Result<&'a Device, DirectoryError> {
        let time = match at {
            VerifyAt::Now => self.time,
            VerifyAt::Time(time) => time,
            // It does not say of which list.
            VerifyAt::ChainSeq(_) => return Err(DirectoryError::Unavailable),
        };
        let device = self.team.device(device).ok_or(DirectoryError::Unknown)?;
        match device.state {
            DeviceState::Active => Ok(device),
            DeviceState::Pending { hold_until } if hold_until <= time => Ok(device),
            DeviceState::Pending { .. } => Err(DirectoryError::NotYetActive),
            DeviceState::Revoked => Err(DirectoryError::Revoked),
        }
    }
}

/// The strictest rules of the account and of all groups in which the signer was. Example: the company allows guests and
/// the group "legal" does not. Somebody of "legal" lets no guest in, whatever other groups he is in.
fn policy_for(team: &TeamState, signer: &DeviceId, time: Stamp) -> Policy {
    let groups = team
        .device(signer)
        .map(|device| team.effective_groups(&device.member, time));
    groups
        .into_iter()
        .flatten()
        .filter_map(|group| team.effective_policy_of(&group))
        .fold(team.policy().clone(), |strictest, of_group| {
            clamp(&strictest, &of_group)
        })
}

impl DeviceDirectory for View<'_> {
    /// The first half of the bundle alone. No entry counts by it: a device signs with the whole bundle.
    fn verify_key(&self, device: &DeviceId, at: VerifyAt) -> Result<VerifyKey, DirectoryError> {
        let keys = self.device_at(device, at)?.keys.signer().keys();
        let classic = keys
            .first_chunk::<32>()
            .ok_or(DirectoryError::Unavailable)?;
        Ok(VerifyKey::from_bytes(*classic))
    }

    fn strong_key(&self, device: &DeviceId, at: VerifyAt) -> Result<StrongKey, DirectoryError> {
        let keys = self.device_at(device, at)?.keys.signer().keys();
        Ok(StrongKey::Bundle(keys.to_vec()))
    }
}

impl AccountView for View<'_> {
    fn policy(&self) -> &Policy {
        &self.policy
    }

    /// Everybody may share a folder and begin a conversation. The other kinds belong to the whole account, so an
    /// administrator makes them. The servers have the same table.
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
        self.then.is_active(&member, self.time)
    }

    fn has_group(&self, group: GroupId) -> bool {
        self.then.has_group(&group)
    }

    fn groups_of(&self, member: MemberId) -> Vec<GroupId> {
        self.then.groups_of(&member, self.time)
    }

    fn same_account(&self, account: AccountId) -> bool {
        account == self.team.account()
    }

    /// The servers let nobody make a second one. Whoever reads the list of one space does not know the others, and a
    /// second root space would give nobody a right.
    fn has_root_space(&self) -> bool {
        false
    }

    fn signer_facts(&self, device: DeviceId) -> Option<SignerFacts> {
        let found = self.team.device(&device)?;
        let member = self.team.member(&found.member)?;
        Some(SignerFacts {
            device,
            member: member.id,
            account: self.team.account(),
            member_kind: member.kind,
            device_active: found.state.is_active_at(self.time),
            member_active: self.is_member(member.id),
            account_role: member.role,
        })
    }

    fn stamps_by(&self) -> StampsBy {
        StampsBy::Leader
    }

    fn fits(&self, of: AccountId, place: &Place) -> Fits {
        if self.same_account(of) {
            place.fits(self.log)
        } else {
            // The log of a guest's company is not here.
            Fits::NotReadYet
        }
    }

    fn taken_out_after(&self, of: AccountId, place: ChainSeq) -> Read<Vec<TakenOut>> {
        if !self.same_account(of) {
            return Read::NotKnown(Why::NoAnswer);
        }
        let losses = self.then.taken_out_after(place);
        let here = self.team.account();
        Read::Known(losses.map(|loss| TakenOut::new(loss, of, here)).collect())
    }

    fn member_kind(&self, member: MemberId) -> Read<MemberKind> {
        match self.team.member(&member) {
            Some(member) => Read::Known(member.kind),
            None => Read::NotThere,
        }
    }

    /// Goes back from entry to entry until the member was not in the group.
    fn in_group_since(&self, member: MemberId, group: GroupId) -> Read<Stamp> {
        let is_in = |then: &Then<'_>| then.groups_of(&member, self.time).contains(&group);
        if !is_in(&self.then) {
            return Read::NotThere;
        }
        let mut since = self.then;
        while let Some(before) = since.place().get().checked_sub(1) {
            match self.team.at_place(ChainSeq::new(before)) {
                Ok(then) if is_in(&then) => since = then,
                Ok(_) => break,
                Err(_not_read_so_far) => return Read::NotKnown(Why::NoAnswer),
            }
        }
        Read::Known(since.stamp())
    }

    /// The rules of an account do not say it, and the start value stands in the servers.
    fn history_days(&self) -> Read<HistoryDays> {
        Read::NotKnown(Why::NoAnswer)
    }

    fn guest(&self, _account: AccountId, _member: MemberId) -> Read<GuestSays> {
        Read::NotKnown(Why::NoAnswer)
    }

    fn person_says(&self, who: &Actor, entry: &Hash48, passkeys: &[PasskeyProof]) -> PersonSays {
        if !self.same_account(who.account) {
            return PersonSays::NotKnown;
        }
        self.log
            .person_says(self.team, &who.member, entry, passkeys)
    }
}
