//! What the server looks at to which somebody sends a change, before the group hears of it:
//!
//! - the signatures of the wrapped keys. A change has up to 1,000 of them, and that takes about half a second. In the order itself every
//!   server of the group would do it, and nobody else could write meanwhile;
//! - whether a new account may be opened. Whoever opens one has no credential yet, so without this anybody could fill the log of the group.
//!   And the secret of an invitation stands in the order, so one that opens nothing should not get there. Example: Anna's app has a fault
//!   and signs with the wrong key. Then nobody else has seen her secret, and she can try again;
//! - which version of the program somebody asks for who shuts out older ones. An entry does not say which program has signed it;
//! - whether the change is the next one in the log. Whoever opens an account, or comes with an invitation, needs no credential, and he can
//!   send a second time what he has sent. Only what can count goes to the group.
//!
//! All the rest is looked at in the order, by the newest entries, and the order looks at the new account once more.

use azlin_policy::min_client_fits;
use azlin_regbase::{AccountId, ClientVersion, DayStart, DeviceId, LeaderTime};
use azlin_seams::AccountKind;
use azlin_teamlog::{
    admit, apply, check_change, invite_hash, verify_signatures, EntryCodec, Op, PublicKeys,
    RawEntry, TeamState, TrustedKeys,
};
use azlin_wire::ids::Voucher;
use azlin_wire::verbs::{EntryAdded, WhyUnsound};

use super::new_account::{given_away, has_the_rules_of, lies_under};
use super::outside::who_seals;
use super::refused::{InvitationSays, RuleSays};
use super::state::{before_the_first, team_now, NoTeam};
use super::{place, read, AddsAs, Append, NotAdded, Sent, Stands};
use crate::account::AccountRefusal;
use crate::dispatch::spaces::sealed::{Sealer, Unsound};
use crate::dispatch::Checks;
use crate::entries::LogOf;
use crate::error::StoreError;
use crate::restore::out::needs_somebody_out;
use crate::store::RegistryRead;

/// Why a change does not go to the group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stays {
    /// It stands in the log. The answer got lost, and the device has sent it once more.
    StandsThere(EntryAdded),
    /// The group would refuse it, and this server says so at once.
    Refused(NotAdded),
    /// The signature of a wrapped key does not hold.
    Unsound(Unsound),
    /// The change shuts out the program with which somebody signs it.
    OlderThanItsRule {
        /// The version of that program. The rule can ask for this one at most.
        most: ClientVersion,
    },
    /// The device that sealed the keys stands in no entry that this server has read. Another server may know it.
    Behind,
}

impl From<NotAdded> for Stays {
    fn from(why: NotAdded) -> Stays {
        Stays::Refused(why)
    }
}

/// The device whose signatures are still to be looked at. That needs no rows any more, and nobody has to wait for it who wants to read some.
#[must_use]
pub struct Signatures(Option<Sealer>);

impl Signatures {
    /// Whether the device has signed every wrapped key of the change. It takes half a millisecond for each.
    ///
    /// # Errors
    ///
    /// The first one that it has not signed as it is.
    pub fn hold(&self, change: &Append) -> Result<(), Unsound> {
        match &self.0 {
            Some(sealer) => sealer.signed_all(change.change.keys.as_slice()),
            None => Ok(()),
        }
    }
}

/// Looks at a new account and at the version that the change asks for, and finds the keys of the device that has sealed the wrapped keys.
/// `client` is the version of the program that sends the change.
///
/// The keys of the device come out of the log. For a device that comes with the change itself they come out of its entry: the group refuses
/// an entry that brings a device with an id that is there already.
///
/// # Errors
///
/// The rows cannot be read.
///
/// Caller: the server that somebody sends `team_log_append` or `device_remove` to.
pub fn look_at(
    rows: &(impl RegistryRead + ?Sized),
    checks: &Checks<'_>,
    change: &Append,
    client: ClientVersion,
    now: LeaderTime,
) -> Result<Result<Signatures, Stays>, StoreError> {
    let sent = match read(change) {
        Ok(sent) => sent,
        Err(why) => return Ok(Err(why.into())),
    };
    let end = rows.log_end(&change.account, &LogOf::Team)?;
    match place(rows, checks, change, &sent, end.as_ref(), now)? {
        Ok(Stands::Next) => {}
        Ok(Stands::Already(added)) => return Ok(Err(Stays::StandsThere(added))),
        Err(why) => return Ok(Err(why.into())),
    }
    let entries: Vec<RawEntry> = sent.into_iter().map(|one| one.raw).collect();
    if needs_somebody_out(rows, &change.account, &entries)? {
        return Ok(Err(NotAdded::Rules(RuleSays::SignerRevoked).into()));
    }
    if let Err(why) = keeps_its_own_program(&entries, client) {
        return Ok(Err(why));
    }
    if let AddsAs::First { invitation } = &change.by {
        let nobody = before_the_first(rows, &change.account)?;
        if let Err(why) = opens(nobody, &entries, checks, now) {
            return Ok(Err(why.into()));
        }
        let storage = may_have_storage(rows, checks, &change.account, invitation.as_ref(), now)?;
        let fits = storage.and_then(|kind| match kind {
            Some(kind) => has_the_rules_of(kind, entries.iter().map(|entry| &entry.op)),
            None => Ok(()),
        });
        if let Err(why) = fits {
            return Ok(Err(why.into()));
        }
    }
    let Some(first) = change.change.keys.as_slice().first() else {
        return Ok(Ok(Signatures(None)));
    };
    let Some(device) = who_seals(&entries) else {
        return Ok(Err(Stays::Unsound(Unsound {
            epoch: first.epoch,
            why: WhyUnsound::Signer,
        })));
    };
    let sealer = match brought(&entries, &device) {
        Some(keys) => Sealer::with(device, keys),
        None => match team_now(rows, checks.teams, &change.account, now) {
            Ok(team) if team.device(&device).is_some() => Sealer::of(&team, device),
            Ok(_) | Err(NoTeam::NotBegun) => return Ok(Err(Stays::Behind)),
            Err(NoTeam::Unreadable(why)) => return Err(why),
        },
    };
    Ok(Ok(Signatures(Some(sealer))))
}

/// An admin may shut out older programs, and never his own one. With "at least version 999" nobody could work in the account any more, and
/// nobody could take that back. The version stands in no entry, so nobody but the server that he talks to can see it.
fn keeps_its_own_program(entries: &[RawEntry], client: ClientVersion) -> Result<(), Stays> {
    let asked = entries
        .iter()
        .filter_map(|entry| match entry.order_in_it().op {
            Op::Genesis { policy, .. } => Some(policy.min_client),
            Op::PolicySet { patch, .. } => patch.min_client,
            _ => None,
        });
    for asked in asked {
        min_client_fits(asked, client)
            .map_err(|above| Stays::OlderThanItsRule { most: above.signer })?;
    }
    Ok(())
}

/// Whether the change shows that whoever sent it belongs to the account.
///
/// | who sends it | what shows it |
/// |---|---|
/// | a member, or somebody who comes back | his credential, before this |
/// | whoever opens the account | the number of the account is made from the key that signs |
/// | somebody who is invited | the secret of the invitation |
///
/// Example: Bob joins, and a second before him Clara has joined. Bob's laptop hears the newest place of the log, and Alice's one signs along for
/// that place. Somebody who only knows the numbers of Alice's company and of Bob does not find out how many entries it has.
pub(super) fn belongs_to_it(
    rows: &(impl RegistryRead + ?Sized),
    checks: &Checks<'_>,
    change: &Append,
    sent: &[Sent],
    now: LeaderTime,
) -> Result<Result<(), NotAdded>, StoreError> {
    let invited = match &change.by {
        AddsAs::Member | AddsAs::Recovering => return Ok(Ok(())),
        AddsAs::First { .. } => {
            let entries: Vec<RawEntry> = sent.iter().map(|one| one.raw.clone()).collect();
            let nobody = before_the_first(rows, &change.account)?;
            return Ok(opens(nobody, &entries, checks, now));
        }
        AddsAs::Invited { member } => member,
    };
    let team = match team_now(rows, checks.teams, &change.account, now) {
        Ok(team) => team,
        Err(NoTeam::NotBegun) => return Ok(Err(NotAdded::NotBegun)),
        Err(NoTeam::Unreadable(why)) => return Err(why),
    };
    let waits_for = team.member(invited).and_then(|row| row.invite.as_ref());
    let shows_it = waits_for.is_some_and(|invite| {
        sent.iter().any(|one| match &one.raw.op {
            Op::MemberJoin { member, secret, .. } => {
                member == invited && invite_hash(secret) == invite.hash
            }
            _ => false,
        })
    });
    Ok(if shows_it {
        Ok(())
    } else {
        Err(NotAdded::Rules(RuleSays::Invitation))
    })
}

/// Whether these entries open this account: its number was made from the key that signs, and nobody of another account has a part in it.
/// `team` is the account before its first entry.
fn opens(
    mut team: TeamState,
    entries: &[RawEntry],
    checks: &Checks<'_>,
    now: LeaderTime,
) -> Result<(), NotAdded> {
    check_change(&team, entries, now)?;
    let trusted = TrustedKeys::new(Vec::new()).with_passkeys_of(checks.passkeys.clone());
    for entry in entries {
        let admitted = verify_signatures(&team, entry, checks.signatures, &trusted, &EntryCodec)
            .and_then(|proposal| admit(&team, &proposal, now))
            .map_err(|why| NotAdded::Rules(RuleSays::from(&why)))?;
        apply(&mut team, admitted);
    }
    Ok(())
}

/// Whether somebody has paid for this account, an invitation waits for whoever shows this secret, or the operator gives storage away. The answer is
/// the kind of the account. `None`: the paper of the invitation does not count, and the group says why.
fn may_have_storage(
    rows: &(impl RegistryRead + ?Sized),
    checks: &Checks<'_>,
    account: &AccountId,
    secret: Option<&Voucher>,
    now: LeaderTime,
) -> Result<Result<Option<AccountKind>, NotAdded>, StoreError> {
    if let Some(row) = rows.account(account)? {
        return Ok(Ok(Some(row.kind)));
    }
    let Some(secret) = secret else {
        return Ok(given_away(rows, account)?.map(|free| Some(free.kind)));
    };
    let row = match lies_under(secret) {
        Some(hash) => rows.invitation(&hash)?,
        None => None,
    };
    let says = match row {
        None => InvitationSays::Unknown,
        Some(row) if row.used_by.is_some() => InvitationSays::Used,
        Some(row) if row.over_from <= DayStart::of(now) => {
            InvitationSays::DoesNotCount(AccountRefusal::InvitationOver)
        }
        Some(row) => {
            let anchors = rows.anchors()?;
            let paper = checks
                .entitlement
                .invitation(&row.signed, &row.secret_hash, &anchors, now);
            return Ok(Ok(paper.ok().map(|paper| paper.kind)));
        }
    };
    Ok(Err(NotAdded::Invitation(says)))
}

/// The public keys of a device that comes with these entries.
fn brought<'e>(entries: &'e [RawEntry], id: &DeviceId) -> Option<&'e PublicKeys> {
    entries
        .iter()
        .find_map(|entry| match entry.order_in_it().op {
            Op::Genesis {
                device,
                device_keys,
                ..
            }
            | Op::MemberJoin {
                device,
                device_keys,
                ..
            } => (device == id).then_some(device_keys),
            Op::DeviceAdd { device, keys, .. } => (device == id).then_some(keys),
            _ => None,
        })
}

#[cfg(test)]
#[path = "door_test.rs"]
mod tests;
