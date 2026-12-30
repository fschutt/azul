//! The next key of a person who does not have the one before any more.
//!
//! *Example.* Anna has lost all her devices and her paper, and Bob has let her new laptop in
//! ([`Vouched::let_in_for`](super::Vouched::let_in_for)). The laptop is in the account, and nobody can give it her key. So it
//! makes the next one here, together with a new paper.
//!
//! What opens again, without a step of hers:
//!
//! - every space in which somebody else is too. His devices see in the log that Anna has another key, and seal the keys of the
//!   space to it ([`keep_space`](crate::new_keys::keep_space));
//! - every group that she is in, in the same way ([`keep_groups`](crate::new_keys::keep_groups)).
//!
//! What stays closed: a space that only she was in. Its key was sealed to her key alone. The envelopes for the old paper stay on
//! the servers, so if she finds that paper one day, it still opens her old key.

use std::collections::BTreeSet;

use azlin_keys::strong::person::Older;
use azlin_seams::Entropy;
use azlin_teamlog::{Op, Which};
use azlin_wire::values::Setting;

use super::{
    entry::{Inside, NoEntry},
    for_another::takes_one_out,
    person::{change_of, person_in, seal},
    renew::{set_of, NewWays, NextKey, Renewed},
    way_back::OldDevices,
};

/// Why no key was made.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotAnew {
    /// Another device of this person counts, so it has the key and gives it to this one as soon as it is open. A key without the
    /// one before would close the files that only she has. When she does not have that device any more, it goes out with the change
    /// ([`OldDevices::Out`]).
    #[error("another device of yours still has your key")]
    AnotherHasIt,
    #[error(transparent)]
    Entry(#[from] NoEntry),
}

impl Renewed {
    /// Makes the next key of the person on a device that has never had one of her keys.
    ///
    /// A program comes here when [`person_key`](super::person_key) finds nothing, and the person has said that she has neither
    /// another device nor her paper. With either of them she loses nothing: the other device gives the key, and the paper opens it
    /// ([`WayBack::person_key`](super::WayBack::person_key)). So the program asks her for both first.
    ///
    /// A new set of ways goes with it when she has lost the paper. It counts at once when somebody above her has let this device in
    /// after all others were out, and otherwise it waits.
    ///
    /// # Errors
    ///
    /// See [`NotAnew`].
    pub fn anew(
        inside: &Inside<'_>,
        others: OldDevices,
        ways: NewWays<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<Renewed, NotAnew> {
        let me = inside.own()?;
        let (member, device) = (me.member, me.id);
        let mut orders = Vec::with_capacity(3);
        match others {
            OldDevices::Stay => {
                let mut hers = inside.log.devices_of(&member);
                if hers.any(|other| other.id != device && other.state.is_active_at(inside.now)) {
                    return Err(NotAnew::AnotherHasIt);
                }
            }
            OldDevices::Out { wipe } => {
                let which = Which::AllBut { member, device };
                if takes_one_out(inside, &which)? {
                    orders.push(Op::DeviceRemove { which, wipe });
                }
            }
        }
        // The ways come before the key, as in `Renewed::make`.
        match ways {
            NewWays::AsBefore => {}
            NewWays::These(ways) => orders.push(set_of(&inside.log, &member, ways)?),
        }
        let next = NextKey::draw(inside, &member, ent)?;
        orders.push(next.order());
        let signed = inside.sign(orders, ent)?;
        let person = person_in(&signed.after, &member, inside.now)?;
        // Nobody can have an envelope of a key that was drawn a moment ago.
        let none = BTreeSet::new();
        let envelopes = seal(inside, &none, &person, &next.key, Older::NotHeld, ent)?;
        let change = change_of(signed.entries, envelopes, &person, Setting::Unset)?;
        Ok(Renewed {
            change,
            person: next.key,
        })
    }
}
