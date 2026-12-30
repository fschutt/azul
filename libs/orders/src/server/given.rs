//! A machine that gets its list of keys from something that it trusts already, and needs no claim.
//!
//! A server of the storage has a signed map, and the map says whose orders count there. So nobody has to be the first to come. The program works out
//! the list anew before each order and gives it to its home with [`Home::give`].

use azlin_known::Read;

use super::home::{Access, Home, Record};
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
        let _held = self.lock()?;
        let new = Access { server, keys };
        let has = match self.access() {
            Ok(access) => Some(access),
            Err(Refusal::NotClaimed) => None,
            Err(refusal) => return Err(refusal),
        };
        match self.place().open(&self.folder().join("last")) {
            // the number comes before the list, as with a claim: a list without a number stops every order
            Read::NotThere if has.is_none() => self.set_record(&Record { number: Number::NONE, last: LastOrder::None })?,
            Read::NotThere | Read::Known(_) | Read::NotKnown(_) => {
                self.record()?;
            }
        }
        if has.as_ref() != Some(&new) {
            self.set_access(&new)?;
        }
        Ok(new)
    }
}

#[cfg(test)]
#[path = "given_test.rs"]
mod given_test;
