//! The form of a message: a small table of tags and values (RFC 10049, section 4).
//!
//! ```text
//! 2                  two values
//! 4                  the second value begins at byte 4 of the values
//! "VER\0" "NONC"     the tags, ascending as numbers
//! 01 00 00 00 ...    the values, one after the other
//! ```
//!
//! [`Message::parse`] checks the whole table before it hands out a value, takes no memory of its own and never panics. A message whose
//! table claims a billion values is refused at its first four bytes.

use core::fmt;

/// A message with more values than this is refused. An answer has seven.
pub const MAX_TAGS: usize = 32;

/// The length of a number and of a tag.
const WORD: usize = 4;

/// The name of a value: one to four capital letters, then zeros.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Tag([u8; WORD]);

impl Tag {
    /// The signature.
    pub const SIG: Tag = Tag(*b"SIG\0");
    /// The version, or the versions.
    pub const VER: Tag = Tag(*b"VER\0");
    /// Whom a question is for.
    pub const SRV: Tag = Tag(*b"SRV\0");
    /// The random number of the question.
    pub const NONC: Tag = Tag(*b"NONC");
    /// What the long-term key signed.
    pub const DELE: Tag = Tag(*b"DELE");
    /// Question or answer.
    pub const TYPE: Tag = Tag(*b"TYPE");
    /// The way through the hash tree.
    pub const PATH: Tag = Tag(*b"PATH");
    /// How exact the time is.
    pub const RADI: Tag = Tag(*b"RADI");
    /// The key that signs the answers of these days.
    pub const PUBK: Tag = Tag(*b"PUBK");
    /// The time.
    pub const MIDP: Tag = Tag(*b"MIDP");
    /// What the key of these days signed.
    pub const SREP: Tag = Tag(*b"SREP");
    /// All versions that the server knows.
    pub const VERS: Tag = Tag(*b"VERS");
    /// From when on the key of these days counts.
    pub const MINT: Tag = Tag(*b"MINT");
    /// The top of the hash tree.
    pub const ROOT: Tag = Tag(*b"ROOT");
    /// The key of these days with the signature of the long-term key.
    pub const CERT: Tag = Tag(*b"CERT");
    /// Until when the key of these days counts.
    pub const MAXT: Tag = Tag(*b"MAXT");
    /// The place in the hash tree.
    pub const INDX: Tag = Tag(*b"INDX");
    /// Zeros that make a question long enough.
    pub const ZZZZ: Tag = Tag(*b"ZZZZ");

    /// Tags are ordered as numbers whose first byte is the least significant (section 4.1.3).
    const fn number(self) -> u32 {
        u32::from_le_bytes(self.0)
    }

    /// One to four capital letters, and zeros after them.
    fn is_well_formed(self) -> bool {
        let letters = self
            .0
            .iter()
            .take_while(|byte| byte.is_ascii_uppercase())
            .count();
        letters > 0 && self.0.iter().skip(letters).all(|byte| *byte == 0)
    }
}

impl fmt::Display for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0
            .iter()
            .filter(|byte| byte.is_ascii_uppercase())
            .try_for_each(|byte| write!(f, "{}", char::from(*byte)))
    }
}

impl fmt::Debug for Tag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Tag({self})")
    }
}

/// What is wrong with the table of a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MessageFault {
    /// The message ends inside its table.
    #[error("the message ends inside its table")]
    TableIsCut,
    /// A message has at least one value.
    #[error("the message has no values")]
    Empty,
    /// More than [`MAX_TAGS`].
    #[error("the message claims {0} values")]
    TooManyTags(u32),
    /// A value begins at a place that is no multiple of four.
    #[error("value {0} does not begin at a multiple of four")]
    Crooked(usize),
    /// A value begins before the one in front of it.
    #[error("value {0} begins before the one in front of it")]
    PlacesNotAscending(usize),
    /// A value begins after the end of the message.
    #[error("value {0} begins after the end of the message")]
    PastTheEnd(usize),
    /// A tag is not made of capital letters.
    #[error("tag {0} is not made of capital letters")]
    BadTag(usize),
    /// The tags are not in ascending order, or one is there twice.
    #[error("tag {0} is not in its place")]
    TagsNotAscending(usize),
}

/// A message whose table was checked. It borrows the bytes.
#[derive(Clone, Copy, Debug)]
pub struct Message<'a> {
    count: usize,
    table: &'a [u8],
    values: &'a [u8],
}

/// The number at place `at` of a list of numbers.
fn word(bytes: &[u8], at: usize) -> Option<[u8; WORD]> {
    bytes
        .get(at.checked_mul(WORD)?..)?
        .first_chunk::<WORD>()
        .copied()
}

impl<'a> Message<'a> {
    /// Reads and checks the table (section 4.2).
    pub fn parse(bytes: &'a [u8]) -> Result<Message<'a>, MessageFault> {
        let claimed = u32::from_le_bytes(word(bytes, 0).ok_or(MessageFault::TableIsCut)?);
        let count = match usize::try_from(claimed) {
            Ok(0) => return Err(MessageFault::Empty),
            Ok(count) if count <= MAX_TAGS => count,
            Ok(_) | Err(_) => return Err(MessageFault::TooManyTags(claimed)),
        };
        // One word for the number, one for each place but the first, one for each tag.
        let (table, values) = bytes
            .split_at_checked(2 * count * WORD)
            .ok_or(MessageFault::TableIsCut)?;
        let message = Message {
            count,
            table,
            values,
        };

        let mut last_place = 0;
        let mut last_tag: Option<u32> = None;
        for at in 0..count {
            let place = message.place(at).ok_or(MessageFault::PastTheEnd(at))?;
            if !place.is_multiple_of(WORD) {
                return Err(MessageFault::Crooked(at));
            }
            if place < last_place {
                return Err(MessageFault::PlacesNotAscending(at));
            }
            if place > values.len() {
                return Err(MessageFault::PastTheEnd(at));
            }
            last_place = place;

            let tag = message.tag(at).ok_or(MessageFault::TableIsCut)?;
            if !tag.is_well_formed() {
                return Err(MessageFault::BadTag(at));
            }
            if last_tag.is_some_and(|last| last >= tag.number()) {
                return Err(MessageFault::TagsNotAscending(at));
            }
            last_tag = Some(tag.number());
        }
        Ok(message)
    }

    /// Where value `at` begins. The first one begins at zero and has no number in the table; the end of the last one is the end of the
    /// message.
    fn place(&self, at: usize) -> Option<usize> {
        if at == 0 {
            Some(0)
        } else if at == self.count {
            Some(self.values.len())
        } else {
            usize::try_from(u32::from_le_bytes(word(self.table, at)?)).ok()
        }
    }

    /// The name of value `at`.
    fn tag(&self, at: usize) -> Option<Tag> {
        word(self.table, self.count.checked_add(at)?).map(Tag)
    }

    /// The value with this name. A name that this program does not know is not an error (section 7): nobody asks for it.
    #[must_use]
    pub fn get(&self, tag: Tag) -> Option<&'a [u8]> {
        let at = (0..self.count).find(|at| self.tag(*at) == Some(tag))?;
        self.values
            .get(self.place(at)?..self.place(at.checked_add(1)?)?)
    }
}

/// Writes a message. The values are put into the order of their tags; each has a length that is a multiple of four.
pub(crate) fn pack(values: &[(Tag, &[u8])]) -> Vec<u8> {
    let mut values = values.to_vec();
    values.sort_by_key(|(tag, _)| tag.number());
    let word = |number: usize| u32::try_from(number).unwrap_or(u32::MAX).to_le_bytes();
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&word(values.len()));
    let mut place = 0usize;
    for (_, value) in values.iter().take(values.len().saturating_sub(1)) {
        place = place.saturating_add(value.len());
        bytes.extend_from_slice(&word(place));
    }
    values
        .iter()
        .for_each(|(tag, _)| bytes.extend_from_slice(&tag.0));
    values
        .iter()
        .for_each(|(_, value)| bytes.extend_from_slice(value));
    bytes
}

#[cfg(test)]
#[path = "message_test.rs"]
mod message_test;
