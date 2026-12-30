//! The words between the door and the store when they are two programs.
//!
//! Each question has a wire of its own (`util::line`), and on it go frames: one byte for the kind, four bytes for the length, and so many
//! bytes.
//!
//! ```text
//!  the door                                   the store
//!  Question "what is in the folder?"  ──────►
//!                                     ◄──────  Taken
//!  Piece, Piece, End                  ──────►                  the body, if the question has one
//!                                     ◄──────  Begin, Piece, Piece
//!                                     ◄──────  Whole           or Cut: the last word, with what the door does next
//! ```
//!
//! A wire that ends without the last word means that the other program is gone. Neither side believes the other one: the store reads the
//! question again as strictly as the door did, and measures the body itself.

use std::io;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use azlin_proto::contract4::native::Status;
use azlin_wire::bad::Bad;
use bytes::{BufMut, Bytes, BytesMut};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::s3d::native::between::{After, Broke, Gone};

/// The bytes in front of each frame.
const HEAD: usize = 5;

/// A frame up to this length goes out in one call of the system, together with its head.
const SMALL: usize = 4 << 10;

/// The most bytes of one frame. What is longer goes out as several.
const FRAME_MOST: usize = 16 << 20;

/// The most bytes of a [`Says::Begin`]. The rest of a longer beginning follows as a piece.
pub(crate) const BEGIN_MOST: usize = 64 << 10;

/// How long the log goes on without a second word about the same thing.
const SILENCE: Duration = Duration::from_secs(60);

/// Something that can go wrong with each question, and is said once a minute.
#[derive(Debug, Default)]
pub(crate) struct Seldom(Mutex<Option<Instant>>);

impl Seldom {
    pub(crate) fn say(&self, line: impl FnOnce()) {
        let mut told = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if told.is_none_or(|last| last.elapsed() >= SILENCE) {
            *told = Some(Instant::now());
            line();
        }
    }
}

/// The longest text that says why there is no proof.
pub(crate) const WHY_MOST: usize = 1 << 10;

/// `text`, cut to [`WHY_MOST`] bytes at the end of a character.
pub(crate) fn short(text: &str) -> String {
    let mut most = text.len().min(WHY_MOST);
    while !text.is_char_boundary(most) {
        most -= 1;
    }
    text.get(..most).unwrap_or_default().to_string()
}

/// What one of the two sides can say.
pub(crate) trait Kind: Copy + Sized {
    fn byte(self) -> u8;
    /// None: this side has no such word.
    fn of(byte: u8) -> Option<Self>;
}

macro_rules! kinds {
    ($(#[$doc:meta])* $name:ident { $($(#[$note:meta])* $byte:literal $word:ident,)+ }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum $name {
            $($(#[$note])* $word,)+
        }

        impl Kind for $name {
            fn byte(self) -> u8 {
                match self {
                    $($name::$word => $byte,)+
                }
            }

            fn of(byte: u8) -> Option<$name> {
                match byte {
                    $($byte => Some($name::$word),)+
                    _ => None,
                }
            }
        }
    };
}

kinds! {
    /// What the door says about one question.
    Asks {
        /// The first bytes and the header of the question, as the client sent them.
        1 Question,
        /// The next bytes of the body.
        2 Piece,
        /// The client ended the body, and the door found it whole.
        3 End,
        /// Nothing more comes, and why ([`broke`]).
        4 Broke,
    }
}

kinds! {
    /// What the store says about it.
    Says {
        /// It has read the question and begins with it.
        1 Taken,
        /// The status of the answer in two bytes, and then its first bytes.
        2 Begin,
        3 Piece,
        /// The last word: the answer is whole, and what the door does with the connection ([`after`]).
        4 Whole,
        /// The last word: the client does not get the whole answer.
        5 Cut,
    }
}

kinds! {
    /// What the program with the keys says to a door that asks for the proof of this node.
    Proof {
        /// The proof.
        1 Made,
        /// Too many ask at this moment.
        2 Busy,
        /// It could not be made. The text says why.
        3 Failed,
    }
}

/// Why nothing more comes from the other program.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Lost {
    #[error("the other program has let go")]
    Gone,
    /// These are not the words of this file. The two programs come out of one release, so one of them was taken over or has a fault.
    #[error("the other program says something wrong: {0}")]
    Wrong(&'static str),
}

impl From<io::Error> for Lost {
    fn from(_: io::Error) -> Lost {
        Lost::Gone
    }
}

/// Reads frames. A call that is given up in the middle loses no byte: the next one goes on where it stood.
#[derive(Debug)]
pub(crate) struct Reader<R> {
    from: R,
    head: [u8; HEAD],
    head_came: usize,
    left: usize,
}

impl<R: AsyncRead + Unpin> Reader<R> {
    pub(crate) fn new(from: R) -> Reader<R> {
        Reader {
            from,
            head: [0; HEAD],
            head_came: 0,
            left: 0,
        }
    }

    /// The kind of the next frame. Its bytes come from [`Reader::some`] or [`Reader::whole`].
    ///
    /// # Errors
    /// [`Lost`]. Also when the last frame was not read to its end.
    pub(crate) async fn kind<K: Kind>(&mut self) -> Result<K, Lost> {
        if self.left > 0 {
            return Err(Lost::Wrong("a frame was not read to its end"));
        }
        while self.head_came < HEAD {
            let missing = self.head.get_mut(self.head_came..).unwrap_or_default();
            match self.from.read(missing).await? {
                0 => return Err(Lost::Gone),
                came => self.head_came += came,
            }
        }
        self.head_came = 0;
        let [kind, length @ ..] = self.head;
        self.left = usize::try_from(u32::from_be_bytes(length))
            .ok()
            .filter(|length| *length <= FRAME_MOST)
            .ok_or(Lost::Wrong("a frame is too long"))?;
        K::of(kind).ok_or(Lost::Wrong("a word that this side has not"))
    }

    /// The next bytes of the frame, at most `most` and never none of them. None: that was all of it.
    ///
    /// # Errors
    /// [`Lost::Gone`].
    pub(crate) async fn some(&mut self, most: usize) -> Result<Option<Bytes>, Lost> {
        if self.left == 0 {
            return Ok(None);
        }
        let most = self.left.min(most.max(1));
        let mut piece = BytesMut::with_capacity(most).limit(most);
        let came = self.from.read_buf(&mut piece).await?;
        if came == 0 {
            return Err(Lost::Gone);
        }
        self.left = self.left.saturating_sub(came);
        Ok(Some(piece.into_inner().freeze()))
    }

    /// All bytes of the frame. This one loses bytes when it is given up in the middle.
    ///
    /// # Errors
    /// [`Lost`], and a frame of more than `most` bytes.
    pub(crate) async fn whole(&mut self, most: usize) -> Result<Vec<u8>, Lost> {
        if self.left > most {
            return Err(Lost::Wrong("a frame is longer than its kind may be"));
        }
        let mut all = vec![0; self.left];
        self.from.read_exact(&mut all).await?;
        self.left = 0;
        Ok(all)
    }
}

/// Writes a frame of the kind `kind`, or several when `bytes` are too many for one.
///
/// # Errors
/// [`Lost::Gone`].
pub(crate) async fn write<K: Kind>(
    to: &mut (impl AsyncWrite + Unpin),
    kind: K,
    bytes: &[u8],
) -> Result<(), Lost> {
    let mut rest = bytes;
    loop {
        let (now, later) = rest.split_at(rest.len().min(FRAME_MOST));
        let length = u32::try_from(now.len()).map_err(|_| Lost::Wrong("a frame is too long"))?;
        let is_small = now.len() <= SMALL;
        let mut first = Vec::with_capacity(HEAD + if is_small { now.len() } else { 0 });
        first.put_u8(kind.byte());
        first.put_u32(length);
        if is_small {
            first.put_slice(now);
        }
        to.write_all(&first).await?;
        if !is_small {
            to.write_all(now).await?;
        }
        rest = later;
        if rest.is_empty() {
            return Ok(());
        }
    }
}

/// What the door does after the answer, in three bytes.
pub(crate) fn after(after: After) -> [u8; 3] {
    match after {
        After::Same => [0, 0, 0],
        After::Known => [1, 0, 0],
        After::End(status) => {
            let [high, low] = status.number().to_be_bytes();
            [2, high, low]
        }
    }
}

/// See [`after`].
pub(crate) fn read_after(bytes: &[u8]) -> Result<After, Lost> {
    let after = match *bytes {
        [0, 0, 0] => Some(After::Same),
        [1, 0, 0] => Some(After::Known),
        [2, high, low] => Status::from_number(u16::from_be_bytes([high, low])).map(After::End),
        _ => None,
    };
    after.ok_or(Lost::Wrong("what the door does next"))
}

/// The most bytes of [`broke`].
pub(crate) const BROKE_MOST: usize = 17;

/// Why nothing more comes of a body: one byte, and two numbers for a length that is too much.
pub(crate) fn broke(why: Broke) -> Vec<u8> {
    match why {
        Broke::Gone(Gone::Left) => vec![0],
        Broke::Gone(Gone::TooSlow) => vec![1],
        Broke::Wrong(bad) => match bad {
            Bad::CutOff => vec![2],
            Bad::TooLong { bytes, most } => {
                let mut text = vec![3];
                text.put_u64(bytes);
                text.put_u64(most);
                text
            }
            // `Measure` finds the first one, and none of the others is about the length of a body
            Bad::Body
            | Bad::MoreBytes
            | Bad::Spelling
            | Bad::UnknownKey { .. }
            | Bad::Missing { .. }
            | Bad::OtherKind { .. }
            | Bad::OverLimit { .. }
            | Bad::UnknownWord { .. }
            | Bad::NotAllowed { .. }
            | Bad::Flags
            | Bad::NoRefusal => vec![4],
        },
    }
}

/// See [`broke`].
pub(crate) fn read_broke(text: &[u8]) -> Result<Broke, Lost> {
    let why = match text {
        [0] => Some(Broke::Gone(Gone::Left)),
        [1] => Some(Broke::Gone(Gone::TooSlow)),
        [2] => Some(Broke::Wrong(Bad::CutOff)),
        [3, numbers @ ..] => match numbers.split_first_chunk::<8>() {
            Some((bytes, most)) => <[u8; 8]>::try_from(most).ok().map(|most| {
                Broke::Wrong(Bad::TooLong {
                    bytes: u64::from_be_bytes(*bytes),
                    most: u64::from_be_bytes(most),
                })
            }),
            None => None,
        },
        [4] => Some(Broke::Wrong(Bad::Body)),
        _ => None,
    };
    why.ok_or(Lost::Wrong("why a body ends"))
}

#[cfg(test)]
#[path = "words_test.rs"]
mod tests;
