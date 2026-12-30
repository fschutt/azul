//! The ids, hashes and counters that only this protocol has. Those of accounts, spaces and packs come from the crates that own them.

use std::{fmt, num::NonZeroU64};

use azlin_cbor::{IntMapBuilder, Value};
pub use azlin_cluster_map::{
    mark::{MapEpoch, MapMark},
    names::MapHash,
};
use azlin_content::{PackId, PackName};
use azlin_links::{PublicLinkId, Slug, ID_BITS, SLUG_MAX_LEN, SLUG_MIN_LEN};
use azlin_regbase::{
    AccountId, DeviceId, FamilyId, LogIndex, MemberId, MetaGroupEpoch, MetaGroupId,
    RegionId, SignerId, SpaceId, UserGroupId,
};
use azlin_seams::{ChainSeq, Epoch, Hash48, KeyId, PolicyEpoch, RestoreEpoch};

use crate::{
    bad::Bad,
    head::{Entries, Worth},
    limits::{REPOSITORY_NAME_MOST, REPOSITORY_NAME_PARTS},
    shape::{Field, Kind, Need},
};

pub(crate) fn number(value: &Value, field: &'static str) -> Result<u64, Bad> {
    value.as_uint().ok_or(Bad::OtherKind { field })
}

fn bytes_of<const N: usize>(value: &Value, field: &'static str) -> Result<[u8; N], Bad> {
    let bytes = value.as_bytes().ok_or(Bad::OtherKind { field })?;
    <[u8; N]>::try_from(bytes).map_err(|_| Bad::OverLimit { field })
}

/// An id of another crate: so many bytes, made with `from_bytes`, read with `as_bytes`.
macro_rules! foreign_id {
    ($($id:ident = $length:literal,)+) => {
        $(impl Worth for $id {
            const KIND: Kind = Kind::Exactly($length);

            fn to_value(&self) -> Value {
                Value::Bytes(self.as_bytes().to_vec())
            }

            fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
                bytes_of::<$length>(value, field).map($id::from_bytes)
            }
        })+
    };
}

foreign_id! {
    SpaceId = 16,
    PackId = 16,
    PackName = 32,
    AccountId = 16,
    MemberId = 16,
    DeviceId = 16,
    UserGroupId = 16,
    FamilyId = 16,
    KeyId = 32,
    SignerId = 48,
    Hash48 = 48,
}

/// A number of another crate, made with `new`, read with `get`. All its numbers are allowed.
macro_rules! foreign_number {
    ($($(#[$about:meta])* $name:ident = $integer:ty,)+) => {
        $($(#[$about])*
        impl Worth for $name {
            const KIND: Kind = Kind::Number { least: 0, most: <$integer>::MAX as u64 };

            fn to_value(&self) -> Value {
                Value::Uint(u64::from(self.get()))
            }

            fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
                <$integer>::try_from(number(value, field)?)
                    .map($name::new)
                    .map_err(|_| Bad::OverLimit { field })
            }
        })+
    };
}

foreign_number! {
    /// The number of an entry in the log of a metadata group; 0 is "no entry yet".
    LogIndex = u64,
    /// The number of a restore; 0 is "none". Which one is meant beside the head of a space says [`crate::verbs::HeadNow`].
    RestoreEpoch = u64,
    /// The place of an entry in the team log or in the chain of a space.
    ChainSeq = u64,
    /// Which metadata group.
    MetaGroupId = u16,
    /// It rises when an account moves to the group or when the group was brought back from a copy.
    MetaGroupEpoch = u64,
    /// Which region.
    RegionId = u16,
    /// Which policy of the account. A credential of an older one is not taken any more.
    PolicyEpoch = u32,
}

/// The id of a link: twelve letters in its address, `drive.azlin.io/l/<id>`, and so a number of 60 bits.
impl Worth for PublicLinkId {
    const KIND: Kind = Kind::Number {
        least: 0,
        most: (1 << ID_BITS) - 1,
    };

    fn to_value(&self) -> Value {
        Value::Uint(u64::from_be_bytes(*self.as_bytes()))
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        PublicLinkId::from_bytes(number(value, field)?.to_be_bytes())
            .map_err(|_| Bad::OverLimit { field })
    }
}

/// The readable name of a link, in the place of its id.
impl Worth for Slug {
    const KIND: Kind = Kind::Text {
        least: SLUG_MIN_LEN as u32,
        most: SLUG_MAX_LEN as u32,
    };

    fn to_value(&self) -> Value {
        Value::Text(self.as_str().to_string())
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        let text = value.as_text().ok_or(Bad::OtherKind { field })?;
        Slug::parse(text).map_err(|_| Bad::NotAllowed { field })
    }
}

/// The hash of a head, `azlin_sync_node::HeadValue::hash` of its bytes. The device remembers the same one, to notice a server that shows two heads
/// with one number. Nobody makes it with a function of his own.
pub type HeadHash = Hash48;

/// An id of this protocol. `Debug` shows its first four bytes.
macro_rules! id {
    ($($(#[$about:meta])* $id:ident = $length:literal,)+) => {
        $($(#[$about])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $id([u8; $length]);

        impl $id {
            #[must_use]
            pub const fn from_bytes(bytes: [u8; $length]) -> $id {
                $id(bytes)
            }

            #[must_use]
            pub const fn as_bytes(&self) -> &[u8; $length] {
                &self.0
            }
        }

        /// All of it, in lower case and hexadecimal.
        impl fmt::Display for $id {
            fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.iter().try_for_each(|byte| write!(out, "{byte:02x}"))
            }
        }

        impl fmt::Debug for $id {
            fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
                out.write_str(concat!(stringify!($id), "("))?;
                self.0.iter().take(4).try_for_each(|byte| write!(out, "{byte:02x}"))?;
                out.write_str("..)")
            }
        }

        impl Worth for $id {
            const KIND: Kind = Kind::Exactly($length);

            fn to_value(&self) -> Value {
                Value::Bytes(self.0.to_vec())
            }

            fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
                bytes_of::<$length>(value, field).map($id)
            }
        })+
    };
}

id! {
    /// Which server: the SHA-384 id of its keys, the same bytes as `azlin_mesh::Id`.
    NodeId = 48,
    /// One upload, from `pack_put` until its `pack_commit`. The node draws it.
    UploadId = 16,
    /// A file request: a place in a space where somebody can put files without reading any. The device that makes it draws the id.
    RequestId = 16,
    /// One file that was put there. The one who sends it draws the id.
    DropId = 16,
    /// The name of a log inside a space, such as the log of one conversation. It is random and says nothing about it.
    LogName = 16,
    /// A stripe, a part of an object of at most 4 MiB. The node draws it, so nobody chooses the disks on which it lies.
    StripeId = 16,
    /// The BLAKE3 hash of a stripe or of a shard.
    ShardHash = 32,
    /// A hash of the tree over the rows of a restore. It is SHA-384, `azlin_merkle::TreeAlg::Sha384`, and there is no field for another one.
    TreeHash = 48,
    /// A hash over a part of the list of spaces, see [`crate::verbs::SpaceRange`].
    Fingerprint = 32,
    /// The public key of a chip on P-256 as SEC1 writes it without compression: the byte 4 and the two coordinates.
    ChipPublic = 65,
    /// Where a device answers other devices of the same people directly: its iroh id.
    PeerId = 32,
    /// 32 random bytes that a device draws for one question, so that it knows the answer to be new.
    Nonce = 32,
    /// What a browser or an app keeps so that a link can count devices. It is random, and no address.
    DeviceToken = 16,
    /// One check of the password of a link, from its first message to its second.
    LoginId = 16,
    /// The signature of a key in a chip, `azlin_regbase::HardwareSignature`: for P-256 the two numbers of the signature, 32 bytes each.
    HardwareSignature = 64,
}

/// A counter that begins at 1. "Nothing yet" is a case of an enum here and never the number 0.
macro_rules! counter {
    ($($(#[$about:meta])* $counter:ident,)+) => {
        $($(#[$about])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $counter(NonZeroU64);

        impl $counter {
            pub const FIRST: $counter = $counter(NonZeroU64::MIN);

            /// Nothing for 0.
            #[must_use]
            pub const fn new(number: u64) -> Option<$counter> {
                match NonZeroU64::new(number) {
                    Some(number) => Some($counter(number)),
                    None => None,
                }
            }

            #[must_use]
            pub const fn of(number: NonZeroU64) -> $counter {
                $counter(number)
            }

            #[must_use]
            pub const fn get(self) -> u64 {
                self.0.get()
            }

            #[must_use]
            pub const fn non_zero(self) -> NonZeroU64 {
                self.0
            }

            /// The one after this. After the last there is none: a counter does not begin again.
            #[must_use]
            pub const fn next(self) -> Option<$counter> {
                match self.0.checked_add(1) {
                    Some(number) => Some($counter(number)),
                    None => None,
                }
            }
        }

        impl fmt::Display for $counter {
            fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, out)
            }
        }

        impl Worth for $counter {
            const KIND: Kind = Kind::Number { least: 1, most: u64::MAX };

            fn to_value(&self) -> Value {
                Value::Uint(self.get())
            }

            fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
                $counter::new(number(value, field)?).ok_or(Bad::OverLimit { field })
            }
        })+
    };
}

counter! {
    /// The number of a version of one object. Only the servers use it among each other: a device knows an object by its hash.
    ObjectVersion,
    /// The number of a head. Each change raises it by one, a restore too.
    HeadNumber,
    /// The place of a record in its log.
    RecordNumber,
    /// How often a link was changed. Whoever changes a link names the number that he saw, so nobody undoes the change of somebody else.
    LinkRevision,
    /// The number of a signed list of prices.
    PricesNumber,
    /// The number of an entitlement, the signed document that says what an account has paid for.
    EntitlementNumber,
}

/// The number of a signed map.
impl Worth for MapEpoch {
    const KIND: Kind = Kind::Number {
        least: 1,
        most: u64::MAX,
    };

    fn to_value(&self) -> Value {
        Value::Uint(self.get())
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        MapEpoch::new(number(value, field)?).ok_or(Bad::OverLimit { field })
    }
}

/// The SHA-384 hash of the text of a signed map.
impl Worth for MapHash {
    const KIND: Kind = Kind::Exactly(48);

    fn to_value(&self) -> Value {
        Value::Bytes(self.bytes().to_vec())
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        bytes_of::<48>(value, field).map(MapHash::from_bytes)
    }
}

/// Which map somebody means: its number and its hash, because two maps can have one number. Whoever has none says [`crate::verbs::HasMap::Never`]; the
/// hash of no map, 48 zeros, is refused here.
impl Worth for MapMark {
    const KIND: Kind = Kind::Group(&[
        Field {
            key: 1,
            name: "number",
            need: Need::Must,
            kind: MapEpoch::KIND,
        },
        Field {
            key: 2,
            name: "hash",
            need: Need::Must,
            kind: MapHash::KIND,
        },
    ]);

    fn to_value(&self) -> Value {
        let map = IntMapBuilder::new()
            .put(1, self.number().to_value())
            .put(2, self.hash().to_value());
        // The two keys differ, so this cannot fail.
        map.build().unwrap_or(Value::Null)
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        let map = Entries::of(value, field)?;
        MapMark::new(map.must(1, "number")?, map.must(2, "hash")?)
            .map_err(|_| Bad::NotAllowed { field: "hash" })
    }
}

/// The secret of an account that somebody has paid for and that nobody has opened yet. Whoever shows it is the first one in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Voucher([u8; 32]);

impl Voucher {
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> Voucher {
        Voucher(bytes)
    }

    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

/// It is a secret, so it does not show itself.
impl fmt::Debug for Voucher {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("Voucher(..)")
    }
}

impl Worth for Voucher {
    const KIND: Kind = Kind::Exactly(32);

    fn to_value(&self) -> Value {
        Value::Bytes(self.0.to_vec())
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        bytes_of::<32>(value, field).map(Voucher)
    }
}

/// Which key of a space or of a group is meant. The first is 1, and each removal of a member makes the next one.
impl Worth for Epoch {
    const KIND: Kind = Kind::Number {
        least: 1,
        most: u32::MAX as u64,
    };

    fn to_value(&self) -> Value {
        Value::Uint(u64::from(self.get()))
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        u32::try_from(number(value, field)?)
            .ok()
            .and_then(Epoch::new)
            .ok_or(Bad::OverLimit { field })
    }
}

/// The name of an object of a space's repository, `log/00000000000000a7-3f9c`: one to four parts between slashes, each of lower case
/// letters, digits, `.`, `_` and `-`, and each beginning with a letter or a digit.
///
/// It comes from a stranger, so it can say nothing else: no `..`, no slash at an end, no capital letter that a Mac would take for the small
/// one. It is a key in a database. There is no way from here to a path; a program that keeps such objects as files makes one with
/// `azlin_beneath::Rel::parse`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RepositoryName(String);

/// Why a text is no [`RepositoryName`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoName {
    #[error("it is empty or has more than 160 bytes")]
    Length,
    #[error("it has more than four parts")]
    Parts,
    #[error("a part is empty or does not begin with a small letter or a digit")]
    Begin,
    #[error(
        "it has something else than small letters, digits, `.`, `_` and `-` between its slashes"
    )]
    Sign,
}

impl RepositoryName {
    /// # Errors
    ///
    /// The first rule that the text breaks.
    pub fn parse(text: &str) -> Result<RepositoryName, NoName> {
        if text.is_empty() || text.len() > REPOSITORY_NAME_MOST as usize {
            return Err(NoName::Length);
        }
        let plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit();
        for (at, part) in text.split('/').enumerate() {
            if at >= REPOSITORY_NAME_PARTS {
                return Err(NoName::Parts);
            }
            if !part.bytes().next().is_some_and(plain) {
                return Err(NoName::Begin);
            }
            if !part
                .bytes()
                .all(|byte| plain(byte) || b"._-".contains(&byte))
            {
                return Err(NoName::Sign);
            }
        }
        Ok(RepositoryName(text.to_string()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RepositoryName {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.0)
    }
}

impl Worth for RepositoryName {
    const KIND: Kind = Kind::Text {
        least: 1,
        most: REPOSITORY_NAME_MOST,
    };

    fn to_value(&self) -> Value {
        Value::Text(self.0.clone())
    }

    fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
        let text = value.as_text().ok_or(Bad::OtherKind { field })?;
        RepositoryName::parse(text).map_err(|_| Bad::NotAllowed { field })
    }
}

choice! {
    /// Which object of a space.
    #[derive(PartialOrd, Ord, Hash)]
    ObjectName {
        /// A pack with the pieces of files.
        1 Pack { id: PackId },
        /// A part of the repository: an entry of its log, a checkpoint.
        2 Repository { name: RepositoryName },
        /// A file that came in through a file request, as its sender sealed it. `request_upload` makes it and never `pack_commit`.
        3 Drop { request: RequestId, drop: DropId },
    }
}
