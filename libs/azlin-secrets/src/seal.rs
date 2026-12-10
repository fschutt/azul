//! The envelope of a stored value.
//!
//! ```text
//! 24 bytes   AZX header: envelope, format 1, suite 3, the root key's id
//!  2 bytes   length n of the wrapped data key (big endian)
//!  n bytes   AZX header: key record, format 1, suite 4, the root key's id
//!            the data key, encrypted with the root key (suite 4's cipher)
//!  rest      the value, encrypted with the data key (suite 3's cipher)
//! ```
//!
//! Both encryptions are bound to the headers and to the caller's `context`, which names the
//! secret: a record moved to another name, scope or version does not open.

use azul_crypto::{
    aead::{aead_open, aead_seal, AeadAlg, KEY_BYTES},
    header::{Header, Kind, HEADER_BYTES},
    limits::Limits,
    registry::{self, SUITE_ROOT_1024, SUITE_STRONG_1024},
    rng::{OsRng, Rng},
    KeyId, SuiteId,
};
use zeroize::Zeroizing;

const FORMAT: u8 = 1;

/// The root key of a store. It lives in the keyring only.
pub(crate) type RootKey = Zeroizing<[u8; KEY_BYTES]>;

/// Why a record did not open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Unopened;

/// Fresh random bytes; `None` if the system has none.
pub(crate) fn random(bytes: &mut [u8]) -> Option<()> {
    OsRng.fill(bytes).ok()
}

pub(crate) fn new_root_key() -> Option<RootKey> {
    let mut key = Zeroizing::new([0u8; KEY_BYTES]);
    random(&mut *key)?;
    Some(key)
}

fn cipher(suite: SuiteId) -> Option<AeadAlg> {
    registry::suite(suite)
        .and_then(|suite| AeadAlg::from_id(suite.aead))
        .ok()
}

fn key_id(root: &[u8; KEY_BYTES]) -> KeyId {
    let mut named = Zeroizing::new(b"azlin-secrets/1 root key".to_vec());
    named.extend_from_slice(root);
    KeyId::of_bundle(SUITE_ROOT_1024, &named)
}

pub(crate) fn seal(root: &[u8; KEY_BYTES], context: &str, value: &[u8]) -> Option<Vec<u8>> {
    let id = key_id(root);
    let record = Header::new(Kind::Envelope, FORMAT, SUITE_STRONG_1024, id).to_bytes();
    let wrapper = Header::new(Kind::KeyRecord, FORMAT, SUITE_ROOT_1024, id).to_bytes();
    let data_key = new_root_key()?;

    let bound = [&record[..], &wrapper[..], context.as_bytes()].concat();
    let mut wrapped = wrapper.to_vec();
    wrapped.extend(
        aead_seal(
            cipher(SUITE_ROOT_1024)?,
            root,
            &bound,
            &data_key[..],
            &Limits::default(),
            &mut OsRng,
        )
        .ok()?,
    );

    let bound = [&record[..], &wrapped[..], context.as_bytes()].concat();
    let body = aead_seal(
        cipher(SUITE_STRONG_1024)?,
        &data_key[..],
        &bound,
        value,
        &Limits::default(),
        &mut OsRng,
    )
    .ok()?;

    let length = u16::try_from(wrapped.len()).ok()?.to_be_bytes();
    Some([&record[..], &length[..], &wrapped[..], &body[..]].concat())
}

pub(crate) fn open(
    root: &[u8; KEY_BYTES],
    context: &str,
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>, Unopened> {
    let id = key_id(root);
    let record = Header::from_bytes(sealed).map_err(|_| Unopened)?;
    record
        .accepted(Kind::Envelope, FORMAT, &[SUITE_STRONG_1024])
        .map_err(|_| Unopened)?;
    if record.key_id != id {
        return Err(Unopened);
    }
    let (record_bytes, rest) = sealed.split_at(HEADER_BYTES);
    let [high, low, rest @ ..] = rest else {
        return Err(Unopened);
    };
    let length = usize::from(u16::from_be_bytes([*high, *low]));
    if length <= HEADER_BYTES || length > rest.len() {
        return Err(Unopened);
    }
    let (wrapped, body) = rest.split_at(length);
    let wrapper = Header::from_bytes(wrapped).map_err(|_| Unopened)?;
    wrapper
        .accepted(Kind::KeyRecord, FORMAT, &[SUITE_ROOT_1024])
        .map_err(|_| Unopened)?;
    let (wrapper_bytes, wrapped_key) = wrapped.split_at(HEADER_BYTES);

    let bound = [record_bytes, wrapper_bytes, context.as_bytes()].concat();
    let data_key = aead_open(
        cipher(SUITE_ROOT_1024).ok_or(Unopened)?,
        root,
        &bound,
        wrapped_key,
        &Limits::default(),
    )
    .map_err(|_| Unopened)?;
    let data_key: Zeroizing<[u8; KEY_BYTES]> =
        Zeroizing::new(data_key.to_vec().try_into().map_err(|_| Unopened)?);

    let bound = [record_bytes, wrapped, context.as_bytes()].concat();
    let value = aead_open(
        cipher(SUITE_STRONG_1024).ok_or(Unopened)?,
        &data_key[..],
        &bound,
        body,
        &Limits::default(),
    )
    .map_err(|_| Unopened)?;
    Ok(Zeroizing::new(value.to_vec()))
}

#[cfg(test)]
#[path = "seal_test.rs"]
mod tests;
