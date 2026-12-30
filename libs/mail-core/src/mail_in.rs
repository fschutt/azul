//! Takes in the mails that a mail server put into the request of a space.
//!
//! ```text
//! mail server --- seals to the key of the request, signs ---> request --- this module ---> mail/Inbox/....eml
//! ```
//!
//! The server of `anna@example.org` has no key of Anna's space. It seals each mail to the key of a request and puts it there, a long
//! one in pieces of 4 MiB. Anna's computer opens them, writes the mail into the encrypted drive, and deletes the pieces. Until then
//! the mail is in no folder, so nobody sees half of one.
//!
//! **The storage is not believed.** Its list says what lies in the request. Each piece in it has the signature of the mail server, and
//! the signed list of the space names the one key that counts ([`azlin_requests::adopt()`]). So a storage that was taken over can hide
//! a mail. It cannot put one into the inbox.
//!
//! **Nothing gets lost.** The pieces of a mail are deleted when the drive has the mail, and never before. A mail that does not open, or
//! that lacks a piece, stays in the request, and the caller hears why ([`Stay`]).
//!
//! **A mail comes once.** Its name in the drive is made from its time and its bytes. When this computer stops between writing and
//! deleting, the next pass finds the name taken, writes nothing, and deletes the pieces.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use azlin_content::pack::pack_name;
use azlin_regbase::{DropId, LeaderTime, SealPublic, Sent, SignatureSet, SignerId, SignerPublic};
use azlin_requests::{
    adopt, open, Adopted, Counted, FileState, Folder, Head, Joining, Listed, Mail, Noted, Opened, SealError, What, WhyByHand, PIECES_MOST,
};
use azlin_spaces::RequestRow;
use azul_crypto::{kem::KemSecret, seal::suite_of, KeyId, Policy};
use azul_storage::{
    crypto::{
        drops::{DropFolder, Dropped},
        Zeroizing,
    },
    Drive, DriveError,
};

use crate::mail_drive::file_drop;

/// The most pieces of one mail, so 128 MiB. The mail server takes none over 64 MiB. A mail is joined in memory, and the storage says
/// which pieces belong together before anybody has opened one.
const MAIL_PIECES_MOST: usize = 32;
/// The most pieces that one order deletes.
const ORDER_MOST: usize = PIECES_MOST as usize;
/// The pieces of a mail come one after the other. When no other one has come after this time, a person hears that some are missing.
const PIECES_COME_WITHIN: Duration = Duration::from_secs(60 * 60);

/// A piece that lies in the request, as the storage lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lying {
    pub listed: Listed,
    /// The signatures of its sender.
    pub signatures: Option<SignatureSet>,
    /// What the signed orders of the space say about it. A device that may not read them says [`Noted::No`]; then a mail that comes
    /// back is written under the same name again.
    pub noted: Noted,
}

/// The request of a mailbox in the storage.
pub trait Inbox {
    /// All pieces that lie there now, in the order of the storage.
    ///
    /// # Errors
    ///
    /// The storage did not give the whole list.
    fn list(&self) -> Result<Vec<Lying>, DriveError>;

    /// The sealed bytes of a piece. `None`: it is not there any more, for example because Anna's phone took the mail in a moment ago.
    ///
    /// # Errors
    ///
    /// The storage did not answer.
    fn read(&self, piece: &Sent) -> Result<Option<Vec<u8>>, DriveError>;

    /// Deletes these pieces with one signed order, and says which of them stay all the same, for example because nothing in this space may
    /// be deleted during a lawsuit. Pieces that are gone already are gone.
    ///
    /// # Errors
    ///
    /// The storage did not answer. Some of them may be gone.
    fn delete(&self, pieces: &[Sent]) -> Result<Vec<Sent>, DriveError>;
}

/// Why something stays in the request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stays {
    /// The signed list of the space does not let it in by itself. A manager decides.
    ByHand(WhyByHand),
    /// The request takes files from everybody. A mail comes from the one server that the space has named, so nothing here is one.
    NoSender,
    /// Pieces are missing, and the newest one came less than an hour ago: the mail server is still sending them.
    OnItsWay,
    /// Pieces are missing, and no other one has come for an hour. The mail server has stopped in the middle, or the storage hides one.
    NotComplete {
        there: u32,
        /// `None`: the last piece is not there, and it alone says how many there are.
        of: Option<u32>,
    },
    /// The mail does not begin: its first piece is not there, and no other one has come for an hour.
    NoFirst,
    /// It is no piece of the mail that it is said to belong to.
    DoesNotFit,
    /// **An alarm: somebody has given the mail server a false key.** The mail server signed this mail and sealed it to a key that is not the one
    /// of the request. A request keeps its key for life, so this is never an old mail. Somebody else may be able to read it.
    FalseKey,
    /// This device does not have the key of the request yet, or the bytes do not open with it.
    NotOpened,
    /// A newer program sealed it.
    Newer,
    /// It opens, and it is no mail.
    NoMail,
    /// It is longer than any mail that a mail server of ours takes.
    TooLong,
    /// The storage gave other bytes than the mail server signed.
    Changed,
    /// The storage lists it and does not give it.
    NotGiven,
    /// The mail is in its folder, and the storage keeps the pieces. Each pass asks once more to have them deleted.
    Kept,
}

impl Stays {
    /// Whether the same pieces give the same answer the next time. Then they are not read again.
    const fn is_lasting(self) -> bool {
        match self {
            Stays::NotComplete { .. }
            | Stays::DoesNotFit
            | Stays::FalseKey
            | Stays::NotOpened
            | Stays::Newer
            | Stays::NoMail
            | Stays::TooLong
            | Stays::Kept => true,
            Stays::ByHand(_) | Stays::NoSender | Stays::NoFirst | Stays::Changed | Stays::NotGiven | Stays::OnItsWay => false,
        }
    }

    /// The same at `now`, for a mail whose newest piece came at `newest`. Both times are the ones of the servers.
    fn at(self, now: LeaderTime, newest: LeaderTime) -> Stays {
        let quiet = Duration::from_secs(now.as_secs().saturating_sub(newest.as_secs()));
        match self {
            Stays::NotComplete { .. } | Stays::NoFirst if quiet < PIECES_COME_WITHIN => Stays::OnItsWay,
            other => other,
        }
    }
}

/// Something that stays in the request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stay {
    /// The first piece of the mail, as the storage says.
    pub first: DropId,
    pub pieces: Vec<Sent>,
    pub why: Stays,
    /// The one who may put files into this request, by the key with which he signs. The screen names him ([`Stays::FalseKey`]).
    pub sender: Option<SignerId>,
}

/// What one pass did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TakenIn {
    /// How many mails are in the folders now.
    pub delivered: u64,
    pub stay: Vec<Stay>,
}

/// Takes mails in, one pass after the other. It remembers between two passes what has stayed, so a mail that lacks a piece is not
/// fetched anew every minute.
#[derive(Debug, Default)]
pub struct MailIn {
    stayed: BTreeMap<DropId, Stay>,
    /// Pieces that the storage listed in the last pass and did not give.
    not_given: BTreeSet<DropId>,
    /// Whether the last pass had the key of the request. A new phone gets the key of the space a moment after it comes in.
    had_key: bool,
}

/// What came of the pieces of a mail.
enum Read {
    /// The mail, the pieces that it was made of, and the ones that are none of it.
    Whole { mail: Dropped, of: Vec<Sent>, others: Vec<Sent> },
    Stays(Stays),
    /// One of them is gone.
    Gone(DropId),
}

impl MailIn {
    /// Writes all whole mails of the request into the folders of `drive`, and deletes their pieces.
    ///
    /// `request` is the entry in the signed list of the space, as this device has checked it. `key` is the secret half of the key in it. A
    /// request keeps its key for life, so there is one. Without it everything stays where it is. `now` is the time of the servers.
    ///
    /// # Errors
    ///
    /// The storage or the drive did not answer. The mails before are in the folders. The next pass goes on with the others.
    pub fn pass(
        &mut self,
        inbox: &dyn Inbox,
        request: &RequestRow,
        key: Option<&KemSecret>,
        now: LeaderTime,
        drive: &dyn Drive,
    ) -> Result<TakenIn, DriveError> {
        if key.is_some() != self.had_key {
            self.stayed.clear();
            self.had_key = key.is_some();
        }
        let sorted = sort(&inbox.list()?, request);
        let sender = sender_of(request);
        let keys = key.map(|secret| Keys {
            public: &request.request.key,
            secret,
        });
        let mut done = TakenIn {
            delivered: 0,
            stay: sorted.stay,
        };
        let mut stayed = BTreeMap::new();
        let mut not_given = BTreeSet::new();
        // Pieces of mails that are in their folders, or were at one time.
        let mut over = sorted.again;
        for (first, Pieces { sent: pieces, newest }) in sorted.mails {
            // What is remembered is why the mail stays, and what the caller hears depends on the time too.
            let said = |stay: &Stay| Stay {
                why: stay.why.at(now, newest),
                ..stay.clone()
            };
            if let Some(same) = self.stayed.get(&first).filter(|stay| stay.pieces == pieces) {
                if same.why == Stays::Kept {
                    over.extend(pieces);
                } else {
                    done.stay.push(said(same));
                }
                stayed.insert(first, same.clone());
                continue;
            }
            let why = match read(inbox, keys.as_ref(), first, &pieces)? {
                Read::Whole { mail, of, others } => {
                    file_drop(drive, &mail)?;
                    done.delivered += 1;
                    let is_kept = !inbox.delete(&of)?.is_empty();
                    if !others.is_empty() {
                        done.stay.push(Stay {
                            first,
                            pieces: others,
                            why: Stays::DoesNotFit,
                            sender,
                        });
                        continue;
                    }
                    if !is_kept {
                        continue;
                    }
                    Stays::Kept
                }
                Read::Stays(why) => why,
                Read::Gone(piece) => {
                    not_given.insert(piece);
                    if !self.not_given.contains(&piece) {
                        // Another device took it in at this moment, and the next list does not have it.
                        continue;
                    }
                    Stays::NotGiven
                }
            };
            let stay = Stay { first, pieces, why, sender };
            done.stay.push(said(&stay));
            if why.is_lasting() {
                stayed.insert(first, stay);
            }
        }
        for pieces in over.chunks(ORDER_MOST) {
            let kept = inbox.delete(pieces)?;
            done.stay.extend(kept.into_iter().map(|piece| Stay {
                first: piece.drop,
                pieces: vec![piece],
                why: Stays::Kept,
                sender,
            }));
        }
        self.stayed = stayed;
        self.not_given = not_given;
        Ok(done)
    }
}

fn sender_of(request: &RequestRow) -> Option<SignerId> {
    request.request.writer.as_ref().map(SignerPublic::id)
}

/// Both halves of the key of the request.
struct Keys<'a> {
    /// From the signed list of the space.
    public: &'a SealPublic,
    secret: &'a KemSecret,
}

impl Keys<'_> {
    /// Whether these bytes say that they are sealed to another key.
    fn is_another(&self, sealed: &[u8]) -> bool {
        let own = (self.public.suite(), KeyId::of_bundle(self.public.suite(), self.public.keys()));
        // Bytes that are no envelope name no key. Whoever opens them finds that out.
        suite_of(sealed).is_ok_and(|named| named != own)
    }
}

/// The pieces of one mail that are there.
struct Pieces {
    sent: Vec<Sent>,
    /// When the newest one came.
    newest: LeaderTime,
}

/// A list of a request, taken apart.
struct Sorted {
    /// The pieces of each mail, by its first one.
    mails: BTreeMap<DropId, Pieces>,
    stay: Vec<Stay>,
    /// Pieces of mails that were seen to long ago and came back.
    again: Vec<Sent>,
}

fn sort(list: &[Lying], request: &RequestRow) -> Sorted {
    let mut sorted = Sorted {
        mails: BTreeMap::new(),
        stay: Vec::new(),
        again: Vec::new(),
    };
    let mut before = Counted::default();
    for lying in list {
        let sent = lying.listed.sent;
        let first = lying.listed.first.unwrap_or(sent.drop);
        let why = match adopt(Some(request), before, lying.noted, &lying.listed, lying.signatures.as_ref()) {
            Adopted::TakeIn(_) if request.request.writer.is_none() => Stays::NoSender,
            Adopted::TakeIn(with_it) => {
                before = with_it;
                let at = lying.listed.at;
                let pieces = sorted.mails.entry(first).or_insert(Pieces { sent: Vec::new(), newest: at });
                pieces.sent.push(sent);
                pieces.newest = pieces.newest.max(at);
                continue;
            }
            Adopted::DeleteAgain => {
                sorted.again.push(sent);
                continue;
            }
            Adopted::ByHand(why) => Stays::ByHand(why),
        };
        sorted.stay.push(Stay {
            first,
            pieces: vec![sent],
            why,
            sender: sender_of(request),
        });
    }
    sorted
}

/// Reads the pieces of one mail, opens them, and puts them together.
fn read(inbox: &dyn Inbox, keys: Option<&Keys<'_>>, first: DropId, pieces: &[Sent]) -> Result<Read, DriveError> {
    let Some(keys) = keys else {
        return Ok(Read::Stays(Stays::NotOpened));
    };
    if pieces.len() > MAIL_PIECES_MOST {
        return Ok(Read::Stays(Stays::TooLong));
    }
    let Some(begin) = pieces.iter().find(|piece| piece.drop == first) else {
        return Ok(Read::Stays(Stays::NoFirst));
    };
    let opened = match opened(inbox, keys, begin)? {
        Piece::Opened(opened) => opened,
        Piece::Stays(why) => return Ok(Read::Stays(why)),
        Piece::Gone => return Ok(Read::Gone(first)),
    };
    let mail = match &opened.head {
        Head::First { what: What::Mail(mail), .. } => mail.clone(),
        Head::First { what: What::File { .. }, .. } => return Ok(Read::Stays(Stays::NoMail)),
        Head::Next { .. } => return Ok(Read::Stays(Stays::DoesNotFit)),
    };
    let Ok(mut joining) = Joining::begin(first, &opened.head, opened.contents()) else {
        return Ok(Read::Stays(Stays::DoesNotFit));
    };
    let mut parts = BTreeMap::from([(0, opened)]);
    let (mut of, mut others) = (vec![*begin], Vec::new());
    // The first one that did not open or was not given. A mail that is whole without it does not need it.
    let mut lacks = None;
    for piece in pieces.iter().filter(|piece| piece.drop != first) {
        let why = match self::opened(inbox, keys, piece)? {
            Piece::Opened(opened) => match joining.piece(&opened.head, opened.contents()) {
                Ok(at) => {
                    parts.insert(at, opened);
                    of.push(*piece);
                    continue;
                }
                Err(_) => None,
            },
            Piece::Stays(why) => Some(Read::Stays(why)),
            Piece::Gone => Some(Read::Gone(piece.drop)),
        };
        others.push(*piece);
        lacks = lacks.or(why);
    }
    Ok(match joining.state() {
        FileState::Whole => Read::Whole {
            mail: dropped(&mail, &parts),
            of,
            others,
        },
        FileState::NotComplete { there, of } => lacks.unwrap_or(Read::Stays(Stays::NotComplete { there, of })),
    })
}

/// What came of one piece.
enum Piece {
    Opened(Opened),
    Stays(Stays),
    Gone,
}

fn opened(inbox: &dyn Inbox, keys: &Keys<'_>, piece: &Sent) -> Result<Piece, DriveError> {
    let Some(sealed) = inbox.read(piece)? else {
        return Ok(Piece::Gone);
    };
    // The mail server signed the hash.
    if pack_name(&sealed) != piece.hash {
        return Ok(Piece::Stays(Stays::Changed));
    }
    if keys.is_another(&sealed) {
        return Ok(Piece::Stays(Stays::FalseKey));
    }
    let why = match open(&Policy::strongest(), keys.secret, (&piece.request, &piece.drop), &sealed) {
        Ok(opened) => return Ok(Piece::Opened(opened)),
        Err(SealError::NotOpened | SealError::OtherKey | SealError::NotSealed) => Stays::NotOpened,
        Err(SealError::Newer) => Stays::Newer,
        Err(SealError::NoFile | SealError::TooLong) => Stays::NoMail,
    };
    Ok(Piece::Stays(why))
}

/// The mail for its folder. The parts stand in the order of their places in it.
fn dropped(mail: &Mail, parts: &BTreeMap<u64, Opened>) -> Dropped {
    let whole = parts.values().map(|part| part.contents().len()).sum();
    let mut raw = Zeroizing::new(Vec::with_capacity(whole));
    for part in parts.values() {
        raw.extend_from_slice(part.contents());
    }
    let (folder, place) = match mail.folder() {
        Folder::Inbox => (DropFolder::Inbox, None),
        Folder::Junk => (DropFolder::Spam, None),
        Folder::Other(path) => (DropFolder::Inbox, Some(path.clone())),
    };
    Dropped {
        received: mail.received().as_secs(),
        folder,
        raw,
        keywords: mail.flags().to_vec(),
        mailbox: mail.mailbox().map(str::to_string),
        place,
    }
}

#[cfg(test)]
#[path = "mail_in_test.rs"]
mod tests;
