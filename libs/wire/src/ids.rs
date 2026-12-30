//! The ids, hashes and counters that only this protocol has. Those of accounts, spaces and packs come from the crates that own them.

use std::{fmt, num::NonZeroU64};

use azlin_cbor::{IntMapBuilder, Value};
use azlin_chain::TimeQuestion;
pub use azlin_cluster_map::{
    mark::{MapEpoch, MapMark},
    names::MapHash,
};
use azlin_content::{PackId, PackName};
use azlin_links::{PublicLinkId, Slug, ID_BITS, SLUG_MAX_LEN, SLUG_MIN_LEN};
use azlin_regbase::{
    AccountId, DeviceId, LeaderTime, LogIndex, MemberId, MetaGroupEpoch, MetaGroupId, NotRead,
    RegionId, SignatureSet, SignerId, SpaceId, UserGroupId, Written,
};
use azlin_seams::{ChainSeq, Epoch, Hash48, KeyId, PolicyEpoch, RestoreEpoch};

use crate::{
    bad::Bad,
    head::{Entries, Worth},
    limits::SIGNATURES_MOST,
    shape::Kind,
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
    KeyId = 32,
    SignerId = 48,
    Hash48 = 48,
    TimeQuestion = 32,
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
    /// A stripe, a part of an object of at most 4 MiB. The node draws it, so nobody chooses the disks on which it lies.
    StripeId = 16,
    /// The BLAKE3 hash of a stripe or of a shard.
    ShardHash = 32,
    /// What a desk of a server drew when it was set up, see [`crate::verbs::NodeOrderAnswer`]. It is random and no secret.
    DeskSalt = 32,
    /// A hash of the tree over the rows of a restore. It is SHA-384, `azlin_merkle::TreeAlg::Sha384`, and there is no field for another one.
    TreeHash = 48,
    /// A hash over a part of the list of spaces, see [`crate::verbs::SpaceRange`].
    Fingerprint = 32,
    /// The public key of a chip on P-256 as SEC1 writes it without compression: the byte 4 and the two coordinates.
    ChipPublic = 65,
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
    const KIND: Kind = group! {
        1 number: MapEpoch,
        2 hash: MapHash,
    };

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

/// What signed things name too belongs to azlin-regbase, and a message reads and writes it in the same form: the names of the objects, a place in a signed
/// list, the end of a log, who signs beside the author.
pub use azlin_regbase::{
    Again, CosignedBy, Cosigner, DropId, LogName, Named, NoName, ObjectClass, ObjectName,
    PasskeyDocument, PasskeyId, PasskeyProof, PasskeySignature, PeerAddress, PeerId, Place,
    RecordNumber, RecordPlace, RepositoryName, RequestId, Way,
};

fn not_read(why: NotRead, field: &'static str) -> Bad {
    match why {
        NotRead::OtherKind | NotRead::Fields => Bad::OtherKind { field },
        NotRead::OverLimit => Bad::OverLimit { field },
        NotRead::UnknownCase => Bad::UnknownWord { field },
        NotRead::NotAllowed => Bad::NotAllowed { field },
    }
}

/// A type that azlin-regbase writes. Here it gets only its limits, which [`crate::scan`] checks before anything is read.
macro_rules! written {
    ($($name:ident: $kind:expr,)+) => {
        $(impl Worth for $name {
            const KIND: Kind = $kind;

            fn to_value(&self) -> Value {
                Written::to_value(self)
            }

            fn from_value(value: &Value, field: &'static str) -> Result<Self, Bad> {
                <$name as Written>::from_value(value).map_err(|why| not_read(why, field))
            }
        })+
    };
}

written! {
    RequestId: Kind::Exactly(16),
    DropId: Kind::Exactly(16),
    LogName: Kind::Exactly(16),
    RecordNumber: Kind::Number {
        least: 1,
        most: u64::MAX,
    },
    RepositoryName: Kind::Text {
        least: 1,
        most: RepositoryName::MOST as u32,
    },
    ObjectClass: Kind::Word(&[(1, "Pack"), (2, "Repository"), (3, "Drop"), (4, "Records")]),
    ObjectName: cases! {
        1 Pack { id: PackId },
        2 Repository { name: RepositoryName },
        3 Drop { request: RequestId, drop: DropId },
    },
    Named: group! {
        1 name: ObjectName,
        2 hash: PackName,
    },
    Place: group! {
        1 seq: ChainSeq,
        2 hash: Hash48,
        3 restores: RestoreEpoch,
    },
    RecordPlace: group! {
        1 number: RecordNumber,
        2 running: Hash48,
    },
    Again: Kind::Word(&[(1, "Now"), (2, "Already")]),
    Way: Kind::Word(&[(1, "Code"), (2, "Contacts")]),
    PasskeyId: Kind::Bytes {
        least: 1,
        most: PasskeyId::MOST as u32,
    },
    PasskeyDocument: Kind::Bytes {
        least: 1,
        most: PasskeyDocument::MOST as u32,
    },
    PasskeySignature: Kind::Bytes {
        least: 1,
        most: PasskeySignature::MOST as u32,
    },
    PasskeyProof: group! {
        1 passkey: PasskeyId,
        2 client_data: PasskeyDocument,
        3 authenticator_data: PasskeyDocument,
        4 signature: PasskeySignature,
    },
    CosignedBy: cases! {
        1 Device { device: DeviceId },
        2 Recovery { member: MemberId, way: Way },
    },
    SignatureSet: Kind::Bytes {
        least: 1,
        most: SIGNATURES_MOST,
    },
    Cosigner: group! {
        1 by: CosignedBy,
        2 signatures: SignatureSet,
    },
    PeerId: Kind::Exactly(32),
    // `until` is at most an hour ahead, and `PeerAddress::check` looks at it.
    PeerAddress: group! {
        1 device: DeviceId,
        2 peer: PeerId,
        3 until: LeaderTime,
        4 signatures: SignatureSet,
    },
}
