//! What the rules of a space ask about the team, answered from the log that this device has read.

use azlin_keys::{DirectoryError, StrongKey};
use azlin_known::{Read, Why};
use azlin_policy::Policy;
use azlin_regbase::{Fits, PasskeyProof, Place};
use azlin_seams::{
    AccountId, ChainSeq, DeviceDirectory, DeviceId, GroupId, Hash48, MemberId, MemberKind, Stamp,
    VerifyAt, VerifyKey,
};
use azlin_spaces::{
    guest_let_in, AccountView, Actor, GuestSays, HistoryDays, LetIn, PersonSays, SignerFacts,
    SignerThen, SpaceKind, SpaceOp, StampsBy, Standing, TakenOut,
};
use azlin_teamlog::{Device, DeviceState, TeamState, Then};

use super::team::TeamLog;

/// The team for one entry of a member list: as it was when the servers took the entry.
///
/// ## What is taken on trust of a guest
///
/// An order lets Carol in, who has an account of her own. This device may not read the log of her company, so it goes by
/// what the order says of her: a manager has signed it, and the servers have compared it with that log. It gives her
/// nothing yet. Before a file of hers counts, and before she gets a key, her device and she herself have to be shown with
/// the signed entries of her company, and those lead back to the first entry that the order names
/// (`Writers::with_others`). So whoever has the servers and lets somebody stay in the list who has left his company gets no
/// file in by it.
///
/// Asking at once instead would let one guest stop everybody: when his company answers no more, nobody could read the list
/// behind the entry that let him in.
pub(super) struct View<'a> {
    log: &'a TeamLog,
    team: &'a TeamState,
    then: Then<'a>,
    policy: Policy,
    time: Stamp,
    /// The guest whom the order lets in that is judged.
    guest: Option<LetIn>,
}

impl<'a> View<'a> {
    /// `team` is the team at `time`, out of [`TeamLog::walk`]. `None`: it had no entry yet.
    pub(super) fn new(
        log: &'a TeamLog,
        team: &'a TeamState,
        signer: &DeviceId,
        time: Stamp,
    ) -> Option<View<'a>> {
        let mut view = View::of_nobody(log, team, time)?;
        // The strictest rules of the account and of all groups in which the signer was. Example: the company allows
        // guests and the group "legal" does not. Somebody of "legal" lets no guest in, whatever other groups he is in.
        if let Some(device) = team.device(signer) {
            view.policy = view.then.policy_for(&device.member, time);
        }
        Some(view)
    }

    /// The same when no entry is asked about, but the end of a wait.
    pub(super) fn of_nobody(
        log: &'a TeamLog,
        team: &'a TeamState,
        time: Stamp,
    ) -> Option<View<'a>> {
        Some(View {
            log,
            team,
            then: team.at_place(team.head()?.seq).ok()?,
            policy: team.policy().clone(),
            time,
            guest: None,
        })
    }

    /// The same for an entry with this order.
    pub(super) fn judging(self, op: &SpaceOp) -> View<'a> {
        View {
            guest: guest_let_in(op),
            ..self
        }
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

    /// People, no apps, who were owner or admin at the time of the entry.
    fn admins(&self) -> Read<usize> {
        Read::Known(self.then.admins(self.time))
    }

    fn stamps_by(&self) -> StampsBy {
        StampsBy::Leader
    }

    fn fits(&self, of: AccountId, place: &Place) -> Fits {
        if self.same_account(of) {
            place.fits(self.log)
        } else {
            // See above: a guest is looked up when he writes.
            Fits::Same
        }
    }

    fn taken_out_after(&self, of: AccountId, place: ChainSeq) -> Read<Vec<TakenOut>> {
        if !self.same_account(of) {
            return Read::Known(Vec::new());
        }
        let losses = self.then.taken_out_after(place);
        let here = self.team.account();
        Read::Known(losses.map(|loss| TakenOut::new(loss, of, here)).collect())
    }

    /// Asked for a place that a restore took away.
    fn last_common(&self, of: AccountId, place: &Place) -> Read<ChainSeq> {
        if self.same_account(of) {
            self.log.last_common(place)
        } else {
            Read::NotKnown(Why::NoAnswer)
        }
    }

    fn taken_out_until(&self, place: ChainSeq, time: Stamp) -> Read<Vec<TakenOut>> {
        let here = self.team.account();
        let losses = self.team.taken_out_until(place, time);
        let losses = losses.iter().map(|loss| TakenOut::new(loss, here, here));
        Read::Known(losses.collect())
    }

    /// `time` lies before the entry that is checked, or it is now. So the entries from before it are all here.
    fn signer_at(&self, device: DeviceId, time: Stamp) -> Read<SignerThen> {
        let Some(place) = self.team.last_place_before(time) else {
            return Read::NotThere;
        };
        let Ok(then) = self.team.at_place(place) else {
            return Read::NotKnown(Why::NoAnswer);
        };
        let Some(stood) = then.device(&device) else {
            return Read::NotThere;
        };
        let whose = stood.member;
        let (Some(member), Some(row)) = (then.member_at(&whose, time), self.team.member(&whose))
        else {
            return Read::NotThere;
        };
        Read::Known(SignerThen {
            facts: SignerFacts {
                device,
                member: whose,
                account: self.team.account(),
                member_kind: row.kind,
                device_active: stood.state.is_active_at(time),
                member_active: then.is_active(&whose, time),
                account_role: member.role,
            },
            groups: then.groups_of(&whose, time),
            external_sharing: then.policy_for(&whose, time).external_sharing,
        })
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

    /// The account has no rule for it, and the servers say the same. So the first number that a space gets needs a
    /// passkey, and counts two days later.
    fn history_days(&self) -> Read<HistoryDays> {
        Read::NotThere
    }

    fn guest(&self, account: AccountId, member: MemberId) -> Read<GuestSays> {
        let who = Actor { account, member };
        match &self.guest {
            Some(guest) if guest.who == who => Read::Known(GuestSays {
                first_entry: guest.first_entry,
                standing: Standing::Active,
            }),
            Some(_) | None => Read::NotKnown(Why::NoAnswer),
        }
    }

    /// The passkeys of a guest stand in the log of his own company. The servers take no order of his that needs one either.
    fn person_says(&self, who: &Actor, entry: &Hash48, passkeys: &[PasskeyProof]) -> PersonSays {
        if !self.same_account(who.account) {
            return PersonSays::NotKnown;
        }
        self.log
            .person_says(self.team, &who.member, entry, passkeys)
    }
}
