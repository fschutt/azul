//! What a device remembers of a signed paper with a number, and the answer of a write that was
//! already done.
//!
//! The number alone is not enough. Example: the computer of the operator is lost, the new one starts
//! from a backup and signs price list 7 a second time, with other prices. Half of the devices have
//! the one, half the other, and "7" is "7". With the hash beside the number both halves notice.

use core::cmp::Ordering::{Equal, Greater, Less};

use azlin_cbor::Value;
use azlin_seams::Hash48;

use crate::written::{NotRead, Written};

/// The newest paper of a kind that a device has accepted: its number and the hash of its signed text.
/// It is stored and never sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Known<N> {
    /// The number of the paper.
    pub number: N,
    /// The hash of its signed text.
    pub hash: Hash48,
}

/// What a paper that was shown is to the one that the device remembers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhichPaper {
    /// It has a smaller number. The device keeps the one that it has.
    Older,
    /// It is the same paper.
    Same,
    /// It has a larger number, and takes the place of the old one when its signatures hold.
    Newer,
    /// The same number and another text. Neither of the two is used until a person has looked.
    TwoWithOneNumber,
}

impl<N: Ord> Known<N> {
    /// What the paper `shown` is to this one, which the device remembers.
    ///
    /// Caller: azlin-client (price lists, entitlements), azlin-creds.
    pub fn when_shown(&self, shown: &Known<N>) -> WhichPaper {
        match (shown.number.cmp(&self.number), shown.hash == self.hash) {
            (Less, _) => WhichPaper::Older,
            (Greater, _) => WhichPaper::Newer,
            (Equal, true) => WhichPaper::Same,
            (Equal, false) => WhichPaper::TwoWithOneNumber,
        }
    }
}

/// Whether a write was done by this message or by an earlier one with the same content. A device
/// whose connection broke sends again, and both answers mean that the thing is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Again {
    /// This message did it.
    Now,
    /// It was there already, with the same content.
    Already,
}

impl Written for Again {
    fn to_value(&self) -> Value {
        Value::Uint(match self {
            Again::Now => 1,
            Again::Already => 2,
        })
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        match value.as_uint().ok_or(NotRead::OtherKind)? {
            1 => Ok(Again::Now),
            2 => Ok(Again::Already),
            _ => Err(NotRead::UnknownCase),
        }
    }
}
