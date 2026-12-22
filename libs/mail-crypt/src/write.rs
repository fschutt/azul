//! Writing PGP/MIME (RFC 3156): signed, encrypted, both, and the copies of a message that are kept.
//!
//! The app's builder makes the message as always; it is cut here into the part that is protected and the
//! header fields that stay outside ([`crate::protect`]). The app never puts a signature or a
//! ciphertext together itself.

use azul_crypto::Rng;

use crate::{
    armor::{self, Kind},
    engine::{Cert, Engine, SecretKey},
    error::Error,
    limits::Limits,
    mime::Entity,
    protect::{is_field_text, protect, Mode, Protected},
    text::{crlf, Lines},
};

/// What every way of writing needs.
pub struct Writer<'a> {
    pub engine: &'a dyn Engine,
    /// Signs the message; `None`: not signed.
    pub signer: Option<&'a SecretKey>,
    /// The value of the `Autocrypt` field ([`crate::autocrypt::field`]); it stands outside.
    pub autocrypt: Option<String>,
    /// The `Autocrypt-Gossip` lines for the inside of an encrypted message.
    pub gossip: Vec<String>,
    pub now: i64,
    pub limits: &'a Limits,
}

impl Writer<'_> {
    /// The message encrypted to `to` (one copy of [`crate::plan::copies`]), signed inside when there
    /// is a signer.
    ///
    /// # Errors
    ///
    /// The engine's, and `Malformed` for a message that does not read.
    pub fn encrypted(&self, message: &[u8], to: &[&Cert], rng: &mut dyn Rng) -> Result<Vec<u8>, Error> {
        let cut = protect(&crlf(message), Mode::Cipher, &self.gossip, self.limits)?;
        self.seal(&cut, to, self.signer, self.autocrypt.as_deref(), rng)
    }

    /// The message as it is kept (a draft, the copy a crash is recovered from, the sender's own copy with
    /// the Bcc recipients): encrypted to the own key alone, not signed, and nothing outside but the
    /// sender, the date and the Message-ID.
    ///
    /// # Errors
    ///
    /// As [`Writer::encrypted`].
    pub fn kept(&self, message: &[u8], own: &Cert, rng: &mut dyn Rng) -> Result<Vec<u8>, Error> {
        let cut = protect(&crlf(message), Mode::Kept, &[], self.limits)?;
        self.seal(&cut, &[own], None, None, rng)
    }

    /// The message signed and readable by all.
    ///
    /// # Errors
    ///
    /// `KeyMissing` without a signer, the engine's, and `Malformed`.
    pub fn signed(&self, message: &[u8], rng: &mut dyn Rng) -> Result<Vec<u8>, Error> {
        let signer = self.signer.ok_or(Error::KeyMissing)?;
        let cut = protect(&crlf(message), Mode::Clear, &[], self.limits)?;
        let payload = seven_bit(&cut.payload, self.limits, 0)?;
        let detached = self.engine.sign(&payload, signer, self.now, rng)?;
        let boundary = boundary(&payload, rng)?;
        let mut out = head(&cut, self.autocrypt.as_deref())?;
        out.extend_from_slice(
            format!(
                "Content-Type: multipart/signed; micalg=\"{}\";\r\n protocol=\"application/pgp-signature\";\r\n boundary=\"{boundary}\"\r\n\r\n\
                 This is an OpenPGP/MIME signed message (RFC 3156).\r\n--{boundary}\r\n",
                detached.micalg
            )
            .as_bytes(),
        );
        out.extend_from_slice(&payload);
        out.extend_from_slice(
            format!(
                "\r\n--{boundary}\r\nContent-Type: application/pgp-signature; name=\"signature.asc\"\r\n\
                 Content-Description: OpenPGP digital signature\r\nContent-Disposition: attachment; filename=\"signature.asc\"\r\n\r\n{}\r\n--{boundary}--\r\n",
                armor::write(Kind::Signature, &detached.signature)
            )
            .as_bytes(),
        );
        Ok(out)
    }

    fn seal(&self, cut: &Protected, to: &[&Cert], signer: Option<&SecretKey>, autocrypt: Option<&str>, rng: &mut dyn Rng) -> Result<Vec<u8>, Error> {
        let sealed = self.engine.seal(&cut.payload, to, signer, self.now, rng)?;
        let armored = armor::write(Kind::Message, &sealed);
        let boundary = boundary(armored.as_bytes(), rng)?;
        let mut out = head(cut, autocrypt)?;
        out.extend_from_slice(
            format!(
                "Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\";\r\n boundary=\"{boundary}\"\r\n\r\n\
                 This is an OpenPGP/MIME encrypted message (RFC 3156).\r\n--{boundary}\r\n\
                 Content-Type: application/pgp-encrypted\r\nContent-Description: PGP/MIME version identification\r\n\r\nVersion: 1\r\n\r\n--{boundary}\r\n\
                 Content-Type: application/octet-stream; name=\"encrypted.asc\"\r\nContent-Description: OpenPGP encrypted message\r\n\
                 Content-Disposition: inline; filename=\"encrypted.asc\"\r\n\r\n{armored}\r\n--{boundary}--\r\n"
            )
            .as_bytes(),
        );
        Ok(out)
    }
}

/// The header fields outside, up to MIME's `Content-Type`.
fn head(cut: &Protected, autocrypt: Option<&str>) -> Result<Vec<u8>, Error> {
    let mut out = cut.outside.clone();
    if let Some(value) = autocrypt {
        if !is_field_text(&value.replace("\r\n ", "")) {
            return Err(Error::Malformed("autocrypt"));
        }
        out.extend_from_slice(b"Autocrypt: ");
        out.extend_from_slice(value.as_bytes());
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"MIME-Version: 1.0\r\n");
    Ok(out)
}

/// A boundary that does not occur in `content`.
fn boundary(content: &[u8], rng: &mut dyn Rng) -> Result<String, Error> {
    for _ in 0..4 {
        let mut random = [0u8; 18];
        rng.fill(&mut random)?;
        let hex: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let boundary = format!("=_azlin_{hex}");
        if !content.windows(boundary.len()).any(|w| w == boundary.as_bytes()) {
            return Ok(boundary);
        }
    }
    Err(Error::Rng)
}

/// Whether a body passes every mail server unchanged: ASCII, short lines, no blank at the end of a line
/// (it is cut on the way) and no line that starts with `From ` (it gets a `>`). RFC 3156, section 5.
fn passes(body: &[u8]) -> bool {
    Lines::new(body).all(|line| {
        line.bytes.len() <= 990
            && !line.bytes.starts_with(b"From ")
            && !matches!(line.bytes.last(), Some(b' ' | b'\t'))
            && line.bytes.iter().all(|b| matches!(b, 0x20..=0x7e | b'\t'))
    })
}

/// The part in a form no server on the way changes: a leaf that could be changed is written in base64.
///
/// # Errors
///
/// `Malformed` for a header that is not ASCII or a multipart without its boundary, `TooLarge` for
/// multiparts nested too deep.
fn seven_bit(raw: &[u8], limits: &Limits, depth: usize) -> Result<Vec<u8>, Error> {
    crate::error::cap("mime-depth", depth, limits.mime_depth)?;
    let entity = Entity::parse(raw, limits)?;
    let head_len = raw.len() - entity.body.len();
    let head = raw.get(..head_len).unwrap_or_default();
    if !head.is_ascii() || head.contains(&0) {
        return Err(Error::Malformed("head-not-ascii"));
    }
    let kind = entity.content_type()?;
    if kind.is_multipart() {
        let boundary = kind.param("boundary").ok_or(Error::Malformed("boundary"))?;
        let mut out = head.to_vec();
        for part in entity.parts(limits)? {
            out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            out.extend_from_slice(&seven_bit(part, limits, depth + 1)?);
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
        return Ok(out);
    }
    if passes(entity.body) {
        return Ok(raw.to_vec());
    }
    let decoded = entity.decoded()?;
    let mut out = Vec::with_capacity(decoded.len() * 4 / 3 + head.len() + 64);
    for field in entity.fields.iter().filter(|f| f.name != "content-transfer-encoding") {
        out.extend_from_slice(field.raw);
    }
    out.extend_from_slice(b"Content-Transfer-Encoding: base64\r\n\r\n");
    use base64::Engine as _;
    let encoded = base64::engine::general_purpose::STANDARD.encode(decoded);
    for line in encoded.as_bytes().chunks(76) {
        out.extend_from_slice(line);
        out.extend_from_slice(b"\r\n");
    }
    Ok(out)
}

#[cfg(test)]
#[path = "write_test.rs"]
mod write_test;
