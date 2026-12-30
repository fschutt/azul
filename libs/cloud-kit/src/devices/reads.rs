//! The signed lists and the keys of a space, for its drive.
//!
//! The drive asks before every look at the head of the space who may write in it, and for the key of each object that it opens. The lists are
//! read anew every five minutes. They are read at once when an entry names a writer, or an object a key, that they do not have: Bob's new
//! computer writes a file two minutes after it was let in, and Anna's window does not show "somebody unknown has written" for three minutes.
//!
//! Carol, a guest, is in the log of another company, which this computer may not read. When a file of hers comes, the servers show who she is
//! before the next look.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    time::{Duration, Instant},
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
    this_device::{HowNew, SpaceSeen, ThisDevice, LISTS_LAST},
};
use crate::space::{Keys, Lists, ListsNow};

/// The most entries of guests that wait for an answer. Somebody who makes up ten thousand files, each from another computer, does not stop the
/// drive for an hour.
const GUESTS_MOST: usize = 256;
/// So long nobody is asked about the same entry again. A server that shows nothing useful is not asked at each look.
const ASKED_AGAIN: Duration = LISTS_LAST;

/// What the lists were asked for and did not have.
#[derive(Default)]
struct Gaps {
    /// The lists or the keys may be older than what was asked for.
    behind: AtomicBool,
    guests: Mutex<Vec<Guest>>,
}

/// An entry by somebody of another account whom nobody has shown yet.
struct Guest {
    author: Author,
    at: Position,
    /// When the servers were asked about him.
    asked: Option<Instant>,
}

impl Gaps {
    fn lists_are_old(&self) {
        self.behind.store(true, Ordering::Release);
    }

    fn guests(&self) -> MutexGuard<'_, Vec<Guest>> {
        // One entry more or less is a question more or less.
        self.guests.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Nobody can say whether this author might write.
    fn does_not_know(&self, author: &Author, at: &Position) {
        match author.home {
            Home::Here => self.lists_are_old(),
            Home::Elsewhere { .. } => {
                let mut guests = self.guests();
                let mut noted = guests.iter();
                if noted.any(|guest| guest.author == *author && guest.at == *at) {
                    return;
                }
                if guests.len() < GUESTS_MOST {
                    guests.push(Guest {
                        author: *author,
                        at: *at,
                        asked: None,
                    });
                }
                // He may have been let in since the lists were read.
                self.lists_are_old();
            }
        }
    }

    /// Whom to ask about at `now`. Whoever was asked about five minutes ago is forgotten. When an entry of his is still not known, he comes
    /// back.
    fn to_ask(&self, now: Instant) -> Vec<(Author, Position)> {
        let mut guests = self.guests();
        guests.retain(|guest| {
            let asked = guest.asked.map(|then| now.saturating_duration_since(then));
            asked.is_none_or(|since| since < ASKED_AGAIN)
        });
        let new = guests.iter_mut().filter(|guest| guest.asked.is_none());
        new.map(|guest| {
            guest.asked = Some(now);
            (guest.author, guest.at)
        })
        .collect()
    }

    /// No server has answered, so everybody is asked about at the next look.
    fn had_no_answer(&self) {
        for guest in self.guests().iter_mut() {
            guest.asked = None;
        }
    }
}

/// What the drive of one space asks this computer.
pub(super) struct SpaceReads {
    device: ThisDevice,
    space: SpaceId,
    gaps: Arc<Gaps>,
}

impl SpaceReads {
    pub(super) fn new(device: ThisDevice, space: SpaceId) -> SpaceReads {
        SpaceReads {
            device,
            space,
            gaps: Arc::default(),
        }
    }

    fn seen(&self) -> Result<Arc<SpaceSeen>, Fault> {
        let how = if self.gaps.behind.load(Ordering::Acquire) {
            HowNew::Now
        } else {
            HowNew::Minutes
        };
        let seen = self.device.space(self.space, how)?;
        if how == HowNew::Now {
            self.gaps.behind.store(false, Ordering::Release);
        }
        Ok(seen)
    }

    /// The lists, and who may write by them now. They know the guests as far as the servers have shown them.
    fn who(&self) -> Result<(Arc<SpaceSeen>, Who), Fault> {
        let (seen, who) = self.who_by_the_lists()?;
        let ask = self.gaps.to_ask(Instant::now());
        if ask.is_empty() {
            return Ok((seen, who));
        }
        let seen = self.device.guests(&seen, &ask).inspect_err(|why| {
            if matches!(why, Fault::NoAnswer(_)) {
                self.gaps.had_no_answer();
            }
        })?;
        let who = seen.who(self.device.now()?)?;
        Ok((seen, who))
    }

    fn who_by_the_lists(&self) -> Result<(Arc<SpaceSeen>, Who), Fault> {
        let seen = self.seen()?;
        if let Ok(who) = seen.who(self.device.now()?) {
            return Ok((seen, who));
        }
        // The time of an order has come that waited, and these lists were read before. Newer ones say whether it counts.
        self.gaps.lists_are_old();
        let seen = self.seen()?;
        let who = seen.who(self.device.now()?);
        if who.is_err() {
            self.gaps.lists_are_old();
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
                gaps: Arc::clone(&self.gaps),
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
            self.gaps.lists_are_old();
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
                self.gaps.lists_are_old();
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
    gaps: Arc<Gaps>,
}

impl Members for Watched {
    fn writer(&self, author: &Author, at: &Position) -> Read<Writer> {
        let said = self.who.writer(author, at);
        match &said {
            Read::NotThere | Read::NotKnown(_) => self.gaps.does_not_know(author, at),
            Read::Known(_) => {}
        }
        said
    }

    fn key_changes(&self) -> Read<&[KeyChange]> {
        self.who.key_changes()
    }
}

#[cfg(test)]
#[path = "reads_test.rs"]
mod tests;
