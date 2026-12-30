//! New keys where one is due, and the newest keys for everybody who does not have them yet.
//!
//! Example: Anna takes Bob out of "Plans". From that moment on the servers give him nothing more. He still has the key of the space, though,
//! and a server that somebody has broken into could give him the next files. So the next computer of a manager that is awake makes a new key,
//! and everybody who is in the space gets it.
//!
//! A program calls this before it writes, and once in each round of its work. When there is something to do for other people as well, and it
//! was another computer that took somebody out, a program in the background first waits for `azlin_client::new_keys::wait_first`. Otherwise
//! all computers of a company would make the same key at the same moment.
//!
//! | step | when |
//! |---|---|
//! | the next key of the person of this computer | a device of hers was taken out, so somebody else may have the one from before |
//! | the keys of the groups | somebody is out of a group, or somebody in it does not have its key yet |
//! | the key of the names | somebody has come into the account, and sees numbers in place of names until then |
//! | the key of a space | the same as for a group |

use std::sync::Arc;

use azlin_chain::Restores;
use azlin_client::{
    enroll::{NewWays, Renewed},
    new_keys::{
        keep_groups, keep_space,
        names::{keep_names, read_names, Names},
        JustRead, NoNewKey, NotKept, Round, TeamJustRead,
    },
};
use azlin_seams::{OsEntropy, SpaceId};
use azlin_space_log::UpTo;
use azlin_teamlog::MemberKeyNow;
use azul_storage::runtime::block_on;

use super::{
    change::{may_be_there, Sends, TRIES},
    fault::Fault,
    this_device::{HowNew, ThisDevice},
};
use crate::space::SpaceDrive;

/// Whether a file may be sealed with the newest key of a space without a second thought.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpaceKeyNow {
    /// Only people who are in the space have it.
    Good,
    /// Somebody who is out has it as well, and this computer cannot make the next one. The servers give him nothing, so a program writes on with
    /// the key that is there and says it.
    OthersHaveIt(NextKeyBy),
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
    /// The names of the people, the devices and the groups of the account. One that is missing has not been sealed, or nobody has given this
    /// person the key of the names yet. The program shows the first digits of the number then.
    ///
    /// # Errors
    ///
    /// The storage did not answer.
    pub fn names(&self) -> Result<Names, Fault> {
        let team = self.team()?;
        let now = self.now()?;
        let opens = self.opens(&team, now)?;
        self.asked(|| Ok(block_on(read_names(self.client(), &team, &opens, now))??))
    }

    /// Does everything that is due for the account and not for a single space: the next key of this person, the keys of the groups, and the
    /// key of the names for whoever has come in.
    ///
    /// # Errors
    ///
    /// A key could not be made or given to somebody. The next call begins again with what the log says then.
    pub fn keep_keys(&self) -> Result<(), Fault> {
        self.keeps_own_key()?;
        for _ in 0..TRIES {
            let team = self.team()?;
            let now = self.now()?;
            let opens = self.opens(&team, now)?;
            let lists = TeamJustRead::of(&team, self.own(), now).map_err(Fault::NoNewKey)?;
            let round = block_on(keep_groups(self.client(), &lists, &opens, &mut OsEntropy))?;
            match round {
                Ok(Round::Done) => {
                    let names = block_on(read_names(self.client(), &team, &opens, now))??;
                    let given = keep_names(self.client(), &lists, &names, &mut OsEntropy);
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

    /// The next key of this person, when somebody who is out has the one of today.
    fn keeps_own_key(&self) -> Result<(), Fault> {
        let team = self.team()?.at(self.now()?);
        match team.member_key_now(&self.member(&team)?) {
            MemberKeyNow::Good { .. } | MemberKeyNow::NobodyThere => Ok(()),
            MemberKeyNow::Due(_) => self.changes(Sends::New, |inside, _team| {
                let next = Renewed::make(inside, NewWays::AsBefore, &mut OsEntropy)?;
                Ok(next.change().clone())
            }),
        }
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
        let mut how = HowNew::Now;
        let mut refused_for = None;
        for _ in 0..TRIES {
            let seen = self.space(space, how)?;
            how = HowNew::Anew;
            let restores = Arc::new(Restores::new());
            let now = self.now()?;
            let lists = JustRead::of(&seen.team, &seen.list, restores, self.own(), now);
            let lists = lists.map_err(Fault::NoNewKey)?;
            let is_due = !lists.space_key_due().map_err(Fault::NoNewKey)?.is_empty();
            // Only a new key names a place, so without one nobody looks at the head of the space for it.
            let after = if is_due {
                drive.read_up_to().map_err(Fault::Drive)?
            } else {
                UpTo::Nothing
            };
            let round = keep_space(self.client(), &lists, &seen.keys, after, &mut OsEntropy);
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
