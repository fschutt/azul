//! The names of the people, their devices and the groups of an account, for whoever shows them.
//!
//! The team log says "device 0c9e1f2a", and beside it stands the name, sealed for the people of the account. A server cannot read it. Example:
//! Anna looks for the phone that she has lost, and the list says "Anna's phone" and not only a number.

use std::fmt;

use azlin_client::{
    enroll::NoKeys,
    new_keys::names::{read_names, Name, Names},
    signed_in::OpensWith,
};
use azul_storage::runtime::block_on;

use super::{fault::Fault, this_device::ThisDevice};

/// So many digits of a number are shown when there is no name.
const DIGITS: usize = 8;

impl ThisDevice {
    /// The names, as far as this computer can open them. In the first minutes of somebody new all are missing: another device has to be awake
    /// once and give her the key.
    ///
    /// # Errors
    ///
    /// The team log or the keys could not be read.
    pub fn names(&self) -> Result<Names, Fault> {
        let team = self.team()?;
        let now = self.now()?;
        let person = self.person(&team, now)?;
        let member = self.member(&team.at(now))?;
        let opens = OpensWith::new(member, &person).map_err(NoKeys::from)?;
        self.asked(|| Ok(block_on(read_names(self.client(), &team, &opens, now))??))
    }

    /// The same, and no names when they cannot be read now: most of what this computer does is good without them. Only a forged list stops it.
    pub(super) fn names_if_known(&self) -> Result<Names, Fault> {
        match self.names() {
            Err(alarm) if alarm.is_alarm() => Err(alarm),
            Err(_no_names_now) => Ok(Names::default()),
            read => read,
        }
    }
}

/// Somebody or something in a list: the name, or the first digits of the number when there is none. A line that says nothing would look like a
/// fault, and two of them could not be told apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Called {
    Name(Name),
    Number(String),
}

impl Called {
    #[must_use]
    pub fn by(name: Option<&Name>, number: &impl fmt::Display) -> Called {
        match name {
            Some(name) => Called::Name(name.clone()),
            None => Called::Number(number.to_string().chars().take(DIGITS).collect()),
        }
    }
}
