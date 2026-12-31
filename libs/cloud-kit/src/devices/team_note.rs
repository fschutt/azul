//! What a program leaves for the same program of everybody in the team.
//!
//! Example: Anna registers AzMail with a provider of mail and gets an ID for it. She presses "Use for the whole team"
//! ([`ThisDevice::leaves_team_note`]), and the AzMail of Bob signs in with that ID ([`ThisDevice::team_note`]).
//!
//! It stands in the team log under a name of the program. Only what an owner or an admin has written counts ([`TeamLog::told_by_an_admin`]). The
//! servers of the storage read the log, and an entry stays in it for good, so a note is no place for a secret or the name of a person.

use azlin_client::{
    enroll::{tell_the_team, Inside},
    signed_in::TeamLog,
};
use azlin_seams::OsEntropy;
use azlin_teamlog::AppName;

use super::{change::Sends, fault::Fault, this_device::ThisDevice};

/// The note under this name, as far as the log was read. `None`: nobody has left one, or somebody has taken it back with an empty one.
pub(super) fn note_in<'a>(team: &'a TeamLog, name: &AppName) -> Option<&'a [u8]> {
    team.told_by_an_admin(name).filter(|note| !note.is_empty())
}

fn named(name: &str) -> Result<AppName, Fault> {
    AppName::new(name).map_err(|why| Fault::Computer(why.to_string()))
}

impl ThisDevice {
    /// The note under `name`, as far as this computer has read the log. It asks nobody. `None`: there is none, or none any more.
    #[must_use]
    pub fn team_note(&self, name: &str) -> Option<Vec<u8>> {
        let name = named(name).ok()?;
        note_in(&self.team_as_read(), &name).map(<[u8]>::to_vec)
    }

    /// Leaves a note under `name`. `makes` gets the one that stands there now and says what takes its place: `None` leaves it as it is, and an
    /// empty one takes it back. It is asked again when somebody else has written in the meantime.
    ///
    /// # Errors
    ///
    /// The person of this computer is neither an owner nor an admin, `makes` says no, or the change was not made.
    pub fn leaves_team_note(
        &self,
        name: &str,
        makes: impl Fn(Option<&[u8]>) -> Result<Option<Vec<u8>>, Fault>,
    ) -> Result<(), Fault> {
        let name = named(name)?;
        self.changes_by(Sends::New, |team| {
            let Some(note) = makes(note_in(team, &name))? else {
                return Ok(None);
            };
            let inside = Inside::of(team, self.own(), self.now()?)?;
            Ok(Some(tell_the_team(&inside, &name, note, &mut OsEntropy)?))
        })
    }
}
