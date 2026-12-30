//! The signed lists and the keys of a space, for its drive.
//!
//! The drive asks before every look at the head of the space who may write in it, and for the key of each object that it opens. The lists are
//! read anew every five minutes. They are read at once when an entry names a writer, or an object a key, that they do not have: Bob's new
//! computer writes a file two minutes after it was let in, and Anna's window does not show "somebody unknown has written" for three minutes.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use azlin_client::signed_in::{NoSpaceKey, Who};
use azlin_content::pack::SealKey;
use azlin_keys::strong::space::SpaceKey;
use azlin_known::{Read, Why};
use azlin_seams::{Epoch, SpaceId};
use azlin_space_log::{Author, Home, KeyChange, Members, Position, Writer};
use azul_storage::DriveError;

use super::{
    fault::Fault,
    this_device::{HowNew, SpaceSeen, ThisDevice},
};
use crate::space::{Keys, Lists, ListsNow};

/// What the drive of one space asks this computer.
pub(super) struct SpaceReads {
    device: ThisDevice,
    space: SpaceId,
    /// Something was asked for that the lists do not have.
    behind: Arc<AtomicBool>,
}

impl SpaceReads {
    pub(super) fn new(device: ThisDevice, space: SpaceId) -> SpaceReads {
        SpaceReads {
            device,
            space,
            behind: Arc::new(AtomicBool::new(false)),
        }
    }

    fn seen(&self) -> Result<Arc<SpaceSeen>, Fault> {
        let how = if self.behind.load(Ordering::Acquire) {
            HowNew::Now
        } else {
            HowNew::Minutes
        };
        let seen = self.device.space(self.space, how)?;
        if how == HowNew::Now {
            self.behind.store(false, Ordering::Release);
        }
        Ok(seen)
    }

    /// The lists, and who may write by them now.
    fn who(&self) -> Result<(Arc<SpaceSeen>, Who), Fault> {
        let seen = self.seen()?;
        if let Ok(who) = seen.who(self.device.now()?) {
            return Ok((seen, who));
        }
        // The time of an order has come that waited, and these lists were read before. Newer ones say whether it counts.
        self.behind.store(true, Ordering::Release);
        let seen = self.seen()?;
        let who = seen.who(self.device.now()?);
        if who.is_err() {
            self.behind.store(true, Ordering::Release);
        }
        Ok((seen, who?))
    }
}

impl Lists for SpaceReads {
    fn now(&self) -> Result<ListsNow, DriveError> {
        self.device.ready()?;
        let (seen, who) = self.who()?;
        let ends = (seen.list.place(), seen.team.place());
        let (Some(space_chain), Some(team_log)) = ends else {
            return Err(DriveError::Transport(
                "the lists of the space are empty".to_string(),
            ));
        };
        let own = self.device.own();
        let author = Author {
            home: Home::Here,
            member: self.device.member(who.team())?,
            device: own.id(),
            signer: own.public().signer().id(),
        };
        Ok(ListsNow {
            account: seen.team.account(),
            members: Arc::new(Watched {
                who,
                behind: Arc::clone(&self.behind),
            }),
            position: Position {
                space_chain: space_chain.seq,
                team_log: team_log.seq,
            },
            author,
        })
    }
}

impl Keys for SpaceReads {
    fn newest(&self) -> Result<SealKey, DriveError> {
        let seen = self.seen()?;
        seen.keys.newest().map(sealing).map_err(|why| {
            self.behind.store(true, Ordering::Release);
            let says = why.to_string();
            match why {
                // Another device of a manager seals it for this person as soon as it is awake.
                NoSpaceKey::NoneNamed | NoSpaceKey::NotGiven { .. } => DriveError::Transport(says),
                NoSpaceKey::WrongInside { .. } => DriveError::Denied { message: says },
            }
        })
    }

    fn numbered(&self, epoch: Epoch) -> Read<SealKey> {
        let look = || match self.seen() {
            Ok(seen) => seen.keys.numbered(epoch).map(sealing),
            Err(_the_storage_is_silent) => Read::NotKnown(Why::NoAnswer),
        };
        match look() {
            Read::NotThere => {
                // The key can be newer than the lists.
                self.behind.store(true, Ordering::Release);
                look()
            }
            said => said,
        }
    }
}

/// The part of the key that seals objects.
fn sealing(key: &SpaceKey) -> SealKey {
    SealKey {
        epoch: key.epoch,
        key: key.k_seal(),
    }
}

/// The lists, which notice when they are asked about somebody whom they do not know.
struct Watched {
    who: Who,
    behind: Arc<AtomicBool>,
}

impl Members for Watched {
    fn writer(&self, author: &Author, at: &Position) -> Read<Writer> {
        let said = self.who.writer(author, at);
        match &said {
            Read::NotThere | Read::NotKnown(_) => self.behind.store(true, Ordering::Release),
            Read::Known(_) => {}
        }
        said
    }

    fn key_changes(&self) -> Read<&[KeyChange]> {
        self.who.key_changes()
    }
}
