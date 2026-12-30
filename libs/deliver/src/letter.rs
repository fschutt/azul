//! A mail as the storage takes it in: cut into pieces of at most 4 MiB, each sealed to the key of the request and signed by
//! this server.
//!
//! The request names this server as its only sender. So somebody who takes over the program that uploads, or a server of the
//! storage, cannot put a mail of their own into the space: they do not have the key that signs, and it is in the state folder,
//! which the program that uploads does not see. The signature stands in the question to the storage (`RequestUpload` of
//! `azlin-wire`), which is made here too. The program that uploads carries it.

use std::{
    fs,
    io::{ErrorKind, Read, Write},
    path::Path,
};

use azlin_content::{pack::pack_name, PackName};
use azlin_drop::{handover::to_hex, Entropy, EntropyError};
use azlin_regbase::{sign_sender, DocumentKey, DropId, SealPublic, Sent};
use azlin_requests::{seal, Mail, Rest, SealError, Sending, What, PIECE_MOST};
use azlin_wire::{
    head::Header,
    values::{ObjectLength, Setting, Signatures},
    verbs::RequestUpload,
};
use azul_crypto::{Policy, Rng, RngError};
use zeroize::Zeroizing;

use crate::proof::Place;

/// The file with the key that signs the mails, in the state folder.
pub static SENDER_FILE: &str = "sender.key";
/// The most bytes of that file that are read.
const MAX_SENDER_FILE: u64 = 4096;

/// One random source for the crates that each ask for one in their own way.
struct Random<'a>(&'a mut dyn Entropy);

impl Rng for Random<'_> {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), RngError> {
        self.0.fill(out).map_err(|EntropyError| RngError)
    }
}

impl azlin_seams::Entropy for Random<'_> {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), azlin_seams::EntropyError> {
        self.0.fill(out).map_err(|EntropyError| azlin_seams::EntropyError::Os)
    }
}

/// Why there is no key that signs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoSender {
    /// The file is there and holds no key. It is not made anew: the request takes mails that this key signed, and none else.
    Unreadable,
    /// It could not be made.
    NotMade,
}

impl NoSender {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            NoSender::Unreadable => "sender-key-bad",
            NoSender::NotMade => "sender-key-write",
        }
    }
}

fn read_sender(path: &Path) -> Result<Option<DocumentKey>, NoSender> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(NoSender::Unreadable),
    };
    let mut secret = Zeroizing::new(Vec::with_capacity(MAX_SENDER_FILE as usize));
    file.take(MAX_SENDER_FILE).read_to_end(&mut secret).map_err(|_| NoSender::Unreadable)?;
    DocumentKey::from_secret(&secret).map(Some).map_err(|_| NoSender::Unreadable)
}

/// The key that signs the mails of this server. It is made when the state folder has none.
///
/// Two programs may do that at the same moment (the service, and `azdrive deliver key`). The file gets its name only when it
/// is whole, and only when the name is free, so both have the same key afterwards.
///
/// # Errors
///
/// [`NoSender`].
pub fn sender(state: &Path, random: &mut dyn Entropy) -> Result<DocumentKey, NoSender> {
    let path = state.join(SENDER_FILE);
    if let Some(key) = read_sender(&path)? {
        return Ok(key);
    }
    let made = DocumentKey::generate(&mut Random(random)).map_err(|_| NoSender::NotMade)?;
    let mut stamp = [0u8; 8];
    random.fill(&mut stamp).map_err(|_| NoSender::NotMade)?;
    let temp = state.join(format!(".tmp-{}", to_hex(&stamp)));
    let put = || -> std::io::Result<()> {
        fs::create_dir_all(state)?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        file.write_all(&made.secret())?;
        file.sync_all()?;
        fs::hard_link(&temp, &path)
    };
    let done = put();
    // drop: a file under a random name that stays is of no use to anybody but this user, who has the key anyway.
    let _ = fs::remove_file(&temp);
    match done {
        Ok(()) => Ok(made),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => read_sender(&path)?.ok_or(NoSender::NotMade),
        Err(_) => Err(NoSender::NotMade),
    }
}

/// One piece of a mail, ready for the spool.
#[derive(Clone, Debug)]
pub struct Piece {
    pub drop: DropId,
    pub hash: PackName,
    /// The question to the storage, as it goes over the line.
    pub ask: Vec<u8>,
    pub sealed: Vec<u8>,
}

/// Why a mail was not sealed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotSealed {
    /// The random source gave nothing.
    Random,
    /// The key of the request cannot be used.
    Key,
    /// The storage has no place for something of this form. A mail does not get here: its pieces have a limit.
    Form,
}

impl NotSealed {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            NotSealed::Random => "entropy-failed",
            NotSealed::Key => "seal-failed",
            NotSealed::Form => "seal-form",
        }
    }
}

/// Seals a mail: one piece, or several when it is longer than [`PIECE_MOST`]. The first one of the list is the first piece.
///
/// # Errors
///
/// [`NotSealed`]; then there is no piece at all.
pub fn pieces(
    place: &Place,
    to: &SealPublic,
    sender: &DocumentKey,
    mail: Mail,
    message: &[u8],
    random: &mut dyn Entropy,
) -> Result<Vec<Piece>, NotSealed> {
    let policy = Policy::strongest();
    let mut random = Random(random);
    let first = DropId::generate(&mut random).map_err(|_| NotSealed::Random)?;
    let mut sending = Sending::new(first, What::Mail(mail));
    let mut left = message;
    let mut out: Vec<Piece> = Vec::new();
    loop {
        let (now, after) = left.split_at(left.len().min(PIECE_MOST));
        let (drop, before) = if out.is_empty() {
            (first, Setting::Unset)
        } else {
            (DropId::generate(&mut random).map_err(|_| NotSealed::Random)?, Setting::Is(first))
        };
        let (head, next) = sending.piece(now, if after.is_empty() { Rest::Last } else { Rest::More });
        let sealed = seal(&policy, to, (&place.request, &drop), &head, now, &mut random).map_err(|why| match why {
            SealError::NotSealed => NotSealed::Key,
            SealError::TooLong | SealError::NotOpened | SealError::Newer | SealError::NoFile => NotSealed::Form,
        })?;
        let hash = pack_name(&sealed);
        let length = sealed.len() as u64;
        let sent = Sent {
            request: place.request,
            drop,
            length,
            hash,
        };
        let signed = sign_sender(&sent, sender, &mut random).map_err(|_| NotSealed::Random)?;
        let ask = RequestUpload {
            request: place.request,
            drop,
            length: ObjectLength::new(length).ok_or(NotSealed::Form)?,
            hash,
            sender: Setting::Is(Signatures::new(signed.as_bytes().to_vec()).ok_or(NotSealed::Form)?),
            first: before,
        };
        out.push(Piece {
            drop,
            hash,
            ask: ask.encode().map_err(|_| NotSealed::Form)?,
            sealed,
        });
        let Some(next) = next else {
            return Ok(out);
        };
        sending = next;
        left = after;
    }
}

#[cfg(test)]
#[path = "letter_test.rs"]
mod letter_test;
