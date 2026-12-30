//! New keys where one is due, and the newest keys for everybody who does not have them yet.
//!
//! Example: Anna takes Bob out of "Plans". From that moment on the servers give him nothing more. He still has the key of the space, though,
//! and a server that somebody has broken into could give him the next files. So the next computer of a manager that is awake makes a new key,
//! and everybody who is in the space gets it.
//!
//! A program that has the account open for longer calls [`ThisDevice::key_round`](super::ThisDevice::key_round), which does all of it. The two
//! functions here are for a program that does one thing and ends, before it writes.
//!
//! | step | when |
//! |---|---|
//! | the next key of the person of this computer | a device of hers was taken out, so somebody else may have the one from before |
//! | the keys of the groups | somebody is out of a group, or somebody in it does not have its key yet |
//! | the key of the names | somebody has come into the account, and sees numbers in place of names until then |
//! | the key of a space | the same as for a group |

use std::{collections::BTreeSet, sync::Arc};

use azlin_client::{
    enroll::{NewWays, NoEntry, NoPersonKey, Renewed},
    new_keys::{
        keep_groups, keep_space, names::keep_names, JustRead, NoNewKey, NotKept, ReadSoFar, Round,
        TeamJustRead,
    },
};
use azlin_seams::{DeviceId, MemberId, OsEntropy, SpaceId, Stamp};
use azlin_space_log::UpTo;
use azlin_teamlog::{MemberKeyNow, TeamState};
use azul_storage::{runtime::block_on, DriveError};

use super::{
    change::{may_be_there, Sends, TRIES},
    fault::Fault,
    this_device::{HowNew, ThisDevice},
};
use crate::space::SpaceDrive;

/// How the keys of the account stand after a round of work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeysNow {
    /// Everybody has the keys that are his, and nobody else has them.
    Good,
    /// The servers sign no time now, or the lists that they show end long ago. Somebody can have been taken out since then, so this computer makes no
    /// key and gives none to anybody. Files are saved all the same, with the keys that are there. The program says it and asks again later.
    NoSignedTime,
    /// This computer does not have the key of the person, and no other device of hers is left that could give it: a colleague has let this one in. The
    /// key is on her paper, or two cards of colleagues make it: the program asks her for them, and `ThisDevice::finds_her_key` takes them. Only when
    /// she has none of these, `ThisDevice::makes_her_key` begins with a new one. That closes what nobody but her could open, so no computer does it by
    /// itself.
    NobodyHasHerKey,
}

/// Whether a file may be sealed with the newest key of a space without a second thought.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpaceKeyNow {
    /// Only people who are in the space have it.
    Good,
    /// Somebody who is out has it as well, and this computer cannot make the next one. The servers give him nothing, so a program writes on with
    /// the key that is there and says it.
    OthersHaveIt(NextKeyBy),
    /// As [`KeysNow::NoSignedTime`]. Whether a new key is due, nobody can say now. A program writes on and says it.
    NoSignedTime,
    /// The space belongs to another account, and this person is a guest there. The devices of that account make the keys. A program writes on.
    OfAnotherAccount,
}

/// Who makes the next key of a space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NextKeyBy {
    /// A computer of somebody who manages the space, as soon as it is awake.
    AManager,
    /// Nobody, as long as somebody of another account is in the space: his keys cannot be read here yet.
    NobodyWithAGuest,
}

impl ThisDevice {
    /// Does everything that is due for the account and not for a single space: the next key of this person, the keys of the groups, and the
    /// key of the names for whoever has come in.
    ///
    /// # Errors
    ///
    /// A key could not be made or given to somebody. The next call begins again with what the log says then.
    pub fn keep_keys(&self) -> Result<KeysNow, Fault> {
        let done = match self.keeps_all() {
            Err(Fault::NoPersonKey(NoPersonKey::NotGiven)) if !self.has_another_device()? => {
                Ok(KeysNow::NobodyHasHerKey)
            }
            done => done.map(|()| KeysNow::Good),
        };
        or_no_time(done, KeysNow::NoSignedTime)
    }

    fn has_another_device(&self) -> Result<bool, Fault> {
        let now = self.now()?;
        has_another(&self.team()?.at(now), self.id(), now)
    }

    fn keeps_all(&self) -> Result<(), Fault> {
        self.keeps_own_key()?;
        let mut ent = OsEntropy;
        for _ in 0..TRIES {
            let team = self.team()?;
            let now = self.now()?;
            let opens = self.opens(&team, now)?;
            let lists = TeamJustRead::of(&team, self.own(), now).map_err(Fault::NoNewKey)?;
            let round = block_on(keep_groups(self.client(), &lists, &opens, &mut ent))?;
            match round {
                Ok(Round::Done) => {
                    let names = self.names()?;
                    let given = keep_names(self.client(), &lists, &names, &mut ent);
                    return Ok(block_on(given)??);
                }
                Ok(Round::ReadAgain) => {}
                // Another computer was faster, or the answer got lost. The log says it.
                Err(NotKept::Asked(why)) if may_be_there(&why) => {}
                Err(why) => return Err(why.into()),
            }
        }
        Err(Fault::TooManyTries)
    }

    /// The next key of this person, when somebody who is out has the one of today. Two devices of hers can see that at the same moment. The one that is
    /// slower looks again, and makes none.
    fn keeps_own_key(&self) -> Result<(), Fault> {
        self.changes_by(Sends::New, |team| {
            let now = self.now()?;
            let log = team.at(now);
            if !own_key_is_due(&log, &self.member(&log)?) {
                return Ok(None);
            }
            let (person, stored) = (self.person(team, now)?, BTreeSet::new());
            let inside = self.inside(team, &person, &stored, now)?;
            let next = Renewed::make(&inside, NewWays::AsBefore, &mut OsEntropy)?;
            Ok(Some(next.change().clone()))
        })
    }

    /// Makes the next key of a space when one is due, and gives the newest one to whoever is in the space and does not have it.
    ///
    /// `drive` is the open drive of this space. It knows up to which entry the log of the files was read, and that stands in the entry of the new
    /// key: what somebody writes behind it with the old key does not count.
    ///
    /// # Errors
    ///
    /// The lists cannot be read, or the storage does not answer. That this person cannot make the key is no error, see [`SpaceKeyNow`].
    pub fn keep_keys_of(&self, space: SpaceId, drive: &SpaceDrive) -> Result<SpaceKeyNow, Fault> {
        self.keeps_space(space, &|| drive.read_up_to())
    }

    /// The same. `read_up_to` is called only when a new key is due, so a round over many spaces opens the drives of a few.
    pub(super) fn keeps_space(
        &self,
        space: SpaceId,
        read_up_to: &dyn Fn() -> Result<UpTo, DriveError>,
    ) -> Result<SpaceKeyNow, Fault> {
        or_no_time(
            self.keeps_space_in_time(space, read_up_to),
            SpaceKeyNow::NoSignedTime,
        )
    }

    fn keeps_space_in_time(
        &self,
        space: SpaceId,
        read_up_to: &dyn Fn() -> Result<UpTo, DriveError>,
    ) -> Result<SpaceKeyNow, Fault> {
        let mut ent = OsEntropy;
        let mut how = HowNew::Now;
        let mut refused_for = None;
        for _ in 0..TRIES {
            let seen = self.space(space, how)?;
            how = HowNew::Anew;
            if seen.list.account() != seen.team.account() {
                return Ok(SpaceKeyNow::OfAnotherAccount);
            }
            let restores = Arc::clone(seen.list.restores());
            let now = self.now()?;
            let lists = JustRead::of(&seen.team, &seen.list, restores, self.own(), now);
            let lists = lists.map_err(Fault::NoNewKey)?;
            let is_due = !lists.space_key_due().map_err(Fault::NoNewKey)?.is_empty();
            // Only a new key names a place, so without one nobody looks at the head of the space for it.
            let files = if is_due {
                read_up_to().map_err(Fault::Drive)?
            } else {
                UpTo::Nothing
            };
            // A drive reads no conversation. For those the entry names the end that the servers have.
            let read = ReadSoFar { files, logs: &[] };
            let round = keep_space(self.client(), &lists, &seen.keys, &read, &mut ent);
            match block_on(round)? {
                Ok(Round::Done) if !is_due => return Ok(SpaceKeyNow::Good),
                Ok(Round::Done) => {
                    // This person does not manage the space, or a server knows of a newer key already. When the lists still name the same
                    // key after they were read once more, it is the first.
                    let epoch = seen.list.state().key_epoch();
                    if refused_for == Some(epoch) {
                        return Ok(SpaceKeyNow::OthersHaveIt(NextKeyBy::AManager));
                    }
                    refused_for = Some(epoch);
                }
                Ok(Round::ReadAgain) => {}
                Err(NotKept::Key(NoNewKey::GuestNotRead { .. })) => {
                    return Ok(SpaceKeyNow::OthersHaveIt(NextKeyBy::NobodyWithAGuest))
                }
                Err(NotKept::Asked(why)) if may_be_there(&why) => {}
                Err(why) => return Err(why.into()),
            }
        }
        Err(Fault::TooManyTries)
    }
}

/// Whether somebody who is out has the key of this person.
fn own_key_is_due(log: &TeamState, member: &MemberId) -> bool {
    match log.member_key_now(member) {
        MemberKeyNow::Due(_) => true,
        MemberKeyNow::Good { .. } | MemberKeyNow::NobodyThere => false,
    }
}

/// Whether another device of the same person is in the account, so that it can give her key to this one.
fn has_another(log: &TeamState, me: DeviceId, now: Stamp) -> Result<bool, Fault> {
    let mine = log.device(&me).map(|device| device.member);
    let member = mine.ok_or(Fault::NoPersonKey(NoPersonKey::Log(NoEntry::NotIn)))?;
    let mut hers = log.devices_of(&member);
    Ok(hers.any(|other| other.id != me && other.state.is_active_at(now)))
}

/// Without this, Anna could save nothing for hours: a program calls the functions of this file before it writes, and it stops at a [`Fault`].
fn or_no_time<T>(done: Result<T, Fault>, no_time: T) -> Result<T, Fault> {
    match done {
        Err(
            Fault::NoTime(_)
            | Fault::NotOpened(NoEntry::LogOld)
            | Fault::NoNewKey(
                NoNewKey::ListsOld | NoNewKey::EndsOld | NoNewKey::Team(NoEntry::LogOld),
            ),
        ) => Ok(no_time),
        done => done,
    }
}

#[cfg(test)]
#[path = "keep_test.rs"]
mod keep_test;
