//! The code that a new device shows and that a device of the account reads.
//!
//! Example: Anna's new laptop makes its keys and shows this code. Her phone reads it and signs the entry of the
//! team log that lets the laptop in. Everything in the code is public: whoever photographs it can do one thing with
//! it, which is to let this laptop into his own account.
//!
//! Somebody could show Anna's phone the code of his own computer in the place of hers. So both screens show six
//! words that are made from the whole code, and Anna compares them.
//!
//! No time stands in it. The clocks of the two devices can differ by days, so neither believes the other's. The
//! laptop counts 15 minutes with the clock that only runs forward, and then makes new keys and a new code.

use azlin_regbase::{HardwareChip, HardwareKey, HardwareKind, StrongColumns};
use azlin_seams::{DeviceId, Span};

use crate::squares::{cut, NoSquare, Reader, Taken, TooLong, What};

/// How long a new device shows one code. Then it makes new keys and a new code.
///
/// Implements planning/architecture.md section 7.5 (the usual way: a device of the person lets the new one in at once).
///
/// Caller: the new device.
pub const OWN_DEVICE_LIFE: Span = Span::minutes(15);

/// The form of the bytes.
const FORM: u8 = 1;

/// The bytes before the chip: the form and the id of the device.
const HEAD: usize = 1 + DeviceId::LEN;

/// What a new device says about itself.
///
/// Implements planning/architecture.md section 7.4 (the new device shows a QR code).
///
/// Caller: the new device (`new`, `squares`), the device that lets it in (`from_text`, `from_bytes`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JoinCode {
    /// The id that the device gave itself.
    pub device: DeviceId,
    /// Its public keys: one that others seal to, one that checks what it signs.
    pub keys: StrongColumns,
    /// The key in its security chip. A computer without such a chip has none.
    pub chip: Option<HardwareKey>,
}

/// The bytes or the text are no code of a new device.
///
/// Implements planning/architecture.md section 7.4.
///
/// Caller: `JoinCode::from_bytes`, `JoinCode::from_text`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoJoinCode {
    /// One of the lines is no square of ours.
    #[error(transparent)]
    Square(#[from] NoSquare),
    /// Squares are missing.
    #[error("{have} of {of} squares are there")]
    Parts {
        /// How many are there.
        have: usize,
        /// How many there are.
        of: usize,
    },
    /// There is no line at all.
    #[error("there is no code in this text")]
    Empty,
    /// The form of the bytes is one that this version does not know.
    #[error("this code was made by a newer version")]
    Newer,
    /// The bytes are not what a device writes.
    #[error("this code is damaged")]
    Damaged,
}

impl JoinCode {
    /// The bytes: the form, the id, the chip (its kind or 0, then the maker and the key), the keys.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = vec![FORM];
        out.extend_from_slice(self.device.as_bytes());
        match &self.chip {
            None => out.push(0),
            Some(chip) => {
                out.push(chip.kind().number());
                out.push(chip.chip().number());
                out.extend_from_slice(chip.public());
            }
        }
        out.extend_from_slice(&self.keys.to_bytes());
        out
    }

    /// Reads the bytes.
    ///
    /// # Errors
    ///
    /// [`NoJoinCode::Newer`] or [`NoJoinCode::Damaged`].
    pub fn from_bytes(bytes: &[u8]) -> Result<JoinCode, NoJoinCode> {
        let (head, rest) = bytes
            .split_first_chunk::<HEAD>()
            .ok_or(NoJoinCode::Damaged)?;
        let (form, device) = head.split_first().ok_or(NoJoinCode::Damaged)?;
        if *form != FORM {
            return Err(NoJoinCode::Newer);
        }
        let device = <[u8; DeviceId::LEN]>::try_from(device).map_err(|_| NoJoinCode::Damaged)?;
        let (chip, keys) = read_chip(rest)?;
        Ok(JoinCode {
            device: DeviceId::from_bytes(device),
            keys: StrongColumns::from_bytes(keys).map_err(|_| NoJoinCode::Damaged)?,
            chip,
        })
    }

    /// The lines for the squares. Joined with line breaks they are the text that a person can copy.
    ///
    /// # Errors
    ///
    /// The keys are longer than a row of squares holds. No suite of today has such keys.
    pub fn squares(&self) -> Result<Vec<String>, TooLong> {
        cut(What::Device, &self.to_bytes())
    }

    /// Reads a text with all lines, in any order. Empty lines between them do no harm.
    ///
    /// # Errors
    ///
    /// A line that is none of ours, or lines are missing.
    pub fn from_text(text: &str) -> Result<JoinCode, NoJoinCode> {
        let mut reader = Reader::new(What::Device);
        let mut missing = NoJoinCode::Empty;
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            match reader.take(line)? {
                Taken::All(bytes) => return JoinCode::from_bytes(&bytes),
                Taken::More { have, of } => missing = NoJoinCode::Parts { have, of },
            }
        }
        Err(missing)
    }
}

fn read_chip(bytes: &[u8]) -> Result<(Option<HardwareKey>, &[u8]), NoJoinCode> {
    let (kind, rest) = bytes.split_first().ok_or(NoJoinCode::Damaged)?;
    if *kind == 0 {
        return Ok((None, rest));
    }
    let kind = HardwareKind::from_number(u64::from(*kind)).ok_or(NoJoinCode::Damaged)?;
    let (chip, rest) = rest.split_first().ok_or(NoJoinCode::Damaged)?;
    let chip = HardwareChip::from_number(u64::from(*chip)).ok_or(NoJoinCode::Damaged)?;
    let (public, rest) = rest
        .split_at_checked(HardwareKey::PUBLIC_LEN)
        .ok_or(NoJoinCode::Damaged)?;
    let key = HardwareKey::new(kind, chip, public).map_err(|_| NoJoinCode::Damaged)?;
    Ok((Some(key), rest))
}
