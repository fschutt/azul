//! The bytes of what the metadata group signs: deterministic CBOR in the forms of `azlin_regbase::written`, so
//! one document has one text (planning/architecture.md section 5.1).

use core::num::NonZeroU64;

use azlin_cbor::{decode, encode, Limits, Value};
use azlin_regbase::NotRead;
use azlin_seams::Hash48;

use crate::signed::NoDocument;

/// The two heads and the time: at most seven fields, hashes of 48 bytes, and three levels.
pub(crate) const SMALL: Limits = Limits {
    max_input: 512,
    max_depth: 3,
    max_items: 8,
    max_total_items: 40,
    max_text: 64,
};

/// The bytes of a document.
pub(crate) fn write(value: &Value, limits: &Limits) -> Result<Vec<u8>, NoDocument> {
    encode(value, limits).map_err(|_| NoDocument::TooLong)
}

/// The value in the bytes of a document. The codec takes each value in one form only: a longer number, a map in
/// another order or a byte after the end is refused.
pub(crate) fn read(text: &[u8], limits: &Limits) -> Result<Value, NoDocument> {
    decode(text, limits).map_err(|_| NoDocument::Unreadable)
}

pub(crate) fn bytes(bytes: &[u8]) -> Value {
    Value::Bytes(bytes.to_vec())
}

pub(crate) fn exactly<const N: usize>(value: &Value) -> Result<[u8; N], NotRead> {
    let bytes = value.as_bytes().ok_or(NotRead::OtherKind)?;
    <[u8; N]>::try_from(bytes).map_err(|_| NotRead::OverLimit)
}

pub(crate) fn number(value: &Value) -> Result<u64, NotRead> {
    value.as_uint().ok_or(NotRead::OtherKind)
}

/// A number that begins at 1.
pub(crate) fn counted(value: &Value) -> Result<NonZeroU64, NotRead> {
    NonZeroU64::new(number(value)?).ok_or(NotRead::OverLimit)
}

/// The hash of something that is there. Zeros mean "none", and nobody signs that.
pub(crate) fn hash(value: &Value) -> Result<Hash48, NotRead> {
    let hash = Hash48::from_bytes(exactly(value)?);
    if hash.is_zero() {
        return Err(NotRead::NotAllowed);
    }
    Ok(hash)
}
