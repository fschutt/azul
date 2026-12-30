//! The lists by which a key is sealed.

use std::sync::Arc;

use azlin_chain::{Restores, HEAD_AGE_MOST};
use azlin_keys::strong::space::SpaceKey;
use azlin_seams::{AccountId, Span, Stamp};
use azlin_teamlog::{KeysNow, TeamState};

use super::NoNewKey;
use crate::{
    enroll::OwnDevice,
    signed_in::{MemberList, NoSpaceKey, SpaceKeys, TeamLog, Who},
};

/// The team log and the member list of a space, both with an end that the servers signed at most ten minutes ago.
///
/// Every function that seals a key of a space takes this, and [`JustRead::of`] is the only way to it. *Example.* The
/// laptop was asleep since yesterday and has the list from before that. Bob is still in it. If the laptop sealed key 8 by
/// that list, Bob would have it.
pub struct JustRead<'a> {
    pub(crate) team: &'a TeamLog,
    /// The lists go by the time at which their end was signed. [`Who::now`] can be some minutes before `now`.
    pub(crate) who: Who,
    pub(crate) me: &'a OwnDevice,
    /// The time of this moment, with which an age is compared.
    pub(crate) now: Stamp,
}

impl<'a> JustRead<'a> {
    /// `now` is the time of this moment, as the servers have signed it ([`Client::time`](crate::Client::time)), and not
    /// the clock of the computer. `restores` are the announced restores that this device has read.
    ///
    /// # Errors
    ///
    /// [`NoNewKey::ListsOld`], [`NoNewKey::ListsShort`], [`NoNewKey::NotIn`]. The last one is also the answer for a guest: the
    /// space belongs to another account, so `team` says who is in the team of the guest and not who gets a key here. The
    /// devices of the account of the space make the keys and seal them, also for the guests.
    pub fn of(
        team: &'a TeamLog,
        list: &MemberList,
        restores: Arc<Restores>,
        me: &'a OwnDevice,
        now: Stamp,
    ) -> Result<JustRead<'a>, NoNewKey> {
        if list.account() != team.account() {
            return Err(NoNewKey::NotIn);
        }
        signed_just_now(team.signed(), now)?;
        signed_just_now(list.signed(), now)?;
        // What waited until this morning counts in it.
        let who = Who::new(team, list, restores, now).map_err(|_| NoNewKey::ListsShort)?;
        is_in(who.team(), me, who.now())?;
        Ok(JustRead { team, who, me, now })
    }

    /// The account whose space it is.
    pub(super) fn account(&self) -> AccountId {
        self.team.account()
    }

    /// The newest key that the list names, when this device has it.
    ///
    /// `keys` can be older than the list: they were opened when the space had key 7, and the list names key 8 by now.
    /// Whoever wrote with key 7 then would write for Bob too.
    pub(crate) fn newest<'k>(&self, keys: &'k SpaceKeys) -> Result<&'k SpaceKey, NoSpaceKey> {
        let list = self.who.list().state();
        let epoch = list.key_epoch().ok_or(NoSpaceKey::NoneNamed)?;
        let key = keys.newest()?;
        let is_named = list
            .commitment(epoch)
            .is_some_and(|named| (named.epoch, named.key_id) == (key.epoch, key.key_id()));
        if is_named {
            Ok(key)
        } else {
            Err(NoSpaceKey::NotGiven { epoch })
        }
    }
}

/// The team log alone, with an end that the servers signed at most ten minutes ago. The keys of the groups are made and
/// sealed by it. [`TeamJustRead::of`] is the only way to it.
pub struct TeamJustRead<'a> {
    /// The team as it is at `known`. What waited until this morning counts in it.
    pub(super) team: TeamState,
    pub(super) me: &'a OwnDevice,
    /// The time up to which the log is known: when its end was signed, or now if that is earlier.
    pub(super) known: Stamp,
    /// The time of this moment.
    pub(super) now: Stamp,
}

impl<'a> TeamJustRead<'a> {
    /// `now` is the time of this moment, as for [`JustRead::of`].
    ///
    /// # Errors
    ///
    /// [`NoNewKey::ListsOld`], [`NoNewKey::NotIn`].
    pub fn of(log: &TeamLog, me: &'a OwnDevice, now: Stamp) -> Result<TeamJustRead<'a>, NoNewKey> {
        let known = signed_just_now(log.signed(), now)?.min(now);
        let team = log.at(known);
        is_in(&team, me, known)?;
        Ok(TeamJustRead {
            team,
            me,
            known,
            now,
        })
    }

    /// The team, with everything in it that counts by now.
    pub(crate) const fn team(&self) -> &TeamState {
        &self.team
    }

    /// The time up to which the log is known. By it somebody's time in a group is over or not.
    pub(crate) const fn known(&self) -> Stamp {
        self.known
    }

    pub(super) fn keys(&self) -> Result<KeysNow<'_>, NoNewKey> {
        let keys = self.team.keys_now(self.known);
        keys.map_err(|_| NoNewKey::ListsShort)
    }
}

/// When the servers signed the end of a list, if that was a moment ago.
fn signed_just_now(signed: Option<Stamp>, now: Stamp) -> Result<Stamp, NoNewKey> {
    signed
        .filter(|signed| was_just_now(*signed, now))
        .ok_or(NoNewKey::ListsOld)
}

fn is_in(team: &TeamState, me: &OwnDevice, now: Stamp) -> Result<(), NoNewKey> {
    match team.device(&me.id()) {
        Some(device) if device.state.is_active_at(now) => Ok(()),
        Some(_) | None => Err(NoNewKey::NotIn),
    }
}

/// Whether the servers signed this at most ten minutes ago. More than ten minutes ahead is a clock that is wrong.
pub(crate) fn was_just_now(signed: Stamp, now: Stamp) -> bool {
    let is_close = |by: Option<Span>| by.is_none_or(|by| by <= HEAD_AGE_MOST);
    is_close(now.elapsed_since(signed)) && is_close(signed.elapsed_since(now))
}
