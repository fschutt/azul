//! Which spaces the person of this computer has.
//!
//! A computer that is let in hears of the spaces from the one that lets it in. It does not hear of a space that is made or shared later, and
//! somebody who comes back with the paper has no other computer. Then the storage says which ones there are.
//!
//! That is the word of a server. A space counts by its own signed list, which this computer reads before it writes the space down. One that it
//! knows and that a server leaves out stays: a server that was broken into could hide it.

use azlin_client::{signed_in::List, NotDone, Spaces};
use azlin_seams::SpaceId;
use azlin_spaces::{Grantee, SpaceKind};
use azul_storage::runtime::block_on;

use super::{
    fault::Fault,
    this_device::{HowNew, ThisDevice},
};

/// The spaces that the storage named, as far as their own lists were read.
#[derive(Debug, Default)]
struct Found {
    /// The one of the drive that everybody has.
    first: Vec<SpaceId>,
    others: Vec<SpaceId>,
    /// Why a list was not read. There is no more than one word about it: the next look asks again.
    unread: Option<Fault>,
}

impl Found {
    fn takes(
        &mut self,
        space: SpaceId,
        kind: Result<Option<SpaceKind>, Fault>,
    ) -> Result<(), Fault> {
        match kind {
            Ok(Some(SpaceKind::Root)) => self.first.push(space),
            Ok(Some(SpaceKind::Shared | SpaceKind::Team | SpaceKind::PrivateMember)) => {
                self.others.push(space);
            }
            // They have no drive.
            Ok(
                Some(SpaceKind::Inbox | SpaceKind::Conversation | SpaceKind::SystemAudit) | None,
            ) => {}
            Err(why) => {
                let is_of_one_space = matches!(
                    why,
                    Fault::BadList {
                        list: List::Space(_),
                        ..
                    }
                );
                if why.is_alarm() || !is_of_one_space {
                    return Err(why);
                }
                self.unread = Some(why);
            }
        }
        Ok(())
    }

    /// The first one of the account first.
    fn beside(self, known: &[SpaceId]) -> Result<Vec<SpaceId>, Fault> {
        let Found {
            mut first,
            mut others,
            unread,
        } = self;
        match unread {
            Some(why) if known.is_empty() && first.is_empty() => Err(why),
            Some(_) | None => {
                first.append(&mut others);
                Ok(first)
            }
        }
    }
}

/// Why the servers do not show a space to this person any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OutOfSpace {
    /// A signed entry has taken her out. This computer has struck the space.
    Shown,
    /// Only the server says so, or the list was never read since the program has started. The space stays written down.
    NotShown,
}

impl ThisDevice {
    /// Asks the storage for the spaces of the person and writes down those that are new here. The answer is all that this computer knows now,
    /// the first one of the account first.
    ///
    /// # Errors
    ///
    /// The storage cannot say it now, or shows a list that this computer does not go by. That is never "there is none".
    pub fn look_for_spaces(&self) -> Result<Vec<SpaceId>, Fault> {
        let known = self.spaces()?;
        let found = self.spaces_beside(&known)?;
        if found.is_empty() {
            return Ok(known);
        }
        let record = self.folder().change(|record| {
            // Another part of the program can have looked at the same time.
            for space in found {
                if !record.spaces.contains(&space) {
                    record.spaces.push(space);
                }
            }
        })?;
        Ok(record.spaces)
    }

    /// Strikes a space from what this computer knows, once a signed entry shows that the person is out of it. The word of a server is not enough:
    /// one that was broken into could hide a space in this way.
    ///
    /// The check needs the list that was read before. After a new start of the program there is none, because no server shows it any more. Then
    /// the space stays written down, and its files stay closed.
    pub(super) fn leaves_space(&self, space: SpaceId) -> Result<OutOfSpace, Fault> {
        let Some(seen) = self.space_as_read(space) else {
            return Ok(OutOfSpace::NotShown);
        };
        let me = Grantee::Member(self.member(&seen.team.at(self.now()?))?);
        let shown = block_on(self.client().was_taken_out_of(me, &seen.team, &seen.list))?;
        if shown.is_err() {
            return Ok(OutOfSpace::NotShown);
        }
        self.folder()
            .change(|record| record.spaces.retain(|known| *known != space))?;
        Ok(OutOfSpace::Shown)
    }

    /// The spaces of this account that have files and are not among `known`, the first one of the account first.
    ///
    /// One whose list this computer cannot go by yet is left out and looked at again the next time, for example a team's folder with an entry of a
    /// newer program: Anna opens her own files all the same. Only when it could be the first one of her account it is an error, for the program
    /// would take another folder for her drive.
    pub(super) fn spaces_beside(&self, known: &[SpaceId]) -> Result<Vec<SpaceId>, Fault> {
        let said = self.asked(|| match block_on(self.client().spaces())? {
            Spaces::All(said) => Ok(said.to_check()),
            Spaces::NotKnown(why) => Err(why.into()),
        })?;
        let mut found = Found::default();
        for named in said {
            // The lists of another account are not read here yet.
            if named.account != self.account() || known.contains(&named.space) {
                continue;
            }
            found.takes(named.space, self.kind_of(named.space))?;
        }
        found.beside(known)
    }

    /// What kind of space it is, by its signed list. `None`: the servers name the space and do not show this computer its list.
    fn kind_of(&self, space: SpaceId) -> Result<Option<SpaceKind>, Fault> {
        match self.space(space, HowNew::Now) {
            Ok(seen) => Ok(seen.list.state().kind()),
            Err(Fault::NoAnswer(why @ NotDone::Refused(_))) if why.is_final() => Ok(None),
            Err(why) => Err(why),
        }
    }
}

#[cfg(test)]
#[path = "own_spaces_test.rs"]
mod own_spaces_test;
