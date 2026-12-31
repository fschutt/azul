//! A machine that gets its list of keys from something that it trusts already, and needs no claim.
//!
//! A server of the storage has a signed map, and the map says whose orders count there. So nobody has to be the first to come. The program works out
//! the list anew before each order and gives it to its home with [`Home::give`].

use azlin_known::Read;

use super::home::{Access, Held, Home, Record};
use crate::{frame::LastOrder, Keys, Number, Refusal, ServerId};

impl Home {
    /// From now on this machine has the name `server`, and orders of `keys` count, and of nobody else.
    ///
    /// The numbers of the orders go on, whatever changes: the list, or the name. Example: a key is taken out of the list and comes back in a year. An
    /// order that was carried out before is refused then too.
    ///
    /// # Errors
    ///
    /// [`Refusal::Busy`], or a file of the program is damaged or cannot be written. Then nothing was changed. A file that cannot be read never counts as
    /// one that is not there, because a damaged disk would then be a way to use old orders again.
    pub fn give(&self, server: ServerId, keys: Keys) -> Result<Access, Refusal> {
        self.make()?;
        let held = self.lock()?;
        let new = Access { server, keys };
        let has = match self.access() {
            Ok(access) => Some(access),
            Err(Refusal::NotClaimed) => None,
            Err(refusal) => return Err(refusal),
        };
        if has.is_none() {
            // the number comes before the list, as with a claim: a list without a number stops every order
            self.begin(&held)?;
        } else {
            self.record()?;
        }
        if has.as_ref() != Some(&new) {
            self.set_access(&new)?;
        }
        Ok(new)
    }

    /// Writes down that no order was here yet, when the folder says nothing about it. A record that is there stays.
    ///
    /// A program that shows the name of its machine before the first order comes calls this first. From then on a missing record is damage: somebody
    /// may have signed orders for this name already. Example: a disk loses the record and the list, and the name is still there. Without this the numbers
    /// would begin at 0 again, and every order from before would count once more.
    ///
    /// # Errors
    ///
    /// The record is damaged or cannot be written.
    pub fn begin(&self, _: &Held) -> Result<(), Refusal> {
        match self.place().open(&self.folder().join("last")) {
            Read::NotThere => self.set_record(&Record { number: Number::NONE, last: LastOrder::None }),
            Read::Known(_) | Read::NotKnown(_) => self.record().map(drop),
        }
    }
}

#[cfg(test)]
#[path = "given_test.rs"]
mod given_test;
