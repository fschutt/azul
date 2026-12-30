//! How far the author of an entry had read the log of the team, and what follows from it (planning/
//! architecture.md section 5.9 "The team log and the space chains").
//!
//! Every entry of a member list names a place of the team log. Three rules use it here, and
//! [`crate::Writers`] has two more.
//!
//! - **An entry that gives a right** is refused when somebody whom it gives something was taken out after that
//!   place. Example: Anna's phone was off since Monday. On Tuesday Bob left the group "sales". On Wednesday
//!   she makes "sales" editor of a folder, and her entry names the place of Monday. Bob still has the key of
//!   the folder from the time when he could read in it, and with the place of Monday he would be an editor. So
//!   the entry is refused; the phone reads the log and makes it again.
//! - **An entry that takes something away** is never refused because its place is old. A removal does not wait.
//! - **A place that is not there** is refused with every entry. Else a manager could name place 9,000 of a log
//!   that has 60 entries, and nobody could say any more who may write in the space.
//!
//! An entry that has to wait gives its right at the end of the wait. So everybody who was taken out until then
//! counts.
//!
//! What gives a right is said by a comparison and not by the name of the order: afterwards the grantee may do
//! something that he could not do before. A grant that makes an editor a viewer takes away.

use std::collections::BTreeSet;

use azlin_known::Read;
use azlin_regbase::{Fits, Place};
use azlin_seams::{mutant, AccountId, ByteCount, ChainSeq, RestoreEpoch, Stamp};

use crate::admit::{AccountView, SpaceRefusal, TakenOut};
use crate::grant::{Deletes, Grant, Grantee};
use crate::ops::{GrantTo, SpaceOp};
use crate::request::{FileRequest, RequestRow};
use crate::role::{role_caps, Caps, GrantRole};
use crate::state::{EntryRecord, SpaceState};

/// Whether the place that an entry names is still in the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Named {
    /// It is, with the hash that the entry says.
    IsThere,
    /// A restore took it away.
    Lost,
}

/// Looks up the place that the author of an entry names in the log of the own team.
pub(crate) fn look_up(
    account: &dyn AccountView,
    here: AccountId,
    place: &Place,
) -> Result<Named, SpaceRefusal> {
    let named = *place;
    match account.fits(here, place) {
        Fits::Same => Ok(Named::IsThere),
        Fits::LostWithRestore => Ok(Named::Lost),
        Fits::NotReadYet if mutant!("spaces_rekey_team_log_ahead") => Ok(Named::IsThere),
        Fits::NotReadYet => Err(SpaceRefusal::TeamLogNotRead { named }),
        Fits::OtherHash if mutant!("spaces_place_hash_unchecked") => Ok(Named::IsThere),
        Fits::OtherHash => Err(SpaceRefusal::AnotherTeamLog { named }),
        Fits::NotKnown => Err(SpaceRefusal::TeamLogUnreadable),
    }
}

/// The same for the place of a guest's log, which stands in his grant.
fn look_up_guest(
    account: &dyn AccountView,
    of: AccountId,
    log: &Place,
) -> Result<Named, SpaceRefusal> {
    let named = *log;
    match account.fits(of, log) {
        Fits::Same => Ok(Named::IsThere),
        Fits::LostWithRestore => Ok(Named::Lost),
        Fits::OtherHash => Err(SpaceRefusal::AnotherTeamLog { named }),
        Fits::NotReadYet | Fits::NotKnown => Err(SpaceRefusal::GuestLogNotRead { account: of }),
    }
}

/// Whether a cap leaves more than another one. Without a cap there is no end.
fn more_room(before: Option<ByteCount>, after: Option<ByteCount>) -> bool {
    match (before, after) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(before), Some(after)) => after > before,
    }
}

/// Whether a grant with these fields allows something that the one before it, if there was one, did not.
pub(crate) fn gives_more(
    before: Option<&Grant>,
    to: &GrantTo,
    role: GrantRole,
    cap_bytes: Option<ByteCount>,
) -> bool {
    let caps = role_caps(role.word());
    let Some(before) = before.filter(|grant| grant.is_active()) else {
        return caps != Caps::NONE;
    };
    let new_right = caps.intersect(before.caps()) != caps;
    let another_request = match (before.role, role) {
        (GrantRole::Uploader { request: was }, GrantRole::Uploader { request: now }) => was != now,
        (GrantRole::Manager | GrantRole::Editor | GrantRole::Viewer, _)
        | (_, GrantRole::Manager | GrantRole::Editor | GrantRole::Viewer) => false,
    };
    let deletes_more =
        before.deletes == Deletes::WithinTheLimits && to.deletes() == Deletes::WithoutLimits;
    // A cap says something only to somebody who may send files.
    let more_room = caps.can_send_files() && more_room(before.cap_bytes, cap_bytes);
    new_right || another_request || deletes_more || more_room
}

/// Whether a file request takes something that it did not take before.
fn takes_more(before: Option<&RequestRow>, now: &FileRequest) -> bool {
    let Some(before) = before.map(|row| &row.request) else {
        return true;
    };
    let longer = match (before.expires, now.expires) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(before), Some(now)) => now > before,
    };
    longer
        || before.writer != now.writer
        || now.most_files > before.most_files
        || now.most_bytes > before.most_bytes
}

/// Everybody who may do something after this order that he could not do before it.
fn who_gains(state: &SpaceState, op: &SpaceOp) -> BTreeSet<Grantee> {
    match op {
        SpaceOp::Create { first_manager, .. } => BTreeSet::from([Grantee::Member(*first_manager)]),
        SpaceOp::Grant {
            to,
            role,
            cap_bytes,
            payer: _,
        } => {
            let grantee = to.grantee();
            if gives_more(state.grant(&grantee), to, *role, *cap_bytes) {
                BTreeSet::from([grantee])
            } else {
                BTreeSet::new()
            }
        }
        // Whoever reads in the space gets the new key.
        SpaceOp::Rekey { .. } => {
            let readers = state.active_grants().filter(|grant| grant.reads());
            readers.map(|grant| grant.grantee).collect()
        }
        SpaceOp::RequestSet(request) => {
            if !takes_more(state.request(&request.request), request) {
                return BTreeSet::new();
            }
            let its_role = GrantRole::Uploader {
                request: request.request,
            };
            let senders = state.active_grants().filter(|grant| grant.role == its_role);
            senders.map(|grant| grant.grantee).collect()
        }
        SpaceOp::Revoke { .. }
        | SpaceOp::History { .. }
        | SpaceOp::Keep(_)
        | SpaceOp::RequestEnd { .. }
        | SpaceOp::LogEndAdd { .. }
        | SpaceOp::Stop { .. } => BTreeSet::new(),
    }
}

/// The places after `place` at which one of these grantees lost something.
fn losses(
    account: &dyn AccountView,
    of: AccountId,
    place: ChainSeq,
    grantees: &BTreeSet<Grantee>,
) -> Result<Vec<ChainSeq>, SpaceRefusal> {
    let out = match account.taken_out_after(of, place) {
        Read::Known(out) => out,
        Read::NotThere | Read::NotKnown(_) => return Err(SpaceRefusal::TeamLogUnreadable),
    };
    let is_named = |out: &&TakenOut| out.had.iter().any(|had| grantees.contains(had));
    Ok(out.iter().filter(is_named).map(|out| out.at).collect())
}

/// How far the author had read, in the log as it is now: the place that he names. When a restore took it away
/// it is the last entry that he had read and that is still there.
///
/// Example: his entry names place 75. The servers went back to entry 45, and Bob left with the new entry 46.
/// The author did not know that, although 46 is less than 75.
fn read_up_to(
    account: &dyn AccountView,
    of: AccountId,
    place: &Place,
    named: Named,
) -> Result<ChainSeq, SpaceRefusal> {
    match named {
        Named::IsThere => Ok(place.seq),
        Named::Lost => match account.last_common(of, place) {
            Read::Known(last) => Ok(last),
            // The two logs have only the first entry in common.
            Read::NotThere => Ok(ChainSeq::MIN),
            Read::NotKnown(_) => Err(SpaceRefusal::TeamLogUnreadable),
        },
    }
}

/// Whether somebody who would get a right by this waiting entry lost something in the log of the team before
/// the wait was over.
///
/// The log of a guest's account is not looked at. Not everybody can read it, and then two readers of the same
/// list would come to two states. [`crate::Writers`] looks a guest up at the end of the wait.
pub(crate) fn lost_while_it_waited(
    state: &SpaceState,
    account: &dyn AccountView,
    record: &EntryRecord,
    until: Stamp,
) -> Result<bool, SpaceRefusal> {
    let mut gains = who_gains(state, &record.op);
    gains.retain(|grantee| match grantee {
        Grantee::Member(_) | Grantee::Group(_) => true,
        Grantee::External { .. } | Grantee::Capability(_) => false,
    });
    if gains.is_empty() {
        return Ok(false);
    }
    let here = state.account();
    let named = look_up(account, here, &record.team)?;
    let read = read_up_to(account, here, &record.team, named)?;
    let newest = match account.place_before(until) {
        Read::Known(newest) => newest,
        Read::NotThere => return Ok(false),
        Read::NotKnown(_) => return Err(SpaceRefusal::TeamLogUnreadable),
    };
    let losses = losses(account, here, read, &gains)?;
    Ok(losses.into_iter().any(|at| at <= newest))
}

/// Refuses an entry that gives something to somebody who was taken out after the place that it names. `named`
/// says whether that place is still in the log.
pub(crate) fn check_gains(
    state: &SpaceState,
    account: &dyn AccountView,
    op: &SpaceOp,
    (team, named): (&Place, Named),
    epoch: RestoreEpoch,
) -> Result<(), SpaceRefusal> {
    let here = state.account();
    if let SpaceOp::Grant {
        to: GrantTo::Guest {
            account: of, log, ..
        },
        ..
    } = op
    {
        // The place of the guest's log has to be there also when he gets less than he had: `Writers` looks his
        // files up at it.
        let guest = look_up_guest(account, *of, log)?;
        let gains = who_gains(state, op);
        if gains.is_empty() {
            return Ok(());
        }
        let read = read_up_to(account, *of, log, guest)?;
        return match losses(account, *of, read, &gains)?.into_iter().max() {
            Some(taken_out) => Err(SpaceRefusal::TakenOutAfterThePlace {
                named: *log,
                taken_out,
            }),
            None => Ok(()),
        };
    }
    let gains = who_gains(state, op);
    if gains.is_empty() {
        return Ok(());
    }
    // The author knew of the restore, so he can read the log of today.
    if named == Named::Lost && team.restores < epoch {
        return Err(SpaceRefusal::TeamLogLost { named: *team });
    }
    let read = read_up_to(account, here, team, named)?;
    match losses(account, here, read, &gains)?.into_iter().max() {
        Some(taken_out) if !mutant!("spaces_rekey_removal_unread") => {
            Err(SpaceRefusal::TakenOutAfterThePlace {
                named: *team,
                taken_out,
            })
        }
        Some(_) | None => Ok(()),
    }
}
