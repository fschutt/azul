//! Opaque ids and counters of the registry (planning/architecture.md section 5.3 "`member_id`
//! (pseudonymous)", section 2.4 "which metadata group", section 5.13 "the entry's Raft log index"
//! and "a set of (group, group epoch, index)"; build unit S9, lane W1-S9a).
//!
//! The ids of accounts, members, devices, spaces and user groups are ONE definition for the whole
//! engine: [`azlin_keys::ids`](azlin_keys) (COMMON-W1R R3a); they are re-exported here, never
//! defined twice. This module adds the ids and counters that only the registry knows:
//!
//! | type | what | size |
//! |---|---|---|
//! | [`CredentialNonce`] | the nonce of one credential (`reg_revocation` subject; the row of a device keeps the last two) | 16 bytes |
//! | [`DropId`] | one file in a file request ([`RequestId`], of azlin-keys) | 16 bytes |
//! | [`LogName`] | a log inside a space | 16 bytes |
//! | [`PeerId`] | where a device can be reached directly | 32 bytes |
//! | [`RecordNumber`] | the restore after which a record was written, and its place in the log, from 1 | `u64` |
//! | [`VoterId`] | the Raft node id of a voter | `u64` |
//! | [`MetaGroupId`] | which METADATA group (group 0 is the first); not a user group | `u16` |
//! | [`MetaGroupEpoch`] | raised by an account move or a restore (the cursor of section 5.13) | `u64` |
//! | [`LogIndex`] | the Raft log index of a committed entry | `u64` |
//! | [`KeyEpoch`] | the epoch of a metadata group's identity or credential key | `u32` |
//!
//! The 16- and 32-byte ids are random bytes chosen by the PROPOSER of an entry (an apply draws
//! nothing: [`CredentialNonce::generate`] takes the entropy seam); their text is lower-case hex and
//! [`FromStr`] / `parse_hex` accept nothing else. None has a `Default`: an id is made from bytes,
//! from text or by `generate`. `Debug` of an id of this module prints at most the first four
//! bytes, so a log line never carries a whole id.
//!
//! ```compile_fail,E0599
//! // no id has a Default: an all-zero id is a value somebody must choose.
//! let _ = azlin_regbase::CredentialNonce::default();
//! ```
//!
//! ```compile_fail,E0308
//! // ids of different types do not unify.
//! fn takes_a_request(_: azlin_regbase::RequestId) {}
//! takes_a_request(azlin_regbase::CredentialNonce::from_bytes([0; 16]));
//! ```

use core::fmt;
use core::num::NonZeroU64;
use core::str::FromStr;

use azlin_keys::{Entropy, EntropyError};
use azlin_seams::RestoreEpoch;

pub use azlin_keys::{AccountId, DeviceId, GroupId, MemberId, RequestId, SpaceId};

use crate::error::IdParseError;

/// The id of a user group (a group of members): `reg_group.group_id` of section 5.3, the
/// `admin_scope` of a group admin. It is `azlin_keys::GroupId`; S17 (the team log) owns the groups.
///
/// Caller: S9e (member assertions list a member's groups), S9g (`GroupsView`), S17c.
pub type UserGroupId = GroupId;

/// How many leading bytes `Debug` of an id prints.
const DEBUG_PREFIX_LEN: usize = 4;

/// The value of a lower-case hex digit; `None` for anything else (upper case included).
fn nibble(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    }
}

/// Strict hex: exactly `2 * N` lower-case hex digits, nothing else.
fn parse_hex<const N: usize>(text: &str) -> Result<[u8; N], IdParseError> {
    let digits = text.as_bytes();
    if digits.len() != N.saturating_mul(2) {
        return Err(IdParseError::Length);
    }
    let mut out = [0u8; N];
    // The length is exactly `2 * N`, so the pairs cover every digit and nothing is left over.
    let (pairs, _) = digits.as_chunks::<2>();
    for (byte, [high, low]) in out.iter_mut().zip(pairs) {
        match (nibble(*high), nibble(*low)) {
            (Some(high), Some(low)) => *byte = (high << 4) | low,
            _ => return Err(IdParseError::BadDigit),
        }
    }
    Ok(out)
}

/// Writes `bytes` as lower-case hex (two digits per byte).
fn write_hex<'a>(
    f: &mut fmt::Formatter<'_>,
    bytes: impl IntoIterator<Item = &'a u8>,
) -> fmt::Result {
    for byte in bytes {
        write!(f, "{byte:02x}")?;
    }
    Ok(())
}

/// One id of fixed length: bytes, strict hex text, `generate` from the entropy seam, a `Debug`
/// that prints a prefix only, no `Default`.
macro_rules! byte_id {
    ($(#[$meta:meta])* $name:ident, $len:literal) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name([u8; $len]);

        impl $name {
            /// The number of bytes of the id.
            pub const LEN: usize = $len;

            /// The id with these bytes.
            pub const fn from_bytes(bytes: [u8; $len]) -> $name {
                $name(bytes)
            }

            /// The bytes of the id.
            pub const fn as_bytes(&self) -> &[u8; $len] {
                &self.0
            }

            /// The text of the id: lower-case hex, two digits per byte.
            pub fn to_hex(&self) -> String {
                self.to_string()
            }

            /// The id of this text. Strict: exactly the id's length in lower-case hex digits, no
            /// upper case, no whitespace, no prefix.
            pub fn parse_hex(text: &str) -> Result<$name, IdParseError> {
                parse_hex::<$len>(text).map($name)
            }

            /// A fresh random id from the entropy seam; on an entropy failure there is no id
            /// (never an id of zeroes). The PROPOSER of an entry calls it, an apply never does.
            pub fn generate(ent: &mut dyn Entropy) -> Result<$name, EntropyError> {
                let mut bytes = [0u8; $len];
                ent.fill(&mut bytes)?;
                Ok($name(bytes))
            }
        }

        /// Lower-case hex.
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write_hex(f, &self.0)
            }
        }

        /// The first four bytes and `..`: never the whole id.
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($name), "("))?;
                write_hex(f, self.0.iter().take(DEBUG_PREFIX_LEN))?;
                f.write_str("..)")
            }
        }

        /// Strict, as [`parse_hex`](Self::parse_hex).
        impl FromStr for $name {
            type Err = IdParseError;

            fn from_str(text: &str) -> Result<$name, IdParseError> {
                $name::parse_hex(text)
            }
        }
    };
}

/// One counter: a plain number with a CHECKED successor (a counter never wraps), a decimal
/// `Display`, no `Default`.
macro_rules! counter {
    ($(#[$meta:meta])* $name:ident, $int:ty) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name($int);

        impl $name {
            /// The number zero.
            pub const ZERO: $name = $name(0);

            /// The counter with this number.
            pub const fn new(number: $int) -> $name {
                $name(number)
            }

            /// The number.
            pub const fn get(self) -> $int {
                self.0
            }

            /// The counter after this one; `None` at the largest number (a counter never wraps).
            pub fn next(self) -> Option<$name> {
                self.0.checked_add(1).map($name)
            }
        }

        /// Decimal.
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}", self.0)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!(stringify!($name), "({})"), self.0)
            }
        }
    };
}

byte_id! {
    /// The nonce of one credential (planning/architecture.md section 5.11 `nonce`; section 5.3
    /// `reg_revocation` "credential nonce"). Chosen by the leader before it proposes the refresh.
    ///
    /// Caller: S9b (the refresh command), S9c (`RevokeCredential`), S9g (a revoked nonce refuses a
    /// credential).
    CredentialNonce, 16
}

byte_id! {
    /// One file that was put into a file request. The one who sends it draws the id.
    ///
    /// Caller: [`crate::object::ObjectName`], azlin-wire.
    DropId, 16
}

byte_id! {
    /// The name of a log inside a space, such as the log of one conversation. It is random and says
    /// nothing about it.
    ///
    /// Caller: azlin-chain (the ends of the logs at a new key), azlin-sync-node, azlin-wire.
    LogName, 16
}

byte_id! {
    /// Where a device answers other devices of the same people directly: the public key of its network
    /// program (iroh). It is an address and proves nothing about the device by itself.
    ///
    /// Caller: [`crate::peer::PeerAddress`], azlin-wire.
    PeerId, 32
}

/// The number of a record in its log: the number of a restore times 2^32, plus the place of the record.
///
/// The places count 1, 2, 3 without a gap, also over a restore. The restore is the newest one of the whole storage at the
/// moment when the record is written, also for a space that was made after it, and 0 without one.
///
/// Example: a log has the records 1 to 100. On Friday the storage comes back from a copy in which it ends with 90, by the
/// restore F. The next record is F times 2^32 plus 91. On Saturday the same copy is brought back once more, by the
/// restore S, and the next record is S times 2^32 plus 91. So the three records at the place 91 have three numbers, and
/// the later one has the higher number.
///
/// "Nothing yet" is a case of an enum and never the number 0.
///
/// Caller: [`crate::place::RecordPlace`], azlin-chain, azlin-sync-node, azlin-wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RecordNumber(NonZeroU64);

impl RecordNumber {
    /// The first record of a log that came through no restore.
    pub const FIRST: RecordNumber = RecordNumber(NonZeroU64::MIN);

    /// The record with this number; `None` when its place is 0.
    #[must_use]
    pub const fn new(number: u64) -> Option<RecordNumber> {
        match NonZeroU64::new(number) {
            Some(number) => RecordNumber::of(number),
            None => None,
        }
    }

    /// The record with this number; `None` when its place is 0.
    #[must_use]
    pub const fn of(number: NonZeroU64) -> Option<RecordNumber> {
        let number = RecordNumber(number);
        match number.place() {
            0 => None,
            _ => Some(number),
        }
    }

    /// The record at this place, written after this restore. `None` for the place 0, and for a restore with a number of
    /// 2^32 or more. Restores are numbered with the seconds since 1970, which come that far in the year 2106.
    #[must_use]
    pub const fn at(restore: RestoreEpoch, place: u32) -> Option<RecordNumber> {
        match restore.get().checked_mul(1 << u32::BITS) {
            Some(restore) => RecordNumber::new(restore | place as u64),
            None => None,
        }
    }

    /// The newest restore of the whole storage when the record was written, also for a space that was made after it; 0
    /// without one.
    #[must_use]
    pub const fn restore(self) -> RestoreEpoch {
        RestoreEpoch::new(self.0.get() >> u32::BITS)
    }

    /// The place in the log. The first one is 1.
    #[must_use]
    pub const fn place(self) -> u32 {
        // The lower half of the number is a `u32`.
        (self.0.get() & (u32::MAX as u64)) as u32
    }

    /// The number.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0.get()
    }

    /// The number, as the type that knows no 0.
    #[must_use]
    pub const fn non_zero(self) -> NonZeroU64 {
        self.0
    }

    /// The record after this one, when there was no restore between them. After the last place there is none: a counter does
    /// not begin again.
    #[must_use]
    pub const fn next(self) -> Option<RecordNumber> {
        match self.place().checked_add(1) {
            Some(place) => RecordNumber::at(self.restore(), place),
            None => None,
        }
    }
}

/// Decimal.
impl fmt::Display for RecordNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

counter! {
    /// The Raft node id of a voter of the metadata group (today a `u64`).
    ///
    /// Caller: azlin-registry's `VoterSet` and the sealed key blobs (S9f).
    VoterId, u64
}

counter! {
    /// Which METADATA group (planning/architecture.md section 2.4: "Accounts map to a metadata
    /// group"); group 0 is the first. It is not a user group ([`UserGroupId`]).
    ///
    /// Caller: `ApplyCtx`, `reg_account.meta_group`, the anchors' identity keys, the key epochs.
    MetaGroupId, u16
}

impl MetaGroupId {
    /// The first metadata group: the one a cluster starts with, and the home of the
    /// cluster-wide tables.
    pub const FIRST: MetaGroupId = MetaGroupId(0);
}

counter! {
    /// The epoch of a metadata group's index space: raised by an account move or a restore, so a
    /// cursor of the event feed from an older epoch gets `resync` (planning/architecture.md
    /// section 5.13 "Resume from a cursor").
    ///
    /// Caller: the event feed's cursor (S33), S34b (an account move raises it).
    MetaGroupEpoch, u64
}

counter! {
    /// The Raft log index of a committed entry: events are derived with the entry's index and a
    /// duplicate is recognized by it (planning/architecture.md section 5.13 "Where events come
    /// from").
    ///
    /// Caller: `ApplyCtx::index`, `DerivedEvent::index`.
    LogIndex, u64
}

counter! {
    /// The epoch of a metadata group's identity or credential key (planning/architecture.md
    /// section 2.4: "The credential key rotates every 30 days"); a credential names the epoch it
    /// was signed under (section 5.11 `key_epoch`).
    ///
    /// Caller: S9e (certificates and claims), S9f (rotation), S9g (a revoked epoch refuses).
    KeyEpoch, u32
}
