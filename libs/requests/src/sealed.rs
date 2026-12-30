//! The sealed form of a file in a request (`AZD2`).
//!
//! ```text
//! envelope of azlin-crypto, sealed to the key of the request
//!   bound to   "azlin-azd2" | the request (16) | the drop (16)
//!   inside     length of the head (4, big endian) | head | contents
//! ```
//!
//! The envelope begins with the suite and the name of the key, so a file that was sealed to an old key says
//! so. Because the request and the drop are bound to it, a server cannot show a file of one request in
//! another one, or the same file a second time under a new id.
//!
//! The head says what the contents are: a file with a name, or a mail with its folder. Nobody but the
//! devices of the space reads it. A file that is longer than one object has several pieces
//! ([`crate::pieces`]).

use azlin_cbor::{decode, encode, Limits, Value};
use azlin_content::pack::{randomness_check, NotSealed};
use azlin_regbase::{
    written::{case, case_of, fields, group, parts},
    DropId, LeaderTime, NotRead, RequestId, SealPublic, Written,
};
use azul_crypto::{
    ct::ct_eq,
    header::HEADER_BYTES,
    kem::{KemPublic, KemSecret},
    seal as envelope, CryptoError, Policy, Rng,
};
use zeroize::Zeroizing;

/// What the envelope is bound to, before the request and the drop.
const CONTEXT: &[u8] = b"azlin-azd2";
/// The most bytes of contents in one piece. The head and the envelope come on top, and an object may have 64 KiB
/// more than this.
pub const PIECE_MOST: usize = 4 * 1024 * 1024;
/// The most pieces of one file, so 4,000 MiB. A device deletes all pieces of a file with one signed order, and
/// an order names at most 1,000 objects.
pub const PIECES_MOST: u32 = 1000;
/// The most bytes of a head.
const HEAD_MOST: usize = 8 * 1024;
const LENGTH: usize = 4;

/// The longest name of a file.
pub const NAME_MOST: usize = 255;
/// The longest path of a mail folder.
pub const FOLDER_MOST: usize = 400;
/// The longest address of a mailbox.
pub const MAILBOX_MOST: usize = 254;
/// The most flags of a mail.
pub const FLAGS_MOST: usize = 32;
/// The longest flag of a mail.
pub const FLAG_MOST: usize = 64;

/// The name that a sender gave his file. A stranger wrote it: it can be `..\..\start.bat`, or look like
/// `invoice.pdf` and end in `.exe`. A device reads it with `SharedName::read` of azlin-beneath before
/// anything has this name, and shows it with the function of that crate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SentName(String);

impl SentName {
    /// A name of 1 to [`NAME_MOST`] bytes.
    ///
    /// # Errors
    ///
    /// [`SealError::TooLong`] for anything else.
    pub fn new(name: &str) -> Result<SentName, SealError> {
        if name.is_empty() || name.len() > NAME_MOST {
            return Err(SealError::TooLong);
        }
        Ok(SentName(name.to_string()))
    }

    /// The bytes, as the stranger wrote them.
    #[must_use]
    pub fn as_sent(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

/// Where a mail goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Folder {
    /// The inbox.
    Inbox,
    /// The folder for junk.
    Junk,
    /// Another one, such as `Projects/2026`.
    Other(String),
}

/// A mail that a mail server took in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mail {
    received: LeaderTime,
    folder: Folder,
    flags: Vec<String>,
    mailbox: Option<String>,
}

fn printable(text: &str, most: usize) -> bool {
    !text.is_empty() && text.len() <= most && !text.chars().any(char::is_control)
}

impl Mail {
    /// The head of a mail. A flag, a folder or an address that is too long or has a control character is left
    /// out, and the mail goes on: nobody loses a mail because an old program gave it an odd flag. A folder
    /// that is left out becomes the inbox.
    #[must_use]
    pub fn new(
        received: LeaderTime,
        folder: Folder,
        flags: &[String],
        mailbox: Option<&str>,
    ) -> Mail {
        let folder = match folder {
            Folder::Other(path) if !printable(&path, FOLDER_MOST) => Folder::Inbox,
            folder @ (Folder::Inbox | Folder::Junk | Folder::Other(_)) => folder,
        };
        Mail {
            received,
            folder,
            flags: flags
                .iter()
                .filter(|flag| printable(flag, FLAG_MOST))
                .take(FLAGS_MOST)
                .cloned()
                .collect(),
            mailbox: mailbox
                .filter(|address| printable(address, MAILBOX_MOST))
                .map(str::to_string),
        }
    }

    /// When the mail server took it in.
    #[must_use]
    pub fn received(&self) -> LeaderTime {
        self.received
    }

    /// Where it goes.
    #[must_use]
    pub fn folder(&self) -> &Folder {
        &self.folder
    }

    /// Its flags at that moment, such as `$seen`.
    #[must_use]
    pub fn flags(&self) -> &[String] {
        &self.flags
    }

    /// The address of the mailbox, when one drive holds the mail of several.
    #[must_use]
    pub fn mailbox(&self) -> Option<&str> {
        self.mailbox.as_deref()
    }
}

/// What the contents are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    /// A file.
    File {
        /// Its name, by the sender.
        name: SentName,
    },
    /// A mail, exactly as the mail server got it.
    Mail(Mail),
}

/// Whether another piece follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rest {
    /// This is the last one.
    Last,
    /// Another one follows.
    More,
}

/// 32 random bytes that all pieces of one file have in their sealed heads. The id of the first piece is known
/// to the servers, and somebody else could name it in a piece of his own. These bytes he does not have, so
/// his piece is left out and the file stays whole.
#[derive(Clone)]
pub struct FileSecret([u8; 32]);

impl FileSecret {
    /// New ones for one file.
    ///
    /// # Errors
    ///
    /// [`SealError::NotSealed`]: there are no random bytes.
    pub fn draw(rng: &mut dyn Rng) -> Result<FileSecret, SealError> {
        let mut bytes = [0; 32];
        rng.fill(&mut bytes).map_err(|_| SealError::NotSealed)?;
        Ok(FileSecret(bytes))
    }
}

impl PartialEq for FileSecret {
    fn eq(&self, other: &FileSecret) -> bool {
        ct_eq(&self.0, &other.0)
    }
}

impl Eq for FileSecret {}

impl core::fmt::Debug for FileSecret {
    fn fmt(&self, out: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        out.write_str("FileSecret(..)")
    }
}

/// The head of a piece.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Head {
    /// The first piece, or the only one.
    First {
        /// What the file is.
        what: What,
        /// What the other pieces show. Without it there are none, and the file is whole.
        more: Option<FileSecret>,
    },
    /// A later one.
    Next {
        /// The first piece of the same file.
        first: DropId,
        /// The bytes that stand in the first piece.
        secret: FileSecret,
        /// Its number, from 2 to [`PIECES_MOST`].
        number: u32,
        /// Whether another one follows.
        rest: Rest,
    },
}

/// Why something was not sealed or not opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SealError {
    /// A name of more than [`NAME_MOST`] bytes or of none, contents of more than [`PIECE_MOST`] bytes, or a
    /// file of more than [`PIECES_MOST`] pieces.
    #[error("the name or the file is too long")]
    TooLong,
    /// The envelope does not open: another request, another drop, or changed bytes.
    #[error("the file does not open with the key of this request")]
    NotOpened,
    /// It is sealed to another key. Example: the manager gave the request a new key while somebody was sending. A device that has the older key
    /// opens the file with that one.
    #[error("the file was sealed to another key than this one")]
    OtherKey,
    /// It is sealed in a way that a newer program knows.
    #[error("the file was sealed by a newer program")]
    Newer,
    /// It opened, and what is inside is no file of a request.
    #[error("the sealed file holds no file")]
    NoFile,
    /// The key of the request cannot be used, or there were no random bytes.
    #[error("the file could not be sealed")]
    NotSealed,
}

/// What was in a piece.
pub struct Opened {
    /// Its head.
    pub head: Head,
    plain: Zeroizing<Vec<u8>>,
    from: usize,
}

impl Opened {
    /// The contents of this piece.
    #[must_use]
    pub fn contents(&self) -> &[u8] {
        self.plain.get(self.from..).unwrap_or_default()
    }
}

/// The head and how long the contents are, and nothing of them.
impl core::fmt::Debug for Opened {
    fn fmt(&self, out: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        out.debug_struct("Opened")
            .field("head", &self.head)
            .field("contents", &self.contents().len())
            .finish()
    }
}

fn context(request: &RequestId, drop: &DropId) -> Vec<u8> {
    [CONTEXT, request.as_bytes(), drop.as_bytes()].concat()
}

/// Seals one piece to the key of its request.
///
/// The sender keeps these bytes until he has his answer. When the answer is lost he sends the same bytes again:
/// sealed a second time they would be others, and the servers would say that the id is taken.
///
/// # Errors
///
/// [`SealError::TooLong`], [`SealError::NotSealed`].
pub fn seal(
    policy: &Policy,
    to: &SealPublic,
    (request, drop): (&RequestId, &DropId),
    head: &Head,
    contents: &[u8],
    rng: &mut dyn Rng,
) -> Result<Vec<u8>, SealError> {
    if contents.len() > PIECE_MOST {
        return Err(SealError::TooLong);
    }
    let head = encode(&head.to_value(), &Limits::HEADER).map_err(|_| SealError::TooLong)?;
    let length = u32::try_from(head.len()).map_err(|_| SealError::TooLong)?;
    if head.len() > HEAD_MOST {
        return Err(SealError::TooLong);
    }
    let whole = LENGTH + head.len() + contents.len();
    let mut plain = Zeroizing::new(Vec::with_capacity(whole));
    plain.extend_from_slice(&length.to_be_bytes());
    plain.extend_from_slice(&head);
    plain.extend_from_slice(contents);
    let key = KemPublic {
        suite: to.suite(),
        bytes: to.keys().to_vec(),
    };
    envelope::seal_to(policy, &key, &context(request, drop), &plain, rng)
        .map_err(|_| SealError::NotSealed)
}

/// What the beginning of a piece shows to a server, which has no key: that it is an envelope, and that the bytes behind its header are random. So a
/// program that forgot to seal a file hears that at once, and the file does not lie open on a disk.
///
/// `first` has at least the first 4,120 bytes of the piece, or all of a shorter one. Which key it is sealed to is no question here: the manager may have
/// given the request a new key a minute ago.
///
/// # Errors
///
/// [`NotSealed::BadMagic`], [`NotSealed::NotRandom`], [`NotSealed::TooShort`].
pub fn check_beginning(first: &[u8]) -> Result<(), NotSealed> {
    envelope::peek(first).map_err(|_| NotSealed::BadMagic)?;
    randomness_check(first.get(HEADER_BYTES..).unwrap_or_default())
}

/// Opens one piece with the secret key of its request.
///
/// # Errors
///
/// [`SealError::NotOpened`], [`SealError::OtherKey`], [`SealError::Newer`], [`SealError::NoFile`]. The device shows such a file to a
/// manager; it throws nothing away.
pub fn open(
    policy: &Policy,
    secret: &KemSecret,
    (request, drop): (&RequestId, &DropId),
    sealed: &[u8],
) -> Result<Opened, SealError> {
    let plain =
        envelope::open(policy, secret, &context(request, drop), sealed).map_err(
            |why| match why {
                CryptoError::UnknownSuite(_)
                | CryptoError::UnknownAlg(_)
                | CryptoError::Unsupported { .. } => SealError::Newer,
                CryptoError::WrongKey => SealError::OtherKey,
                CryptoError::Refused(_)
                | CryptoError::AuthFailed
                | CryptoError::Malformed(_)
                | CryptoError::TooLarge { .. }
                | CryptoError::BadKey(_)
                | CryptoError::Rng
                | CryptoError::CostOutOfRange { .. } => SealError::NotOpened,
            },
        )?;
    let (length, rest) = plain
        .split_first_chunk::<LENGTH>()
        .ok_or(SealError::NoFile)?;
    let length = usize::try_from(u32::from_be_bytes(*length)).map_err(|_| SealError::NoFile)?;
    if length > HEAD_MOST {
        return Err(SealError::NoFile);
    }
    let head = rest.get(..length).ok_or(SealError::NoFile)?;
    let head = decode(head, &Limits::HEADER).map_err(|_| SealError::NoFile)?;
    let head = Head::from_value(&head).map_err(|why| match why {
        NotRead::UnknownCase => SealError::Newer,
        NotRead::OtherKind | NotRead::Fields | NotRead::OverLimit | NotRead::NotAllowed => {
            SealError::NoFile
        }
    })?;
    if rest.len() - length > PIECE_MOST {
        return Err(SealError::NoFile);
    }
    Ok(Opened {
        head,
        from: LENGTH + length,
        plain,
    })
}

// ---- how a head is written ----

fn text(value: &Value, most: usize) -> Result<String, NotRead> {
    let text = value.as_text().ok_or(NotRead::OtherKind)?;
    if !printable(text, most) {
        return Err(NotRead::NotAllowed);
    }
    Ok(text.to_string())
}

fn maybe<T>(value: Option<&T>, write: impl FnOnce(&T) -> Value) -> Value {
    match value {
        None => case(1, []),
        Some(value) => case(2, [write(value)]),
    }
}

fn read_maybe<T>(
    value: &Value,
    read: impl FnOnce(&Value) -> Result<T, NotRead>,
) -> Result<Option<T>, NotRead> {
    match case_of(value)? {
        (1, rest) => {
            let [] = parts(rest)?;
            Ok(None)
        }
        (2, rest) => {
            let [value] = parts(rest)?;
            read(value).map(Some)
        }
        _ => Err(NotRead::UnknownCase),
    }
}

impl Written for Folder {
    fn to_value(&self) -> Value {
        match self {
            Folder::Inbox => case(1, []),
            Folder::Junk => case(2, []),
            Folder::Other(path) => case(3, [Value::Text(path.clone())]),
        }
    }

    fn from_value(value: &Value) -> Result<Folder, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [] = parts(rest)?;
                Ok(Folder::Inbox)
            }
            (2, rest) => {
                let [] = parts(rest)?;
                Ok(Folder::Junk)
            }
            (3, rest) => {
                let [path] = parts(rest)?;
                text(path, FOLDER_MOST).map(Folder::Other)
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Written for Mail {
    fn to_value(&self) -> Value {
        group([
            Value::Uint(self.received.as_secs()),
            self.folder.to_value(),
            Value::Array(self.flags.iter().cloned().map(Value::Text).collect()),
            maybe(self.mailbox.as_ref(), |address| {
                Value::Text(address.clone())
            }),
        ])
    }

    fn from_value(value: &Value) -> Result<Mail, NotRead> {
        let [received, folder, flags, mailbox] = fields(value)?;
        let received = received.as_uint().ok_or(NotRead::OtherKind)?;
        let flags = flags.as_array().ok_or(NotRead::OtherKind)?;
        if flags.len() > FLAGS_MOST {
            return Err(NotRead::OverLimit);
        }
        Ok(Mail {
            received: LeaderTime::from_secs(received),
            folder: Folder::from_value(folder)?,
            flags: flags
                .iter()
                .map(|flag| text(flag, FLAG_MOST))
                .collect::<Result<_, _>>()?,
            mailbox: read_maybe(mailbox, |address| text(address, MAILBOX_MOST))?,
        })
    }
}

impl Written for What {
    fn to_value(&self) -> Value {
        match self {
            What::File { name } => case(1, [Value::Text(name.0.clone())]),
            What::Mail(mail) => case(2, [mail.to_value()]),
        }
    }

    fn from_value(value: &Value) -> Result<What, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [name] = parts(rest)?;
                let name = name.as_text().ok_or(NotRead::OtherKind)?;
                let name = SentName::new(name).map_err(|_| NotRead::OverLimit)?;
                Ok(What::File { name })
            }
            (2, rest) => {
                let [mail] = parts(rest)?;
                Mail::from_value(mail).map(What::Mail)
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Written for FileSecret {
    fn to_value(&self) -> Value {
        Value::Bytes(self.0.to_vec())
    }

    fn from_value(value: &Value) -> Result<FileSecret, NotRead> {
        let bytes = value.as_bytes().ok_or(NotRead::OtherKind)?;
        bytes
            .try_into()
            .map(FileSecret)
            .map_err(|_| NotRead::OverLimit)
    }
}

impl Written for Rest {
    fn to_value(&self) -> Value {
        Value::Uint(match self {
            Rest::Last => 1,
            Rest::More => 2,
        })
    }

    fn from_value(value: &Value) -> Result<Rest, NotRead> {
        match value.as_uint().ok_or(NotRead::OtherKind)? {
            1 => Ok(Rest::Last),
            2 => Ok(Rest::More),
            _ => Err(NotRead::UnknownCase),
        }
    }
}

impl Written for Head {
    fn to_value(&self) -> Value {
        match self {
            Head::First { what, more } => case(
                1,
                [what.to_value(), maybe(more.as_ref(), FileSecret::to_value)],
            ),
            Head::Next {
                first,
                secret,
                number,
                rest,
            } => case(
                2,
                [
                    first.to_value(),
                    secret.to_value(),
                    Value::Uint(u64::from(*number)),
                    rest.to_value(),
                ],
            ),
        }
    }

    fn from_value(value: &Value) -> Result<Head, NotRead> {
        match case_of(value)? {
            (1, rest) => {
                let [what, more] = parts(rest)?;
                Ok(Head::First {
                    what: What::from_value(what)?,
                    more: read_maybe(more, FileSecret::from_value)?,
                })
            }
            (2, rest) => {
                let [first, secret, number, rest] = parts(rest)?;
                let number = number.as_uint().ok_or(NotRead::OtherKind)?;
                let number = u32::try_from(number).map_err(|_| NotRead::OverLimit)?;
                if !(2..=PIECES_MOST).contains(&number) {
                    return Err(NotRead::OverLimit);
                }
                Ok(Head::Next {
                    first: DropId::from_value(first)?,
                    secret: FileSecret::from_value(secret)?,
                    number,
                    rest: Rest::from_value(rest)?,
                })
            }
            _ => Err(NotRead::UnknownCase),
        }
    }
}

#[cfg(test)]
#[path = "sealed_test.rs"]
mod tests;
