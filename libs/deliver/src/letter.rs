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
use azlin_regbase::{sign_sender, DocumentKey, DropId, SealPublic, Sent, SignerPublic};
use azlin_requests::{seal, Head, Mail, Rest, SealError, Sending, What, PIECE_MOST};
use azlin_wire::{
    head::Header,
    values::{ObjectLength, Setting, Signatures},
    verbs::RequestUpload,
};
use azul_crypto::{Policy, Rng, RngError};
use base64::{engine::general_purpose::STANDARD, Engine as _};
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

/// How the server shows the public half of its key. It is no secret.
const SHOWN: &str = "SENDER=";

/// The line in which `azdrive deliver key` shows the public half.
#[must_use]
pub fn sender_line(key: &SignerPublic) -> String {
    format!("{SHOWN}{}\n", STANDARD.encode(key.to_bytes()))
}

/// The key in such a line, on the computer that lets the server into the account. Other lines may stand around it: the person has copied
/// them out of a window.
#[must_use]
pub fn sender_from(text: &str) -> Option<SignerPublic> {
    let mut lines = text.lines().map(str::trim);
    let line = lines.find_map(|line| line.strip_prefix(SHOWN))?;
    SignerPublic::from_bytes(&STANDARD.decode(line).ok()?).ok()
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

fn why(error: SealError) -> NotSealed {
    match error {
        SealError::NotSealed => NotSealed::Key,
        SealError::TooLong | SealError::NotOpened | SealError::OtherKey | SealError::Newer | SealError::NoFile => NotSealed::Form,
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
    let mut random = Random(random);
    let first = DropId::generate(&mut random).map_err(|_| NotSealed::Random)?;
    let mut parts = message.chunks(PIECE_MOST);
    // An empty mail is one piece too.
    let start = parts.next().unwrap_or_default();
    let what = What::Mail(mail);
    let (head, mut sending) = if parts.len() == 0 {
        (Head::First { what, more: None }, None)
    } else {
        let (head, sending) = Sending::begin(first, what, &mut random).map_err(why)?;
        (head, Some(sending))
    };
    let by = By { place, to, sender };
    let mut out = vec![by.piece((first, Setting::Unset), &head, start, &mut random)?];
    while let (Some(sent), Some(part)) = (sending, parts.next()) {
        let rest = if parts.len() == 0 { Rest::Last } else { Rest::More };
        let (head, after) = sent.piece(rest).map_err(why)?;
        let drop = DropId::generate(&mut random).map_err(|_| NotSealed::Random)?;
        out.push(by.piece((drop, Setting::Is(first)), &head, part, &mut random)?);
        sending = after;
    }
    Ok(out)
}

/// What is the same for all pieces of a mail.
struct By<'a> {
    place: &'a Place,
    to: &'a SealPublic,
    sender: &'a DocumentKey,
}

impl By<'_> {
    /// Seals one piece and signs the question for it. `before` is the first piece, for a later one.
    fn piece(&self, (drop, before): (DropId, Setting<DropId>), head: &Head, contents: &[u8], random: &mut Random<'_>) -> Result<Piece, NotSealed> {
        let request = self.place.request;
        let sealed = seal(&Policy::strongest(), self.to, (&request, &drop), head, contents, random).map_err(why)?;
        let hash = pack_name(&sealed);
        let length = sealed.len() as u64;
        let sent = Sent {
            request,
            drop,
            length,
            hash,
        };
        let signed = sign_sender(&sent, self.sender, random).map_err(|_| NotSealed::Random)?;
        let ask = RequestUpload {
            request,
            drop,
            length: ObjectLength::new(length).ok_or(NotSealed::Form)?,
            hash,
            sender: Setting::Is(Signatures::new(signed.as_bytes().to_vec()).ok_or(NotSealed::Form)?),
            first: before,
        };
        Ok(Piece {
            drop,
            hash,
            ask: ask.encode().map_err(|_| NotSealed::Form)?,
            sealed,
        })
    }
}

#[cfg(test)]
#[path = "letter_test.rs"]
mod letter_test;
