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
//! the servers, so if she finds that paper one day, it still opens her old key ([`WayBack::person_keys`](super::WayBack::person_keys)),
//! and with that one the space.

use std::collections::BTreeSet;

use azlin_keys::strong::person::Older;
use azlin_seams::{Entropy, Stamp};
use azlin_teamlog::{DeviceState, EnrolledBy, Op, Which};

use super::{
    entry::{Inside, NoEntry},
    for_another::takes_one_out,
    renew::{set_of, NewWays, NextKey, Renewed},
    way_back::OldDevices,
};

/// Why no key was made.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotAnew {
    /// Another device of this person counts. If it has the key, it gives it to this one as soon as it is open, and a key without the
    /// one before would close the files that only she has.
    ///
    /// The log does not say whether it has the key. Example: Bob lets a laptop and a phone of hers in on one day, and neither of them
    /// has one. So the program says "open your other device once", and offers to take that one out here ([`OldDevices::Out`]).
    #[error(
        "another device of yours is in the account: open it once, and it gives this one your key"
    )]
    AnotherCounts,
    /// Her paper or her contacts bring another device in, and it still waits. It opens the key of today with them, and gives it to this
    /// one.
    #[error("another device of yours comes in with your paper or your contacts, and it will have your key")]
    AnotherComes { until: Stamp },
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
                let hers = inside.log.devices_of(&member);
                for other in hers.filter(|other| other.id != device) {
                    if other.state.is_active_at(inside.now) {
                        return Err(NotAnew::AnotherCounts);
                    }
                    if let (DeviceState::Pending { hold_until }, EnrolledBy::Recovery(_)) =
                        (other.state, other.enrolled_by)
                    {
                        return Err(NotAnew::AnotherComes { until: hold_until });
                    }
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
        // Nobody can have an envelope of a key that was drawn a moment ago.
        let none = BTreeSet::new();
        let (change, person) = next.change_behind(Older::NotHeld, inside, &none, orders, ent)?;
        Ok(Renewed { change, person })
    }
}
