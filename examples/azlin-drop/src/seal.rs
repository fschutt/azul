//! The two calls of the role `drop.seal`: seal a message to a drive's public drop key, and open it
//! with the secret. A file is `header (24) || payload` ([`crate::header`], [`crate::suite`]).

use zeroize::Zeroizing;

use crate::{
    entropy::Entropy,
    error::DropError,
    header::{Header, HEADER_LEN},
    keys::{DropPublic, DropSecret},
    suite::{self, PAYLOAD_FIXED, TAG_LEN},
};

/// The most a sealed file may weigh: 64 MiB, the cap of a drop.
pub const MAX_SEALED: usize = 64 << 20;
/// What sealing adds to a plaintext: the header, the key halves, the nonce, the length, the tag.
pub const OVERHEAD: usize = HEADER_LEN + PAYLOAD_FIXED + TAG_LEN;
/// The most plaintext a drop holds.
pub const MAX_PLAINTEXT: usize = MAX_SEALED - OVERHEAD;

/// `plaintext` sealed to `to`, bound to `ctx` (for a drop: `drop:<object name>`): the whole file.
///
/// # Errors
///
/// [`DropError::TooLarge`] before any random byte is drawn, then [`DropError::Entropy`],
/// [`DropError::NonContributory`], [`DropError::BadPublicKey`] and the errors of the cipher. On an
/// error nothing is returned.
pub fn seal(
    to: &DropPublic,
    ctx: &[u8],
    plaintext: &[u8],
    ent: &mut dyn Entropy,
) -> Result<Vec<u8>, DropError> {
    if plaintext.len() > MAX_PLAINTEXT {
        return Err(DropError::TooLarge { max: MAX_PLAINTEXT });
    }
    let suite_row = suite::suite(to.suite())?;
    let header = Header::envelope(suite_row.id, to.key_id()).encode();
    let payload = suite::seal_payload(to.bundle(), &header, ctx, plaintext, ent)?;
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(&header);
    out.extend_from_slice(&payload);
    Ok(out)
}

/// The header of a sealed file, without opening it: which suite and which key it is sealed to.
///
/// # Errors
///
/// The errors of [`Header::decode`].
pub fn peek_header(sealed: &[u8]) -> Result<Header, DropError> {
    Header::decode(sealed)
}

/// The plaintext of `sealed` for `secret`, if its suite is in `accepted`.
///
/// # Errors
///
/// [`DropError::TooLarge`] for a file over the cap, the errors of [`Header::decode`],
/// [`DropError::UnknownSuite`] for a suite this crate does not know and [`DropError::Refused`]
/// for one the caller did not list, [`DropError::WrongKey`] when the file names another key,
/// [`DropError::Auth`] when a byte, the context or the key is not the one it was sealed with.
pub fn open(
    secret: &DropSecret,
    accepted: &[u16],
    ctx: &[u8],
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>, DropError> {
    if sealed.len() > MAX_SEALED {
        return Err(DropError::TooLarge { max: MAX_SEALED });
    }
    let header = Header::decode(sealed)?;
    suite::suite(header.suite)?;
    if !accepted.contains(&header.suite) {
        return Err(DropError::Refused(header.suite));
    }
    if header.suite != secret.suite() {
        return Err(DropError::WrongKey);
    }
    if header.key_id != secret.public()?.key_id() {
        return Err(DropError::WrongKey);
    }
    let head = sealed.get(..HEADER_LEN).ok_or(DropError::Truncated)?;
    let payload = sealed.get(HEADER_LEN..).ok_or(DropError::Truncated)?;
    suite::open_payload(secret.expose(), head, ctx, payload)
}
