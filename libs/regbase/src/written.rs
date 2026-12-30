//! How the values of this crate are written inside a signed thing or a message: one form for all of
//! them, so that two programs never write the same place in two ways.
//!
//! - A struct is a map whose keys are the numbers of its fields, beginning at 1 and without a hole. A
//!   place is `{1: 57, 2: h'..48 bytes..', 3: 2}`.
//! - A choice is a list: the number of the case first, then its parts. A pack is `[1, h'..16
//!   bytes..']`.
//! - A word is its number: the recovery with a code is `1`.
//!
//! A reader takes exactly the fields it knows. A map with a field more or a field less is refused as
//! a whole, because a field that is left out without a word is how somebody is lied to.
//!
//! ```
//! use azlin_regbase::{Way, Written};
//!
//! assert_eq!(Way::from_value(&Way::Contacts.to_value()), Ok(Way::Contacts));
//! ```

use azlin_cbor::{IntMapBuilder, Value};
use azlin_content::{PackId, PackName};
use azlin_keys::{AccountId, DeviceId, GroupId, MemberId, SpaceId};
use azlin_seams::{ChainSeq, Epoch, Hash48, RestoreEpoch};

use crate::{
    document::{SignatureSet, SignerId, SignerPublic},
    ids::{DropId, LogName, MetaGroupId, PeerId, RecordNumber, RequestId},
    time::LeaderTime,
};

/// Why a value could not be read. No case carries any of the bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotRead {
    /// A number where bytes belong, a list where a map belongs.
    #[error("the value is of another kind")]
    OtherKind,
    /// A field is missing, or there is one that nobody knows.
    #[error("the value does not have exactly the fields that it should have")]
    Fields,
    /// A number, a length or a count outside of its limits.
    #[error("the value is outside of its limits")]
    OverLimit,
    /// The number of a case or of a word that nobody knows.
    #[error("the value is a case that nobody knows")]
    UnknownCase,
    /// The right kind and within its limits, and still no value of this type: a name with `..`, a
    /// place with a hash of zeros, one signature where two belong.
    #[error("the value is not allowed here")]
    NotAllowed,
}

/// A value with one form in the codec of the signed formats.
///
/// Caller: azlin-wire (its fields), the entries of the team log and of the member lists, the papers of
/// azlin-creds, the records of azlin-sync-node.
pub trait Written: Sized {
    /// The value as it is written.
    fn to_value(&self) -> Value;

    /// The value that was written.
    ///
    /// # Errors
    ///
    /// [`NotRead`]: it is no value of this type.
    fn from_value(value: &Value) -> Result<Self, NotRead>;
}

/// A struct: its fields in the order of their numbers, the first one is number 1.
pub fn group<const N: usize>(fields: [Value; N]) -> Value {
    let map = (1u64..)
        .zip(fields)
        .fold(IntMapBuilder::new(), |map, (key, field)| {
            map.put(key, field)
        });
    // The keys rise and none is 0, and nothing else can fail. A reader refuses `Null`.
    map.build().unwrap_or(Value::Null)
}

/// The fields of a struct with exactly the keys 1 to `N`.
///
/// # Errors
///
/// [`NotRead::OtherKind`] for something else than a map, [`NotRead::Fields`] for other keys.
pub fn fields<const N: usize>(value: &Value) -> Result<[&Value; N], NotRead> {
    let map = value.as_map().ok_or(NotRead::OtherKind)?;
    if map.len() != N {
        return Err(NotRead::Fields);
    }
    let mut found = Vec::with_capacity(N);
    for (key, (is, field)) in (1u64..).zip(map.iter()) {
        // The codec keeps the keys of a map in order, so the first one that is not the next number
        // is a hole or a field that nobody knows.
        if is.as_uint() != Some(key) {
            return Err(NotRead::Fields);
        }
        found.push(field);
    }
    <[&Value; N]>::try_from(found).map_err(|_| NotRead::Fields)
}

/// A choice: the number of the case and its parts.
pub fn case<const N: usize>(number: u64, parts: [Value; N]) -> Value {
    let mut list = Vec::with_capacity(N.saturating_add(1));
    list.push(Value::Uint(number));
    list.extend(parts);
    Value::Array(list)
}

/// The number of the case of a choice, and what follows it, for [`parts`].
///
/// # Errors
///
/// [`NotRead::OtherKind`] for something else than a list that begins with a number.
pub fn case_of(value: &Value) -> Result<(u64, &[Value]), NotRead> {
    let (number, rest) = value
        .as_array()
        .and_then(<[Value]>::split_first)
        .ok_or(NotRead::OtherKind)?;
    Ok((number.as_uint().ok_or(NotRead::OtherKind)?, rest))
}

/// Exactly `N` parts of a case.
///
/// # Errors
///
/// [`NotRead::Fields`] for more or fewer.
pub fn parts<const N: usize>(rest: &[Value]) -> Result<&[Value; N], NotRead> {
    <&[Value; N]>::try_from(rest).map_err(|_| NotRead::Fields)
}

/// A hash that names something. Zeros are the hash of "there is none", and a signed thing never
/// names that.
///
/// # Errors
///
/// [`NotRead::NotAllowed`] for a hash of zeros.
pub fn hash_of_something(value: &Value) -> Result<Hash48, NotRead> {
    let hash = Hash48::from_value(value)?;
    if hash.is_zero() {
        return Err(NotRead::NotAllowed);
    }
    Ok(hash)
}

/// An id or a hash of a fixed length.
macro_rules! written_bytes {
    ($($name:ident,)+) => {
        $(impl Written for $name {
            fn to_value(&self) -> Value {
                Value::Bytes(self.as_bytes().to_vec())
            }

            fn from_value(value: &Value) -> Result<Self, NotRead> {
                let bytes = value.as_bytes().ok_or(NotRead::OtherKind)?;
                bytes
                    .try_into()
                    .map($name::from_bytes)
                    .map_err(|_| NotRead::OverLimit)
            }
        })+
    };
}

written_bytes! {
    AccountId,
    DeviceId,
    DropId,
    GroupId,
    Hash48,
    LogName,
    MemberId,
    PackId,
    PackName,
    PeerId,
    RequestId,
    SignerId,
    SpaceId,
}

/// A counter of which every number is allowed, 0 too.
macro_rules! written_number {
    ($($name:ident,)+) => {
        $(impl Written for $name {
            fn to_value(&self) -> Value {
                Value::Uint(self.get())
            }

            fn from_value(value: &Value) -> Result<Self, NotRead> {
                value.as_uint().map($name::new).ok_or(NotRead::OtherKind)
            }
        })+
    };
}

written_number! {
    RestoreEpoch,
}

/// The number of an entry in the text of that same entry, in the three fields of a [`Place`](crate::Place), and in the
/// rows of a team under the root in a signed head, which has the hash of the newest entry beside the root.
///
/// A signed thing that names *another* entry by its number alone does not compile, because a
/// [`ChainSeq`] has no form of its own. A hacked server can show Anna and Carl two entries with the number
/// 57, and both would sign "I had read up to 57" without noticing. So whoever names an entry signs its place,
/// with the hash.
///
/// ```compile_fail
/// use azlin_regbase::Written;
///
/// let read_up_to = azlin_seams::ChainSeq::new(57).to_value();
/// ```
///
/// Caller: the text of an entry of a team log and of a member list, a head, a place, a row of a team. A gate of azlin-srcgate
/// has the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnNumber(pub ChainSeq);

impl Written for OwnNumber {
    fn to_value(&self) -> Value {
        Value::Uint(self.0.get())
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        value
            .as_uint()
            .map(|number| OwnNumber(ChainSeq::new(number)))
            .ok_or(NotRead::OtherKind)
    }
}

impl Written for MetaGroupId {
    fn to_value(&self) -> Value {
        Value::Uint(u64::from(self.get()))
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let number = value.as_uint().ok_or(NotRead::OtherKind)?;
        u16::try_from(number)
            .map(MetaGroupId::new)
            .map_err(|_| NotRead::OverLimit)
    }
}

/// Seconds since 1970 by the clock of the leader.
impl Written for LeaderTime {
    fn to_value(&self) -> Value {
        Value::Uint(self.as_secs())
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        value
            .as_uint()
            .map(LeaderTime::from_secs)
            .ok_or(NotRead::OtherKind)
    }
}

/// Which key of a space or of a person. The first one is 1.
impl Written for Epoch {
    fn to_value(&self) -> Value {
        Value::Uint(u64::from(self.get()))
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let number = value.as_uint().ok_or(NotRead::OtherKind)?;
        u32::try_from(number)
            .map_or(None, Epoch::new)
            .ok_or(NotRead::OverLimit)
    }
}

impl Written for RecordNumber {
    fn to_value(&self) -> Value {
        Value::Uint(self.get())
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let number = value.as_uint().ok_or(NotRead::OtherKind)?;
        RecordNumber::new(number).ok_or(NotRead::OverLimit)
    }
}

/// A key with one half of two is refused here already.
impl Written for SignerPublic {
    fn to_value(&self) -> Value {
        Value::Bytes(self.to_bytes())
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let bytes = value.as_bytes().ok_or(NotRead::OtherKind)?;
        SignerPublic::from_bytes(bytes).map_err(|_| NotRead::NotAllowed)
    }
}

/// A set with one signature of two is refused here already.
impl Written for SignatureSet {
    fn to_value(&self) -> Value {
        Value::Bytes(self.as_bytes().to_vec())
    }

    fn from_value(value: &Value) -> Result<Self, NotRead> {
        let bytes = value.as_bytes().ok_or(NotRead::OtherKind)?;
        SignatureSet::from_bytes(bytes).map_err(|_| NotRead::NotAllowed)
    }
}
