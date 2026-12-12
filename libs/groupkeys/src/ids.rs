//! The ids of the key tree: a group, a member and an epoch. Ids are 16 opaque bytes. The caller
//! maps its own ids (the team log's, the workspace's) onto them.

use core::fmt;

use crate::error::TreeError;

fn hex16(bytes: &[u8; 16]) -> String {
    let mut out = String::with_capacity(32);
    for byte in bytes {
        out.push(char::from_digit(u32::from(byte >> 4), 16).unwrap_or('0'));
        out.push(char::from_digit(u32::from(byte & 15), 16).unwrap_or('0'));
    }
    out
}

/// A group.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GroupId(pub [u8; 16]);

impl GroupId {
    /// Thirty-two lowercase hexadecimal digits.
    #[must_use]
    pub fn to_hex(&self) -> String {
        hex16(&self.0)
    }
}

impl fmt::Debug for GroupId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "GroupId({})", self.to_hex())
    }
}

impl fmt::Display for GroupId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// A member of a group: a person with a member key.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MemberId(pub [u8; 16]);

impl MemberId {
    /// Thirty-two lowercase hexadecimal digits. This is also the name of the member as a peer in
    /// a `PeerRule` of the crypto policy.
    #[must_use]
    pub fn to_hex(&self) -> String {
        hex16(&self.0)
    }
}

impl fmt::Debug for MemberId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MemberId({})", self.to_hex())
    }
}

impl fmt::Display for MemberId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// The epoch of a group key. The first key of a group is epoch 1. A rekey is one more.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Epoch(u32);

impl Epoch {
    /// The epoch of the first key of a group.
    pub const FIRST: Epoch = Epoch(1);
    /// The largest epoch. A group that reaches it cannot be rekeyed again.
    pub const LAST: Epoch = Epoch(u32::MAX);

    /// The epoch `n`, from 1. Zero is no epoch.
    #[must_use]
    pub fn new(n: u32) -> Option<Epoch> {
        if n == 0 {
            None
        } else {
            Some(Epoch(n))
        }
    }

    /// The number.
    #[must_use]
    pub fn get(self) -> u32 {
        self.0
    }

    /// The epoch after this one.
    ///
    /// # Errors
    ///
    /// `EpochOverflow` at [`Epoch::LAST`].
    pub fn next(self) -> Result<Epoch, TreeError> {
        self.0
            .checked_add(1)
            .map(Epoch)
            .ok_or(TreeError::EpochOverflow)
    }
}

impl fmt::Display for Epoch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[cfg(test)]
#[path = "ids_test.rs"]
mod ids_test;
