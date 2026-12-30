//! The lists by which a key is sealed.

use std::sync::Arc;

use azlin_chain::{Restores, HEAD_AGE_MOST};
use azlin_keys::strong::space::SpaceKey;
use azlin_seams::{Span, Stamp};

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
    pub(super) team: &'a TeamLog,
    /// The lists go by the time at which their end was signed. [`Who::now`] can be some minutes before `now`.
    pub(super) who: Who,
    pub(super) me: &'a OwnDevice,
    /// The time of this moment, with which an age is compared.
    pub(super) now: Stamp,
}

impl<'a> JustRead<'a> {
    /// `now` is the time of this moment, as the servers have signed it ([`Client::time`](crate::Client::time)), and not
    /// the clock of the computer. `restores` are the announced restores that this device has read.
    ///
    /// # Errors
    ///
    /// [`NoNewKey::ListsOld`], [`NoNewKey::ListsShort`], [`NoNewKey::NotIn`].
    pub fn of(
        team: &'a TeamLog,
        list: &MemberList,
        restores: Arc<Restores>,
        me: &'a OwnDevice,
        now: Stamp,
    ) -> Result<JustRead<'a>, NoNewKey> {
        let is_new = |signed: Option<Stamp>| signed.is_some_and(|signed| was_just_now(signed, now));
        if !is_new(team.signed()) || !is_new(list.signed()) {
            return Err(NoNewKey::ListsOld);
        }
        // What waited until this morning counts in it.
        let who = Who::new(team, list, restores, now).map_err(|_| NoNewKey::ListsShort)?;
        let device = who.team().device(&me.id());
        if !device.is_some_and(|device| device.state.is_active_at(who.now())) {
            return Err(NoNewKey::NotIn);
        }
        Ok(JustRead { team, who, me, now })
    }

    /// The newest key that the list names, when this device has it.
    ///
    /// `keys` can be older than the list: they were opened when the space had key 7, and the list names key 8 by now.
    /// Whoever wrote with key 7 then would write for Bob too.
    pub(super) fn newest<'k>(&self, keys: &'k SpaceKeys) -> Result<&'k SpaceKey, NoSpaceKey> {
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

/// Whether the servers signed this at most ten minutes ago. More than ten minutes ahead is a clock that is wrong.
pub(super) fn was_just_now(signed: Stamp, now: Stamp) -> bool {
    let is_close = |by: Option<Span>| by.is_none_or(|by| by <= HEAD_AGE_MOST);
    is_close(now.elapsed_since(signed)) && is_close(signed.elapsed_since(now))
}
