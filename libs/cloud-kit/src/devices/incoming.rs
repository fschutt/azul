//! What visitors have sent to a request of this person ([`super::ask_files`]).
//!
//! ```text
//! let incoming = device.incoming(space, &asked.row)?;
//! for file in incoming.files()? {
//!     let Called::By(name) = incoming.called(&file)? else { continue };        // "IMG 1.jpg"
//!     incoming.keep(&file, drive.files().as_ref(), "Party/", &name, &Quiet)?;   // or: incoming.delete(&file)?
//! }
//! ```
//!
//! **A stranger has sent it.** So nothing is opened, unpacked or shown here, and a file comes into the drive only when a person says so.
//!
//! - Its name can do harm, for example `..\..\start.bat`, or a name with a sign that turns the text around. Such a name goes nowhere. The person
//!   reads what the sender wrote, with marks for what cannot be seen, and the file gets another name ([`Called::Instead`]).
//! - The file is written only where no other one is. A second `offer.pdf` becomes `offer (2).pdf`.
//! - When a folder of this computer gets it from the drive, it has the mark "from the internet" there, like every file that this computer has
//!   not written itself.
//!
//! **The storage is not believed.** Whether the request takes files, how many, and until when stands in the signed list of the space. A file
//! that does not fit it is not lost: it stands in the list with the reason ([`SentFile::doubt`]), and a person decides.
//!
//! **No half files.** A long file comes in pieces, in any order. They are put together while the drive takes them, and the file is there when
//! the last one has gone in. The pieces are deleted after that and never before.

use std::{
    collections::{BTreeMap, VecDeque},
    fmt,
    io::{self, Read},
    iter,
};

use azlin_content::pack::pack_name;
use azlin_linkkit::names::plain;
use azlin_regbase::{DropId, RequestId, Sent};
use azlin_requests::{
    adopt, open, Adopted, Counted, FileState, Head, Joining, Listed, Noted, Opened, Rest,
    SealError, SentName, What, WhyByHand, PIECES_MOST, PIECE_MOST,
};
use azlin_seams::{SpaceId, Stamp};
use azlin_spaces::RequestRow;
use azul_crypto::{kem::KemSecret, Policy};
use azul_storage::{
    beneath::{NameRead, SharedName},
    transfer::ProgressReader,
    Ctl, Drive, DriveError, Precondition,
};

use super::{
    fault::Fault,
    requests::{Came, SpaceRequests},
    this_device::ThisDevice,
};

/// So many pieces wait in the memory for the ones before them. A sender of ours sends them in their order, so mostly there is none. What finds
/// no room is fetched a second time.
const HELD: usize = 4;
/// So many names are tried: `a.txt`, `a (2).txt`, and so on.
const NAMES: usize = 1_000;
/// The most pieces that one order deletes.
const ORDER_MOST: usize = PIECES_MOST as usize;

/// What this module asks the storage. In the program it is [`SpaceRequests`].
pub(super) trait Inbox: Send + Sync {
    fn files(&self, request: RequestId) -> Result<Vec<Came>, Fault>;
    fn read(&self, piece: &Sent) -> Result<Option<Vec<u8>>, Fault>;
    /// Which of them stay all the same.
    fn delete(&self, pieces: &[Sent]) -> Result<Vec<Sent>, Fault>;
}

impl Inbox for SpaceRequests {
    fn files(&self, request: RequestId) -> Result<Vec<Came>, Fault> {
        SpaceRequests::files(self, request)
    }

    fn read(&self, piece: &Sent) -> Result<Option<Vec<u8>>, Fault> {
        SpaceRequests::read(self, piece)
    }

    fn delete(&self, pieces: &[Sent]) -> Result<Vec<Sent>, Fault> {
        SpaceRequests::delete(self, pieces)
    }
}

/// One request, and the key that opens what lies in it.
pub struct Incoming {
    inbox: Box<dyn Inbox>,
    row: RequestRow,
    /// `None`: this computer does not have the key of the space from which it is made.
    secret: Option<KemSecret>,
}

impl fmt::Debug for Incoming {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Incoming({})", self.row.request.request)
    }
}

/// A file that somebody has sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SentFile {
    /// Its number: the one of its first piece.
    pub id: DropId,
    /// When the newest piece came, as the servers say.
    pub at: Stamp,
    /// How many bytes lie there. The file has some fewer, because it is sealed.
    pub size: u64,
    /// Why it does not fit the request. The person reads this before she keeps it. Example: it came after the end.
    pub doubt: Option<WhyByHand>,
    /// All pieces that are said to belong to it, in the order in which they came, the first one of the file before them.
    pieces: Vec<Sent>,
}

/// The name of a file that somebody has sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Called {
    /// The sender has called it so.
    By(SharedName),
    /// The sender's name does harm, or some computer cannot have it.
    Instead {
        /// What he wrote, on one line, with a mark for each sign that cannot be seen. It is there to be read and for nothing else.
        sent: String,
        /// The name that the file gets.
        name: SharedName,
    },
    /// Nobody can say. The person can only delete it, or wait.
    Closed(Unopened),
}

/// Why a piece does not open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unopened {
    /// This computer does not have the key of the request, or not yet.
    NoKey,
    /// The beginning of the file is not there.
    NoBeginning,
    /// The storage lists it and does not give it. Another computer may have taken it a moment ago.
    NotGiven,
    /// The storage gave other bytes than it has listed.
    Changed,
    /// It was sealed for something else, or its bytes are damaged.
    NotForThis,
    /// A newer program sealed it.
    Newer,
    /// What is in it is no file. Example: a mail.
    NoFile,
}

impl fmt::Display for Unopened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Unopened::NoKey => "this computer does not have the key for this file",
            Unopened::NoBeginning => "the beginning of the file is not there",
            Unopened::NotGiven => "the storage does not give this file",
            Unopened::Changed => "the storage gave something else than this file",
            Unopened::NotForThis => "this file does not open with the key of the request",
            Unopened::Newer => "a newer program has sent this file",
            Unopened::NoFile => "this is no file",
        })
    }
}

impl std::error::Error for Unopened {}

/// A file that is in the drive now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    /// Its name in the drive, with its folder.
    pub key: String,
    pub size: u64,
    pub sent: Cleared,
}

/// What became of the sealed pieces in the request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cleared {
    /// They are gone.
    Gone,
    /// The storage keeps them, for example because nothing in this space may be deleted during a lawsuit. The file stays in the list.
    Stays,
    /// The storage did not answer. The person can delete the file in the list later.
    NotNow(Fault),
}

/// Why a file did not get into the drive. It lies in the request as before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotKept {
    Unopened(Unopened),
    /// Pieces are missing. The sender is still sending, or he has stopped.
    NotComplete {
        there: u32,
        /// `None`: the last piece is missing, and it alone says how many there are.
        of: Option<u32>,
    },
    /// A thousand files in this folder have this name already.
    NamesTaken,
    /// The drive did not take it, or the person has stopped it ([`DriveError::Cancelled`]).
    Drive(DriveError),
    /// The storage did not give it.
    Storage(Fault),
}

impl fmt::Display for NotKept {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotKept::Unopened(why) => why.fmt(f),
            NotKept::NotComplete {
                there,
                of: Some(of),
            } => {
                write!(f, "{there} of {of} parts of this file are here")
            }
            NotKept::NotComplete { there, of: None } => {
                write!(
                    f,
                    "{there} parts of this file are here, and not the last one"
                )
            }
            NotKept::NamesTaken => f.write_str("too many files in the folder have this name"),
            NotKept::Drive(why) => why.fmt(f),
            NotKept::Storage(why) => why.fmt(f),
        }
    }
}

impl std::error::Error for NotKept {}

impl From<Fault> for NotKept {
    fn from(why: Fault) -> NotKept {
        NotKept::Storage(why)
    }
}

impl ThisDevice {
    /// What lies in a request of this space. `request` is the row of the signed list ([`super::AskedFor::row`]).
    ///
    /// # Errors
    ///
    /// The keys of the space could not be read.
    pub fn incoming(&self, space: SpaceId, request: &RequestRow) -> Result<Incoming, Fault> {
        let requests = self.requests(space);
        Ok(Incoming {
            secret: requests.secret(request)?,
            inbox: Box::new(requests),
            row: request.clone(),
        })
    }
}

impl Incoming {
    /// The files that lie there, the newest first.
    ///
    /// # Errors
    ///
    /// The storage did not give the whole list.
    pub fn files(&self) -> Result<Vec<SentFile>, Fault> {
        let mut counted = Counted::default();
        let mut files = BTreeMap::<DropId, (Vec<Listed>, Option<WhyByHand>)>::new();
        for Came { listed, signatures } in self.inbox.files(self.row.request.request)? {
            let signed = signatures.as_ref();
            // The log of the orders is read by managers alone, so nobody says here that a file was seen to before. When a server brings
            // back an old one, the person sees it once more.
            let doubt = match adopt(Some(&self.row), counted, Noted::No, &listed, signed) {
                Adopted::TakeIn(with_it) => {
                    counted = with_it;
                    None
                }
                Adopted::DeleteAgain => None,
                Adopted::ByHand(why) => Some(why),
            };
            let id = listed.first.unwrap_or(listed.sent.drop);
            let (pieces, doubts) = files.entry(id).or_default();
            pieces.push(listed);
            *doubts = doubts.or(doubt);
        }
        let files = files.into_iter();
        let mut files: Vec<SentFile> = files
            .map(|(id, (pieces, doubt))| file_of(id, pieces, doubt))
            .collect();
        files.sort_by_key(|file| std::cmp::Reverse(file.at));
        Ok(files)
    }

    /// What a file is called. The name lies sealed in its first piece, so this fetches up to 4 MiB. It is the same each time.
    ///
    /// # Errors
    ///
    /// The storage did not answer.
    pub fn called(&self, file: &SentFile) -> Result<Called, Fault> {
        Ok(match self.beginning(file)? {
            Err(why) => Called::Closed(why),
            Ok((_, opened)) => match &opened.head {
                Head::First {
                    what: What::File { name },
                    ..
                } => named(name),
                Head::First {
                    what: What::Mail(_),
                    ..
                }
                | Head::Next { .. } => Called::Closed(Unopened::NoFile),
            },
        })
    }

    /// Writes a file into a folder of a drive, and deletes it from the request afterwards. `folder` is empty or ends in `/`. When the folder has a
    /// file `name` already, this one gets a number, and [`Kept::key`] says which.
    ///
    /// `ctl` hears how far it is, and stops it.
    ///
    /// # Errors
    ///
    /// See [`NotKept`]. Nothing was written, and the file lies in the request as before.
    pub fn keep(
        &self,
        file: &SentFile,
        into: &dyn Drive,
        folder: &str,
        name: &SharedName,
        ctl: &dyn Ctl,
    ) -> Result<Kept, NotKept> {
        for name in plain(iter::repeat_n(name.as_str(), NAMES)) {
            let key = format!("{folder}{name}");
            // The question before a long file goes up. What counts is the condition below: somebody can take the name meanwhile.
            match into.head(&key) {
                Ok(_) => continue,
                Err(DriveError::NotFound { .. }) => {}
                Err(why) => return Err(NotKept::Drive(why)),
            }
            let mut whole = self.whole(file)?;
            let mut body = ProgressReader::new(&mut whole, ctl);
            let written = into.put_from_if(&key, &mut body, &Precondition::Absent);
            match (written, whole.why) {
                (Ok(_), _) => {
                    return Ok(Kept {
                        key,
                        size: whole.given,
                        sent: self.delete(file).unwrap_or_else(Cleared::NotNow),
                    })
                }
                // To the drive this was a file that could not be read.
                (Err(_), Some(why)) => return Err(why),
                (Err(DriveError::Conflict { .. }), None) => {}
                (Err(why), None) => return Err(NotKept::Drive(why)),
            }
        }
        Err(NotKept::NamesTaken)
    }

    /// Deletes a file with everything that is said to belong to it. Nobody gets it back.
    ///
    /// # Errors
    ///
    /// The storage did not answer. Some of the pieces may be gone; the same call again deletes the others.
    pub fn delete(&self, file: &SentFile) -> Result<Cleared, Fault> {
        let mut cleared = Cleared::Gone;
        for pieces in file.pieces.chunks(ORDER_MOST) {
            if !self.inbox.delete(pieces)?.is_empty() {
                cleared = Cleared::Stays;
            }
        }
        Ok(cleared)
    }

    fn open(&self, piece: &Sent) -> Result<Result<Opened, Unopened>, Fault> {
        let Some(secret) = &self.secret else {
            return Ok(Err(Unopened::NoKey));
        };
        let Some(sealed) = self.inbox.read(piece)? else {
            return Ok(Err(Unopened::NotGiven));
        };
        if pack_name(&sealed) != piece.hash {
            return Ok(Err(Unopened::Changed));
        }
        let about = (&piece.request, &piece.drop);
        Ok(
            open(&Policy::strongest(), secret, about, &sealed).map_err(|why| match why {
                SealError::NotOpened | SealError::OtherKey | SealError::NotSealed => {
                    Unopened::NotForThis
                }
                SealError::Newer => Unopened::Newer,
                SealError::NoFile | SealError::TooLong => Unopened::NoFile,
            }),
        )
    }

    /// The first piece of a file.
    fn beginning(&self, file: &SentFile) -> Result<Result<(Sent, Opened), Unopened>, Fault> {
        match file.pieces.first().filter(|piece| piece.drop == file.id) {
            Some(first) => Ok(self.open(first)?.map(|opened| (*first, opened))),
            None => Ok(Err(Unopened::NoBeginning)),
        }
    }

    fn whole(&self, file: &SentFile) -> Result<Whole<'_>, NotKept> {
        let (_, now) = self.beginning(file)?.map_err(NotKept::Unopened)?;
        match &now.head {
            Head::First {
                what: What::File { .. },
                ..
            } => {}
            Head::First {
                what: What::Mail(_),
                ..
            }
            | Head::Next { .. } => return Err(NotKept::Unopened(Unopened::NoFile)),
        }
        let joining = Joining::begin(file.id, &now.head, now.contents());
        Ok(Whole {
            from: self,
            joining: joining.map_err(|_| NotKept::Unopened(Unopened::NoFile))?,
            unread: file.pieces.iter().skip(1).copied().collect(),
            places: BTreeMap::new(),
            held: BTreeMap::new(),
            number: 1,
            last: is_last(&now.head).then_some(1),
            now,
            at: 0,
            lacks: None,
            given: 0,
            why: None,
        })
    }
}

fn file_of(id: DropId, mut pieces: Vec<Listed>, doubt: Option<WhyByHand>) -> SentFile {
    pieces.sort_by_key(|piece| (piece.sent.drop != id, piece.at));
    let newest = pieces.iter().map(|piece| piece.at).max();
    SentFile {
        id,
        at: newest.unwrap_or(Stamp::from_secs(0)),
        size: pieces
            .iter()
            .fold(0, |sum, piece| sum.saturating_add(piece.sent.length)),
        doubt,
        pieces: pieces.into_iter().map(|piece| piece.sent).collect(),
    }
}

/// The name for a file. What a computer of any kind can have, and what no program takes for something of its own, stays as it is.
fn named(sent: &SentName) -> Called {
    let read = SharedName::read(sent.as_sent());
    let (shown, text) = match &read {
        NameRead::Good(name) => (name.shown(), name.as_str().to_string()),
        // Its slashes are no folders: a visitor sends files, and says nothing about where they go.
        NameRead::Bad(bad) => {
            let text = String::from_utf8_lossy(sent.as_sent());
            (bad.shown.clone(), text.replace(['/', '\\'], "_"))
        }
    };
    let name = plain(iter::once(text.as_str())).into_iter().next();
    match (read, name.map(|name| SharedName::new(&name))) {
        (NameRead::Good(good), Some(Ok(name))) if good == name => Called::By(name),
        (NameRead::Good(_) | NameRead::Bad(_), Some(Ok(name))) => {
            Called::Instead { sent: shown, name }
        }
        (NameRead::Good(_) | NameRead::Bad(_), Some(Err(_)) | None) => {
            Called::Closed(Unopened::NoFile)
        }
    }
}

fn is_last(head: &Head) -> bool {
    match head {
        Head::First { more: None, .. }
        | Head::Next {
            rest: Rest::Last, ..
        } => true,
        Head::First { more: Some(_), .. }
        | Head::Next {
            rest: Rest::More, ..
        } => false,
    }
}

/// A file while it is put together, for whoever reads it from its beginning to its end. A film does not have to fit into the memory.
struct Whole<'a> {
    from: &'a Incoming,
    joining: Joining,
    /// The pieces of which nobody knows yet where in the file they belong.
    unread: VecDeque<Sent>,
    /// Those of which this is known, by their number. The first one is number 1.
    places: BTreeMap<u32, Sent>,
    /// Some of them, opened already.
    held: BTreeMap<u32, Opened>,
    /// The piece that is read now, its number, and how much of it was read.
    now: Opened,
    number: u32,
    at: usize,
    /// The number of the last piece, when it is known.
    last: Option<u32>,
    /// Why the first piece that did not open did not. A file that is whole without it does not need it.
    lacks: Option<Unopened>,
    /// So many bytes were read.
    given: u64,
    /// Why it cannot be read to its end. A reader can only say that it failed.
    why: Option<NotKept>,
}

impl Whole<'_> {
    /// Goes on with the next piece. `false`: the file has ended.
    fn turns(&mut self) -> Result<bool, NotKept> {
        if self.last == Some(self.number) {
            return Ok(false);
        }
        let next = self.number.saturating_add(1);
        self.now = match self.held.remove(&next) {
            Some(opened) => opened,
            None => self.fetch(next)?,
        };
        (self.number, self.at) = (next, 0);
        Ok(true)
    }

    /// The piece with this number. The others that come before it get their places.
    fn fetch(&mut self, wanted: u32) -> Result<Opened, NotKept> {
        if let Some(piece) = self.places.get(&wanted) {
            return self.from.open(piece)?.map_err(NotKept::Unopened);
        }
        while let Some(piece) = self.unread.pop_front() {
            let opened = match self.from.open(&piece)? {
                Ok(opened) => opened,
                Err(why) => {
                    self.lacks.get_or_insert(why);
                    continue;
                }
            };
            // A piece that somebody else has put beside them. The file is made of the others.
            let Ok(begins) = self.joining.piece(&opened.head, opened.contents()) else {
                continue;
            };
            let before = u32::try_from(begins / PIECE_MOST as u64).unwrap_or(PIECES_MOST);
            let number = before.saturating_add(1);
            if is_last(&opened.head) {
                self.last = Some(number);
            }
            if number == wanted {
                return Ok(opened);
            }
            self.places.insert(number, piece);
            if self.held.len() < HELD {
                self.held.insert(number, opened);
            }
        }
        Err(match (self.lacks, self.joining.state()) {
            (Some(why), _) => NotKept::Unopened(why),
            (None, FileState::NotComplete { there, of }) => NotKept::NotComplete { there, of },
            // It is whole, so each number up to the last one has its place, and this one is behind it.
            (None, FileState::Whole) => NotKept::Unopened(Unopened::NoFile),
        })
    }
}

impl Read for Whole<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        loop {
            let mut rest = self.now.contents().get(self.at..).unwrap_or_default();
            if !rest.is_empty() || out.is_empty() {
                let read = rest.read(out)?;
                self.at += read;
                self.given = self.given.saturating_add(read as u64);
                return Ok(read);
            }
            match self.turns() {
                Ok(true) => {}
                Ok(false) => return Ok(0),
                Err(why) => {
                    let said = io::Error::other(why.to_string());
                    self.why = Some(why);
                    return Err(said);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "incoming_test.rs"]
mod tests;
