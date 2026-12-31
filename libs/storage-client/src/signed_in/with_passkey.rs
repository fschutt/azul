//! A person confirms an order about a space with a passkey.
//!
//! *Example.* Anna makes Bob a manager of "Plans". A manager says who else is in the space, so without a passkey that counts a day
//! later, and until then another manager can stop it.
//!
//! 1. [`RightChange::gives`] says [`Takes::PasskeyOrWait`]. The screen says "from tomorrow on, at once with your passkey".
//! 2. [`RightChange::to_confirm`] signs the entry, and [`RightToConfirm::to_ask`] gives the question for the system.
//! 3. [`RightToConfirm::answered`] checks the answer with the function by which the servers check it, and seals the key of the space
//!    for Bob. Before that nobody knows whether he may have it today.
//!
//! The entry stands behind the last one of the member list. When another manager has written there in the meantime, the answer is good
//! for nothing any more ([`NoOrder::ListMoved`]), and the order is made again from the new list. An entry of the team log in between
//! changes nothing: an entry of a space may name an older place of that log.
//!
//! For the order of [`keep`](super::orders::keep) the question comes from [`PasskeyAsked::question`].

use azlin_regbase::{Fits, Place, ReadList};
use azlin_seams::{Entropy, Hash48, Stamp};
use azlin_spaces::{entry_hash, EntryText, SpaceOp, SpaceRefusal, Takes};
use azlin_webauthn::PasskeyAnswer;
use azlin_wire::{
    values::{List, Setting},
    verbs::{SpaceChange, SpaceEntry},
};

use super::{
    orders::{next_entry, NoOrder, PasskeyAsked},
    share::{keys_for, RightChange, SharedWith},
    SpaceKeys,
};
use crate::{
    enroll::{proof_of, question_about, ToAsk},
    new_keys::{signed, with, JustRead, NoNewKey},
};

/// A right in a space that is signed and that the person has not confirmed yet.
#[derive(Clone, Debug)]
pub struct RightToConfirm {
    text: EntryText,
    entry: SpaceEntry,
    hash: Hash48,
    whom: SharedWith,
    until: Stamp,
}

/// A right that counts as soon as the servers have it, with the key of the space beside it.
#[derive(Clone, Debug)]
pub struct Confirmed {
    pub change: SpaceChange,
    /// Where the entry stands in the member list when the servers have taken it.
    pub place: Place,
}

impl RightChange {
    /// Signs the entry that the person is asked about. `None`: her passkey changes nothing, because the order counts at once without one.
    ///
    /// # Errors
    ///
    /// [`SpaceRefusal::NeedsAPasskey`]: the right is one that this function does not know, so nobody is told that it counts at once. Otherwise
    /// see [`NoOrder`].
    pub fn to_confirm(
        &self,
        lists: &JustRead<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<Option<RightToConfirm>, NoOrder> {
        let not_here = || {
            let op = self.op.name();
            NoOrder::Refused(SpaceRefusal::NeedsAPasskey { op })
        };
        let until = match self.needs {
            Takes::AtOnce => return Ok(None),
            Takes::PasskeyOrWait { until } => until,
            Takes::PasskeyAndWait { .. } => return Err(not_here()),
        };
        let SpaceOp::Grant { to, .. } = &self.op else {
            return Err(not_here());
        };
        let whom = SharedWith::of(to.grantee()).ok_or_else(not_here)?;
        let text = next_entry(lists, self.op.clone())?;
        let bytes = text.preimage().map_err(|_| NoNewKey::TooLong)?;
        Ok(Some(RightToConfirm {
            entry: signed(&text, lists.me, ent)?,
            hash: entry_hash(&bytes),
            text,
            whom,
            until,
        }))
    }
}

impl RightToConfirm {
    /// Whom the system asks now.
    ///
    /// # Errors
    ///
    /// This device is not in the account any more.
    pub fn to_ask(&self, lists: &JustRead<'_>) -> Result<ToAsk, NoOrder> {
        let team = lists.who.team();
        let device = team.device(&lists.me.id()).ok_or(NoNewKey::NotIn)?;
        let member = team.member(&device.member).ok_or(NoNewKey::NotIn)?;
        if member.passkeys.is_empty() {
            return Ok(ToAsk::SheHasNone);
        }
        Ok(ToAsk::Her(question_about(
            &self.hash,
            member.passkeys.keys(),
        )))
    }

    /// Who gets the right.
    #[must_use]
    pub const fn whom(&self) -> SharedWith {
        self.whom
    }

    /// The order, for the words that the program shows beside the button.
    #[must_use]
    pub const fn order(&self) -> &SpaceOp {
        &self.text.op
    }

    /// From when on the right counts when nobody confirms it.
    #[must_use]
    pub const fn until(&self) -> Stamp {
        self.until
    }

    /// Whether the entry stands in this list. The caller asks that before [`RightToConfirm::answered`]: when only the answer of the servers got
    /// lost, the list has moved by this very entry, and nobody has to be asked again.
    #[must_use]
    pub fn is_in(&self, list: &impl ReadList) -> bool {
        let place = Place {
            seq: self.text.seq,
            hash: self.hash,
            restores: self.text.epoch,
        };
        place.fits(list) == Fits::Same
    }

    /// The person has said yes. `lists` were read again since then.
    ///
    /// # Errors
    ///
    /// [`NoOrder::ListMoved`]: somebody else has written into the list. [`NoOrder::AnotherPasskey`]: the passkey is none of hers, or it
    /// has answered to something else. Otherwise see [`NoOrder`].
    pub fn answered(
        &self,
        lists: &JustRead<'_>,
        keys: &SpaceKeys,
        answer: PasskeyAnswer,
        ent: &mut dyn Entropy,
    ) -> Result<Confirmed, NoOrder> {
        let last = lists.who.list().place();
        if last.is_none_or(|last| last.hash != self.text.prev) {
            return Err(NoOrder::ListMoved);
        }
        let proof = proof_of(answer).map_err(|_| NoOrder::AnotherPasskey)?;
        let entry = SpaceEntry {
            passkeys: List::new(vec![proof]).ok_or(NoNewKey::TooLong)?,
            ..self.entry.clone()
        };
        let after = match with(lists, &self.text, &entry).map_err(NoOrder::from) {
            Err(NoOrder::Refused(SpaceRefusal::NeedsAPasskey { .. })) => {
                return Err(NoOrder::AnotherPasskey);
            }
            after => after?,
        };
        let place = after.place().ok_or(NoNewKey::ListsShort)?;
        let keys = keys_for(lists, &after, self.whom, keys, ent)?;
        Ok(Confirmed {
            change: SpaceChange {
                entry,
                keys: List::new(keys).ok_or(NoNewKey::TooLong)?,
                ends: Setting::Unset,
                guests: Setting::Unset,
            },
            place,
        })
    }
}

impl<Q> PasskeyAsked<Q> {
    /// The same as [`PasskeyAsked::hash`] and [`PasskeyAsked::passkeys`], as a window hands it to the system.
    #[must_use]
    pub fn question(&self) -> ToAsk {
        if self.passkeys().is_empty() {
            return ToAsk::SheHasNone;
        }
        ToAsk::Her(question_about(self.hash(), self.passkeys()))
    }
}

#[cfg(test)]
#[path = "with_passkey_test.rs"]
mod tests;
