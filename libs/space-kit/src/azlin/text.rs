//! What a message of a log says, and the seal around it.
//!
//! A server sees who wrote a message, when it came and how long it is. The words are sealed with the newest key of the space, so only its members
//! read them. "Yes" and "no" have the same length for the server: what is sealed is filled up to the next 64 bytes.
//!
//! | part | bytes |
//! |---|---|
//! | the form, 1 | 1 |
//! | where it counts ([`Stands`]) | 1 |
//! | the number that its device drew for it | 16 |
//! | when it was written, by the clock of that device | 8 |
//! | the length of the words | 4 |
//! | the words | up to [`TEXT_MOST`] |
//! | zeros up to the next 64 bytes | 0 to 63 |

use azlin_content::pack::SealKey;
use azlin_regbase::LogName;
use azlin_seams::{DeviceId, Epoch, MemberId, SpaceId};
use azul_crypto::{
    aead::{aead_open, aead_seal, AeadAlg},
    limits::Limits,
    rng::OsRng,
};

use crate::util::{crypto, invalid, random, Result};

/// What the seal of a message is bound to besides the names below.
const OF_A_MESSAGE: &str = "azlin 2026-12 message in a log of a space v1";
const FORM: u8 = 1;
const HEAD: usize = 1 + 1 + 16 + 8 + 4;
/// The server learns the length of a message only in steps of this many bytes.
const STEP: usize = 64;
/// The nonce and the tag of the seal.
const SEAL: usize = 24 + 16;
/// The most sealed bytes of one record (`azlin_sync_node::record::RECORD_MAX`).
const RECORD: usize = 64 * 1024;

/// The longest words of one message, in bytes.
pub const TEXT_MOST: usize = (RECORD - SEAL) / STEP * STEP - HEAD;

/// The number that a device draws for each message. Example: the answer of the storage gets lost, a server is set back to a copy, and the message is
/// sent a second time. Both have this number, so it is shown once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MessageId(pub [u8; 16]);

impl MessageId {
    pub(crate) fn draw() -> Result<MessageId> {
        random().map(MessageId)
    }
}

/// Where a message counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stands {
    /// Wherever the storage puts it.
    Anywhere,
    /// Only right behind the last record that its author had read. Example: Anna's program writes "Ben is an administrator now" because the list before it
    /// allows that. When somebody else was first with "Anna leaves", her line counts for nobody, and her program looks at the list again.
    RightBehind,
}

impl Stands {
    const fn number(self) -> u8 {
        match self {
            Stands::Anywhere => 1,
            Stands::RightBehind => 2,
        }
    }

    const fn read(number: u8) -> Option<Stands> {
        match number {
            1 => Some(Stands::Anywhere),
            2 => Some(Stands::RightBehind),
            _ => None,
        }
    }
}

/// One message, opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Words {
    pub(crate) id: MessageId,
    pub(crate) stands: Stands,
    /// Seconds since 1970 by the clock of the device that wrote it. Its owner can set that clock, so the time beside it is the one of the storage.
    pub(crate) at: u64,
    pub(crate) text: String,
}

/// Why the words of a message are not there although the key is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoWords {
    /// The seal does not open. Whoever signed the message has sealed it wrongly, for the signature covers the sealed bytes.
    DoesNotOpen,
    /// It opens, and what is in it is no message.
    NoMessage,
    /// A newer version of the program wrote it.
    Newer { form: u8 },
}

/// The place that a message is sealed for. A member who copies the sealed words of somebody else into a record of his own, or into another log, gets
/// bytes that do not open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SealedFor {
    pub(crate) space: SpaceId,
    pub(crate) log: LogName,
    pub(crate) member: MemberId,
    pub(crate) device: DeviceId,
}

impl SealedFor {
    fn beside(&self, epoch: Epoch) -> Vec<u8> {
        let mut out = OF_A_MESSAGE.as_bytes().to_vec();
        out.extend_from_slice(self.space.as_bytes());
        out.extend_from_slice(self.log.as_bytes());
        out.extend_from_slice(&epoch.get().to_le_bytes());
        out.extend_from_slice(self.member.as_bytes());
        out.extend_from_slice(self.device.as_bytes());
        out
    }
}

impl Words {
    /// # Errors
    ///
    /// `InvalidConfig` for a text that is longer than [`TEXT_MOST`].
    pub(crate) fn check(text: &str) -> Result<()> {
        match text.len() {
            length if length > TEXT_MOST => Err(invalid(format!("a message has at most {TEXT_MOST} bytes, this one has {length}"))),
            _ => Ok(()),
        }
    }

    /// # Errors
    ///
    /// `InvalidConfig` for words that are longer than [`TEXT_MOST`].
    pub(crate) fn seal(&self, key: &SealKey, place: &SealedFor) -> Result<Vec<u8>> {
        Words::check(&self.text)?;
        let length = u32::try_from(self.text.len()).map_err(|_| invalid("a message is too long"))?;
        let mut plain = Vec::with_capacity((HEAD + self.text.len()).next_multiple_of(STEP));
        plain.extend_from_slice(&[FORM, self.stands.number()]);
        plain.extend_from_slice(&self.id.0);
        plain.extend_from_slice(&self.at.to_le_bytes());
        plain.extend_from_slice(&length.to_le_bytes());
        plain.extend_from_slice(self.text.as_bytes());
        plain.resize(plain.len().next_multiple_of(STEP), 0);
        let beside = place.beside(key.epoch);
        aead_seal(AeadAlg::XChaCha20Poly1305, key.key.expose(), &beside, &plain, &Limits::default(), &mut OsRng).map_err(crypto("a message"))
    }

    pub(crate) fn open(sealed: &[u8], key: &SealKey, place: &SealedFor) -> std::result::Result<Words, NoWords> {
        let beside = place.beside(key.epoch);
        let plain = aead_open(AeadAlg::XChaCha20Poly1305, key.key.expose(), &beside, sealed, &Limits::default());
        let plain = plain.map_err(|_| NoWords::DoesNotOpen)?;
        match plain.first() {
            Some(&FORM) => Words::read(&plain).ok_or(NoWords::NoMessage),
            Some(&form) => Err(NoWords::Newer { form }),
            None => Err(NoWords::NoMessage),
        }
    }

    /// Each message has one form: the zeros behind it are zeros, and there are not more of them than needed.
    fn read(plain: &[u8]) -> Option<Words> {
        let (_, rest) = plain.split_first()?;
        let (stands, rest) = rest.split_first()?;
        let (id, rest) = rest.split_first_chunk::<16>()?;
        let (at, rest) = rest.split_first_chunk::<8>()?;
        let (length, rest) = rest.split_first_chunk::<4>()?;
        let length = usize::try_from(u32::from_le_bytes(*length)).ok()?;
        let (text, zeros) = rest.split_at_checked(length)?;
        let is_filled = plain.len() == (HEAD + length).next_multiple_of(STEP) && zeros.iter().all(|byte| *byte == 0);
        is_filled.then_some(Words {
            id: MessageId(*id),
            stands: Stands::read(*stands)?,
            at: u64::from_le_bytes(*at),
            text: String::from_utf8(text.to_vec()).ok()?,
        })
    }
}

#[cfg(test)]
#[path = "text_test.rs"]
mod tests;
