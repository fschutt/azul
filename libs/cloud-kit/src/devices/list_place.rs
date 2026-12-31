//! In which space of the account AzWorkspace keeps its list: the people, the servers and the rules of a company.
//!
//! Example: Anna shares her workspace, and her laptop writes the number of the space ([`ThisDevice::tells_list_place`]). Bob comes into the account on
//! his own laptop, and it reads the number there ([`ThisDevice::list_place`]). When Anna has let him into the space, it opens the list.
//!
//! It stands in the team log, which everybody in the account reads. Without it Bob's laptop would have to look into each space for a list, and a
//! colleague could make one with a false list and share it with him. So only what an owner or an admin has written counts
//! ([`TeamLog::told_by_an_admin`]), and a second admin sees that there is a list already.
//!
//! The servers of the storage read this log. The entry has the number of a space, and they have that anyway.

use azlin_client::{enroll::tell_the_team, signed_in::TeamLog};
use azlin_seams::{OsEntropy, SpaceId};
use azlin_teamlog::AppName;

use super::{change::Sends, fault::Fault, this_device::ThisDevice};

/// Under this name the log has it.
const NAME: &str = "workspace";
/// The form of the entry: this byte, and the 16 bytes of the number behind it.
const FORM: u8 = 1;

/// Where the list of the account is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListPlace {
    /// Nobody has shared a workspace in this account.
    Nowhere,
    In(SpaceId),
    /// A newer version of AzWorkspace has written it in another form.
    NotReadable,
}

fn read(body: &[u8]) -> ListPlace {
    match body.split_first() {
        None => ListPlace::Nowhere,
        Some((&FORM, number)) => <[u8; 16]>::try_from(number)
            .map_or(ListPlace::NotReadable, |number| {
                ListPlace::In(SpaceId::from_bytes(number))
            }),
        Some((_, _)) => ListPlace::NotReadable,
    }
}

fn written(space: SpaceId) -> Vec<u8> {
    let mut body = vec![FORM];
    body.extend_from_slice(space.as_bytes());
    body
}

fn name() -> Result<AppName, Fault> {
    AppName::new(NAME).map_err(|why| Fault::Computer(why.to_string()))
}

fn place_in(team: &TeamLog, name: &AppName) -> ListPlace {
    team.told_by_an_admin(name).map_or(ListPlace::Nowhere, read)
}

impl ThisDevice {
    /// Where the list is, as an owner or an admin has written it last.
    ///
    /// # Errors
    ///
    /// The log could not be read. That is never "nowhere": whoever shared a workspace then would make a second list.
    pub fn list_place(&self) -> Result<ListPlace, Fault> {
        Ok(place_in(&self.team()?, &name()?))
    }

    /// Writes where the list is, for the computers of everybody in the account. The same number is not written twice, for an entry stays in the log for
    /// good.
    ///
    /// # Errors
    ///
    /// The person of this computer is neither an owner nor an admin, or the entry was not made.
    pub fn tells_list_place(&self, space: SpaceId) -> Result<(), Fault> {
        let name = name()?;
        if place_in(&self.team()?, &name) == ListPlace::In(space) {
            return Ok(());
        }
        self.changes(Sends::New, |inside, _team| {
            Ok(tell_the_team(
                inside,
                &name,
                written(space),
                &mut OsEntropy,
            )?)
        })?;
        // What the log says counts, and not the word of one server.
        match place_in(&self.team()?, &name) {
            ListPlace::In(now) if now == space => Ok(()),
            ListPlace::Nowhere | ListPlace::In(_) | ListPlace::NotReadable => {
                Err(Fault::NotConfirmed)
            }
        }
    }
}

#[cfg(test)]
#[path = "list_place_test.rs"]
mod list_place_test;
