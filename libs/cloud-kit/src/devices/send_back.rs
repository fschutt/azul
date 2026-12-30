//! Sending a file to whoever made a link.
//!
//! Example: Anna's link shows an offer and takes files. Ben signs the offer and sends it back. The file is sealed here with the key that Anna
//! has put into her link, so the storage cannot read it, and Ben cannot read what others have sent.
//!
//! A file goes up in pieces of at most 4 MiB ([`azlin_requests`]). It counts for Anna only when all of them are there, so a transfer that breaks
//! off leaves nothing half in her folder. The storage does not hear who the sender is, also when he is signed in.

use std::{
    fmt,
    io::{self, Read},
    sync::atomic::Ordering,
};

use azlin_client::NotDone;
use azlin_content::pack::pack_name;
use azlin_linkkit::request::{SendBack, SendTo};
use azlin_regbase::DropId;
use azlin_requests::{seal, Head, Rest, SealError, Sending, SentName, What, PIECE_MOST};
use azlin_seams::{Entropy, OsEntropy};
use azlin_wire::{
    values::{ObjectLength, Setting},
    verbs::{Dropped, RequestUpload},
};
use azul_crypto::{rng::OsRng, Policy};
use azul_storage::crypto::Zeroizing;

use super::link_visit::LinkVisit;

/// How often another id is drawn when the request has a file with it already. With 128 random bits it happens to nobody.
const IDS: usize = 3;

/// Why a file did not reach whoever made the link.
#[derive(Debug)]
pub enum NotSent {
    /// The link takes no files.
    TakesNone,
    /// The link names a key that does not come from whoever made it. Somebody else could read what is sent there.
    WrongKey,
    /// The link, or its request, has ended.
    Over,
    /// The request has as many files, or as many bytes, as it takes.
    Full,
    /// The request takes files from one sender only.
    OtherSender,
    /// Whoever takes the files in has thrown the first piece away while the others were on their way.
    Gone,
    /// The name is longer than 255 bytes, or the file longer than 1000 pieces.
    TooLong,
    /// The computer gave no random bytes.
    NotSealed,
    /// The file could not be read.
    Disk(io::Error),
    /// The storage did not take it.
    Storage(NotDone),
    /// The person has stopped it.
    Cancelled,
}

impl fmt::Display for NotSent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotSent::TakesNone => f.write_str("this link takes no files"),
            NotSent::WrongKey => {
                f.write_str("the key for sending files does not come from whoever made the link")
            }
            NotSent::Over => f.write_str("this link takes no files any more"),
            NotSent::Full => f.write_str("as many files as this link takes were sent already"),
            NotSent::OtherSender => f.write_str("this link takes files from somebody else"),
            NotSent::Gone => {
                f.write_str("the beginning of the file is not there any more; send it again")
            }
            NotSent::TooLong => f.write_str("the name or the file is too long"),
            NotSent::NotSealed => f.write_str("the file could not be sealed"),
            NotSent::Disk(why) => why.fmt(f),
            NotSent::Storage(why) => why.fmt(f),
            NotSent::Cancelled => f.write_str("stopped"),
        }
    }
}

impl std::error::Error for NotSent {}

impl From<SealError> for NotSent {
    fn from(why: SealError) -> NotSent {
        match why {
            SealError::TooLong => NotSent::TooLong,
            // The others are errors of opening.
            SealError::NotSealed
            | SealError::NotOpened
            | SealError::OtherKey
            | SealError::Newer
            | SealError::NoFile => {
                NotSent::NotSealed
            }
        }
    }
}

impl From<io::Error> for NotSent {
    fn from(why: io::Error) -> NotSent {
        NotSent::Disk(why)
    }
}

impl LinkVisit {
    /// Sends a file to whoever made the link: while the files are shown, or to ask to be let in. `name` is what he sees.
    ///
    /// # Errors
    ///
    /// See [`NotSent`]. Pieces that went up before the error are thrown away by the device that takes files in.
    pub fn send(&mut self, name: &str, file: &mut dyn Read) -> Result<(), NotSent> {
        let to = match self
            .files()
            .map_or_else(|| self.request(), |files| &files.request)
        {
            SendBack::To(to) => SendTo::clone(to),
            SendBack::No => return Err(NotSent::TakesNone),
            SendBack::Broken => return Err(NotSent::WrongKey),
        };
        let what = What::File {
            name: SentName::new(name)?,
        };
        let mut now = piece_of(file)?;
        let mut after = next_after(&now, file)?;
        if after.is_empty() {
            let head = Head::First { what, more: None };
            return self.put(&to, None, &head, &now).map(|_first| ());
        }
        let (first, mut going) = self.begin(&to, what, &now)?;
        while let Some(sending) = going {
            now = after;
            after = next_after(&now, file)?;
            let rest = if after.is_empty() {
                Rest::Last
            } else {
                Rest::More
            };
            let (head, next) = sending.piece(rest)?;
            self.put(&to, Some(first), &head, &now)?;
            going = next;
        }
        Ok(())
    }

    /// The first piece of a file that has more than one. The later ones name it, so its id cannot be drawn anew behind them.
    fn begin(
        &mut self,
        to: &SendTo,
        what: What,
        contents: &[u8],
    ) -> Result<(DropId, Option<Sending>), NotSent> {
        for _ in 0..IDS {
            let drop = draw()?;
            let (head, sending) = Sending::begin(drop, what.clone(), &mut OsRng)?;
            match self.put_as(to, drop, None, &head, contents)? {
                Put::There => return Ok((drop, Some(sending))),
                Put::IdTaken => {}
            }
        }
        Err(NotSent::NotSealed)
    }

    /// One piece, or the whole file.
    fn put(
        &mut self,
        to: &SendTo,
        first: Option<DropId>,
        head: &Head,
        contents: &[u8],
    ) -> Result<DropId, NotSent> {
        for _ in 0..IDS {
            let drop = draw()?;
            match self.put_as(to, drop, first, head, contents)? {
                Put::There => return Ok(drop),
                Put::IdTaken => {}
            }
        }
        Err(NotSent::NotSealed)
    }

    fn put_as(
        &mut self,
        to: &SendTo,
        drop: DropId,
        first: Option<DropId>,
        head: &Head,
        contents: &[u8],
    ) -> Result<Put, NotSent> {
        if self.is_stopped() {
            return Err(NotSent::Cancelled);
        }
        let about = (&to.request, &drop);
        let sealed = seal(
            &Policy::strongest(),
            &to.key,
            about,
            head,
            contents,
            &mut OsRng,
        )?;
        let ask = RequestUpload {
            request: to.request,
            drop,
            length: ObjectLength::new(sealed.len() as u64).ok_or(NotSent::TooLong)?,
            hash: pack_name(&sealed),
            sender: Setting::Unset,
            first: first.map_or(Setting::Unset, Setting::Is),
        };
        match self.ways().send(ask, sealed) {
            // Somebody who has read it already has it.
            Ok(Dropped::Now { .. } | Dropped::Already { .. } | Dropped::TakenOut) => Ok(Put::There),
            Ok(Dropped::IdTaken) => Ok(Put::IdTaken),
            Ok(Dropped::NoFirst) => Err(NotSent::Gone),
            Ok(Dropped::Over) => Err(NotSent::Over),
            Ok(Dropped::TooManyFiles | Dropped::TooManyBytes) => Err(NotSent::Full),
            Ok(Dropped::OtherSender) => Err(NotSent::OtherSender),
            Err(_) if self.is_stopped() => Err(NotSent::Cancelled),
            Err(why) => Err(NotSent::Storage(why)),
        }
    }

    fn is_stopped(&self) -> bool {
        self.stop_sign().load(Ordering::SeqCst)
    }
}

/// What became of a piece.
enum Put {
    There,
    /// Another file of the request has the id that was drawn.
    IdTaken,
}

fn draw() -> Result<DropId, NotSent> {
    let mut id = [0; 16];
    OsEntropy.fill(&mut id).map_err(|_| NotSent::NotSealed)?;
    Ok(DropId::from_bytes(id))
}

/// The next piece of the file. A shorter one is the last, and an empty one says that the file has ended.
fn piece_of(file: &mut dyn Read) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut piece = Zeroizing::new(Vec::with_capacity(PIECE_MOST));
    file.take(PIECE_MOST as u64).read_to_end(&mut piece)?;
    Ok(piece)
}

/// What follows `before`. Only a full piece can have something behind it.
fn next_after(before: &[u8], file: &mut dyn Read) -> io::Result<Zeroizing<Vec<u8>>> {
    if before.len() < PIECE_MOST {
        return Ok(Zeroizing::default());
    }
    piece_of(file)
}

#[cfg(test)]
#[path = "send_back_test.rs"]
mod tests;
