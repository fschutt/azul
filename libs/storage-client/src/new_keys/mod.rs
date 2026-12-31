//! New keys when one is due, and the newest key for everybody who does not have it yet.
//!
//! A space needs a new key when somebody who had the old one lost a right: he was taken out, a device of his was stolen,
//! or his time in the team is over. The servers refuse him from that moment on. The new key is there for the case that a
//! server helps him.
//!
//! *Example.* Bob is taken out of "Plans". Anna's laptop reads the lists, and [`JustRead::space_key_due`] names Bob.
//! The laptop makes key 8 ([`NextSpaceKey::make`]) and seals it to everybody who is in the space now. "Sales" is in it
//! too, and the group itself needs a new key this morning, so nobody seals to it. When "Sales" has its key, the servers
//! name the group as one that misses key 8, and the next device of the space that is awake seals it
//! ([`JustRead::space_keys_for_others`]).
//!
//! Carol of another company is in "Plans" as a guest. Her key stands in the log of her company, which Anna may not read, so the
//! servers show the entry with which Carol's own device has signed it
//! ([`read_guest_keys`](crate::signed_in::read_guest_keys)). When no server shows it, key 8 is made without her, and she gets it
//! later like "Sales". That she has left her company says no list which Anna reads, so [`due_in_space`] asks for more than
//! [`JustRead::space_key_due`].
//!
//! A group has a key as well, and the key of a space that is shared with "Sales" is sealed to the key of "Sales".
//! [`read_groups`] opens the keys of a person's groups, and [`NextGroupKeys`] makes the next ones.
//!
//! The names of persons, devices and groups in the team log are sealed with a key of their own. An account has one for life,
//! and [`names`] gives it to everybody who comes in.
//!
//! [`keep_space`], [`keep_groups`] and [`keep_names`](names::keep_names) do all of it in the right order, one round at a
//! time.
//!
//! | who | what he does here |
//! |---|---|
//! | a device that misses the newest key | gets [`NoNewKey::NotMine`], makes no key and seals none |
//! | a device whose lists are older than ten minutes | gets [`NoNewKey::ListsOld`], and reads them first |
//! | several devices that see the same at once | each waits for a time of its own ([`wait_first`]), then looks again |
//!
//! A program calls them when a list has new entries, when a server gives a hint ([`Following`](crate::Following)), and once a day,
//! because a server can leave a hint out:
//!
//! | hint | what is called |
//! |---|---|
//! | [`KeyAwaited`](azlin_wire::verbs::News::KeyAwaited) for an account | after [`wait_first`]: [`keep_groups`], then [`keep_names`](names::keep_names) |
//! | [`KeyAwaited`](azlin_wire::verbs::News::KeyAwaited) for a space | after [`wait_first`]: [`keep_space`] |
//! | [`KeyArrived`](azlin_wire::verbs::News::KeyArrived) for an account | [`read_person`](crate::signed_in::read_person), [`read_groups`], [`read_names`](names::read_names) |
//! | [`KeyArrived`](azlin_wire::verbs::News::KeyArrived) for a space | [`read_keys`](crate::signed_in::read_keys) |
//!
//! *Example.* Bob came in a minute ago and sees numbers in place of names. Anna's phone gives him the key, a server says
//! `KeyArrived`, and his laptop asks for the names again and shows them.
//!
//! The keys of a person are made in [`enroll`](crate::enroll): there it is the device of the person herself that makes
//! them.

mod damaged;
mod due;
mod error;
mod groups;
mod lists;
pub mod names;
mod round;
mod servers;
mod space;

#[cfg(test)]
mod damaged_test;
#[cfg(test)]
mod groups_test;
#[cfg(test)]
mod names_test;
#[cfg(test)]
mod round_test;
#[cfg(test)]
mod space_test;

pub(crate) use damaged::tell_damaged;
pub use damaged::Damaged;
pub use due::due_in_space;
pub use error::NoNewKey;
pub use groups::{read_groups, NextGroupKeys};
pub(crate) use lists::was_just_now;
pub use lists::{JustRead, TeamJustRead};
pub use round::{keep_groups, keep_space, NotKept, Round};
pub(crate) use space::{sealed, signed, with};
pub use space::{Files, NextSpaceKey, Outcome, ReadSoFar, Why};

use std::time::Duration;

use azlin_seams::{Entropy, EntropyError};

/// The longest wait of [`wait_first`].
pub const WAIT_MOST: Duration = Duration::from_secs(10 * 60);

/// How long this device waits before it makes a key that others could make as well, or seals one for somebody else.
///
/// Example: 40 laptops of "Plans" are open when Bob is taken out. Without the wait each of them would make key 8 in the
/// same second, and the servers would take one of 40. The device of whoever took Bob out does not wait.
///
/// # Errors
///
/// This computer gives no random numbers.
pub fn wait_first(ent: &mut dyn Entropy) -> Result<Duration, EntropyError> {
    let mut drawn = [0; 4];
    ent.fill(&mut drawn)?;
    // A 32 bit number as a part of the longest wait. No wait is much likelier than another one.
    let part = f64::from(u32::from_le_bytes(drawn)) / f64::from(u32::MAX);
    Ok(WAIT_MOST.mul_f64(part))
}
