//! The look at OpenPGP packets before the library gets them.
//!
//! The library reads more than this app wants to use: old key versions, DSA and Elgamal, the curves of 448
//! bits, signatures over MD5 and SHA-1. Here the packets are framed (RFC 9580, section 4), and what
//! goes on is written new, from the packets that pass:
//!
//! - keys of version 4 and 6, RSA of 2048 to 8192 bits, ECDSA and ECDH on NIST P-256, P-384, P-521 and
//!   Brainpool P-256, P-384, EdDSA and ECDH on Curve25519, Ed25519, X25519;
//! - signatures of version 4 and 6 by one of these over SHA-2 or SHA-3. A REVOCATION over SHA-1 passes too:
//!   it can only take trust away;
//! - encrypted data with integrity protection;
//! - of what stands inside it, one text and its signatures ([`inside`]): compressed data is unpacked here, and
//!   every byte that comes out is counted.
//!
//! A subkey that does not pass is left out with its signatures; the rest of the key stays usable.

use core::ops::Range;
use std::{borrow::Cow, io::Read};

use zeroize::Zeroizing;

use crate::{
    engine::{Algorithm, KeyId, Recipients},
    error::{cap, Error},
    limits::Limits,
};

/// The packet types that are named here.
mod tag {
    pub const ENCRYPTED_KEY: u8 = 1;
    pub const SIGNATURE: u8 = 2;
    pub const PASSWORD_KEY: u8 = 3;
    pub const ONE_PASS: u8 = 4;
    pub const SECRET_KEY: u8 = 5;
    pub const PUBLIC_KEY: u8 = 6;
    pub const SECRET_SUBKEY: u8 = 7;
    pub const COMPRESSED: u8 = 8;
    pub const UNPROTECTED: u8 = 9;
    pub const MARKER: u8 = 10;
    pub const LITERAL: u8 = 11;
    pub const TRUST: u8 = 12;
    pub const USER_ID: u8 = 13;
    pub const PUBLIC_SUBKEY: u8 = 14;
    pub const USER_ATTRIBUTE: u8 = 17;
    pub const PROTECTED: u8 = 18;
    pub const GNUPG_AEAD: u8 = 20;
    pub const PADDING: u8 = 21;
}

/// A packet: its type, where it stands with its header, and its body. A body that comes in pieces is `None`, or
/// joined where [`Where::Inside`] asks for it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Packet<'a> {
    tag: u8,
    pub(crate) range: Range<usize>,
    body: Option<Cow<'a, [u8]>>,
}

/// Shows the kind and the place, never the content.
impl core::fmt::Debug for Packet<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "packet {} at {:?}", self.tag, self.range)
    }
}

/// Where the packets come from: it decides which of them may come in pieces.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Where {
    /// A file, a header field, a message from outside.
    Outside,
    /// The opened content of an encrypted message. GnuPG writes the text and the compressed data there in pieces, or
    /// without a length at all.
    Inside,
}

impl Where {
    fn may_be_in_pieces(self, tag: u8) -> bool {
        match self {
            Where::Outside => matches!(tag, tag::PROTECTED | tag::GNUPG_AEAD | tag::UNPROTECTED),
            Where::Inside => matches!(tag, tag::LITERAL | tag::COMPRESSED),
        }
    }
}

/// Reads bytes from the front.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    fn number(&mut self, bytes: usize) -> Option<usize> {
        self.take(bytes).map(|b| b.iter().fold(0usize, |n, b| n << 8 | usize::from(*b)))
    }
}

const BAD: Error = Error::Malformed("packet");

/// A length of the new form: how many bytes follow, and whether they are the last of the packet.
fn length(rest: &mut Bytes<'_>) -> Result<(usize, bool), Error> {
    let one = usize::from(rest.u8().ok_or(BAD)?);
    Ok(match one {
        0..=191 => (one, true),
        192..=223 => (((one - 192) << 8) + usize::from(rest.u8().ok_or(BAD)?) + 192, true),
        255 => (rest.number(4).ok_or(BAD)?, true),
        _ => (1 << (one & 31), false),
    })
}

/// Frames the packets of binary data.
pub(crate) fn frame<'a>(data: &'a [u8], limits: &Limits) -> Result<Vec<Packet<'a>>, Error> {
    frame_at(data, Where::Outside, limits)
}

fn frame_at<'a>(data: &'a [u8], place: Where, limits: &Limits) -> Result<Vec<Packet<'a>>, Error> {
    let mut out: Vec<Packet<'a>> = Vec::new();
    let mut rest = Bytes(data);
    while !rest.0.is_empty() {
        cap("packets", out.len() + 1, limits.packets)?;
        let start = data.len() - rest.0.len();
        let first = rest.u8().ok_or(BAD)?;
        if first & 0x80 == 0 {
            return Err(BAD);
        }
        let (tag, body) = if first & 0x40 == 0 {
            // The old form: a length of 1, 2 or 4 bytes. "To the end of the data" is refused outside: where a packet
            // ends would be a matter of taste. Inside the data ends where the integrity check says.
            let tag = (first >> 2) & 15;
            let len = match first & 3 {
                0 => rest.number(1).ok_or(BAD)?,
                1 => rest.number(2).ok_or(BAD)?,
                2 => rest.number(4).ok_or(BAD)?,
                _ if place == Where::Inside && place.may_be_in_pieces(tag) => rest.0.len(),
                _ => return Err(BAD),
            };
            (tag, Some(Cow::Borrowed(rest.take(len).ok_or(BAD)?)))
        } else {
            let tag = first & 63;
            let begin = Bytes(rest.0);
            let (mut total, mut in_pieces) = (0usize, false);
            let last = loop {
                let (len, last) = length(&mut rest)?;
                if !last && !place.may_be_in_pieces(tag) {
                    return Err(BAD);
                }
                in_pieces |= !last;
                let bytes = rest.take(len).ok_or(BAD)?;
                total += len;
                if last {
                    break bytes;
                }
            };
            let body = match (in_pieces, place) {
                (false, _) => Some(Cow::Borrowed(last)),
                (true, Where::Outside) => None,
                (true, Where::Inside) => {
                    // A second time through, now that the size is known: a buffer that grows would hold the text
                    // up to three times.
                    let mut joined = Vec::with_capacity(total);
                    let mut again = begin;
                    loop {
                        let (len, last) = length(&mut again)?;
                        joined.extend_from_slice(again.take(len).ok_or(BAD)?);
                        if last {
                            break;
                        }
                    }
                    Some(Cow::Owned(joined))
                }
            };
            (tag, body)
        };
        if tag == 0 {
            return Err(BAD);
        }
        out.push(Packet { tag, range: start..data.len() - rest.0.len(), body });
    }
    Ok(out)
}

/// The curves of ECDSA and ECDH, by their object identifiers as OpenPGP writes them.
static CURVES: [(&[u8], Algorithm); 5] = [
    (&[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07], Algorithm::Nist(256)),
    (&[0x2b, 0x81, 0x04, 0x00, 0x22], Algorithm::Nist(384)),
    (&[0x2b, 0x81, 0x04, 0x00, 0x23], Algorithm::Nist(521)),
    (&[0x2b, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x07], Algorithm::Brainpool(256)),
    (&[0x2b, 0x24, 0x03, 0x03, 0x02, 0x08, 0x01, 0x01, 0x0b], Algorithm::Brainpool(384)),
];
const ED25519_OLD: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0xda, 0x47, 0x0f, 0x01];
const CV25519_OLD: &[u8] = &[0x2b, 0x06, 0x01, 0x04, 0x01, 0x97, 0x55, 0x01, 0x05, 0x01];

/// The kind of a key packet (public or secret), when it is one this app uses.
pub(crate) fn algorithm_of(body: &[u8]) -> Option<Algorithm> {
    let mut body = Bytes(body);
    let version = body.u8()?;
    body.take(4)?;
    let algorithm = body.u8()?;
    match version {
        4 => {}
        6 => {
            body.take(4)?;
        }
        _ => return None,
    }
    let named = |body: &mut Bytes<'_>| {
        let len = usize::from(body.u8()?);
        let oid = body.take(len)?;
        CURVES.iter().find(|(known, _)| *known == oid).map(|(_, kind)| *kind)
    };
    match algorithm {
        1..=3 => {
            let bits = body.number(2)?;
            (2048..=8192).contains(&bits).then_some(Algorithm::Rsa(u16::try_from(bits).ok()?))
        }
        18 | 19 => {
            let len = usize::from(*body.0.first()?);
            if algorithm == 18 && body.0.get(1..=len) == Some(CV25519_OLD) {
                return Some(Algorithm::Curve25519);
            }
            named(&mut body)
        }
        22 => {
            let len = usize::from(body.u8()?);
            (body.take(len)? == ED25519_OLD).then_some(Algorithm::Curve25519)
        }
        25 => azul_crypto::compat::x25519_public_is_usable(body.take(32)?.try_into().ok()?).then_some(Algorithm::Curve25519),
        27 => {
            let usable = azul_crypto::compat::ed25519_public_check(body.take(32)?.try_into().ok()?) == azul_crypto::compat::Ed25519Public::Usable;
            usable.then_some(Algorithm::Curve25519)
        }
        _ => None,
    }
}

/// What is wrong with a signature packet, seen from outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    Passes,
    /// Over MD5, SHA-1 or RIPEMD-160.
    WeakHash,
    /// Of another version, or by an algorithm that is not used here.
    Unsupported,
}

/// The type and the look of a signature packet.
fn look_at_signature(body: &[u8]) -> (u8, Look) {
    let read = || {
        let mut body = Bytes(body);
        let version = body.u8()?;
        if version == 3 || version == 2 {
            // Of the time of MD5. The hash stands behind the key ID.
            body.u8()?;
            let kind = body.u8()?;
            body.take(4 + 8 + 1)?;
            let look = if is_weak(body.u8()?) { Look::WeakHash } else { Look::Unsupported };
            return Some((kind, look));
        }
        let (kind, algorithm, hash) = (body.u8()?, body.u8()?, body.u8()?);
        let look = match (version, algorithm, hash) {
            (_, _, hash) if is_weak(hash) => Look::WeakHash,
            (4 | 6, 1 | 3 | 19 | 22 | 27, 8 | 9 | 10 | 12 | 14) => Look::Passes,
            _ => Look::Unsupported,
        };
        Some((kind, look))
    };
    read().unwrap_or((0, Look::Unsupported))
}

fn is_weak(hash: u8) -> bool {
    matches!(hash, 1..=3)
}

/// The keys of a file or a header field, each as its own binary data, reduced to what passes. `secret`: they
/// may be secret keys.
///
/// # Errors
///
/// `Malformed` for data that is no sequence of keys, `Refused` when there are keys and none passes,
/// `TooLarge` above a cap.
pub(crate) fn keys(data: &[u8], secret: bool, limits: &Limits) -> Result<Vec<Vec<u8>>, Error> {
    cap("key-file", data.len(), limits.key_file)?;
    let packets = frame(data, limits)?;
    let mut out: Vec<Vec<u8>> = Vec::new();
    let mut seen = 0usize;
    // Whether the packets that follow belong to something that passed.
    let (mut in_key, mut in_part) = (false, false);
    for packet in &packets {
        let body = packet.body.as_deref().ok_or(BAD)?;
        let raw = data.get(packet.range.clone()).ok_or(BAD)?;
        let keep = match packet.tag {
            tag::PUBLIC_KEY | tag::SECRET_KEY => {
                if packet.tag == tag::SECRET_KEY && !secret {
                    return Err(Error::Refused("secret-key"));
                }
                seen += 1;
                cap("keys", seen, limits.keys_in_file)?;
                (in_key, in_part) = (algorithm_of(body).is_some(), true);
                if in_key {
                    out.push(Vec::new());
                }
                in_key
            }
            _ if seen == 0 && packet.tag == tag::MARKER => false,
            _ if seen == 0 => return Err(BAD),
            tag::PUBLIC_SUBKEY | tag::SECRET_SUBKEY => {
                in_part = algorithm_of(body).is_some();
                in_part
            }
            tag::USER_ID => {
                in_part = body.len() <= 1024;
                in_part
            }
            // Pictures and other attributes are not used.
            tag::USER_ATTRIBUTE => {
                in_part = false;
                false
            }
            tag::SIGNATURE => {
                let (kind, look) = look_at_signature(body);
                let takes_away = matches!(kind, 0x20 | 0x28 | 0x30);
                in_part && (look == Look::Passes || (takes_away && look == Look::WeakHash && body.first() == Some(&4) && body.get(3) == Some(&2)))
            }
            tag::MARKER | tag::TRUST | tag::PADDING | 40.. => false,
            _ => return Err(BAD),
        };
        if let Some(key) = out.last_mut().filter(|_| keep && in_key) {
            key.extend_from_slice(raw);
            cap("cert", key.len(), limits.cert)?;
        }
    }
    match (seen, out.is_empty()) {
        (0, _) => Err(Error::Malformed("no-key")),
        (_, true) => Err(Error::Refused("key-too-weak")),
        _ => Ok(out),
    }
}

/// The signature packets of a detached signature, each with its look.
///
/// # Errors
///
/// `Malformed` when there is anything but signatures, or none; `TooLarge` for too many.
pub(crate) fn signatures<'a>(data: &'a [u8], limits: &Limits) -> Result<Vec<(&'a [u8], Look)>, Error> {
    cap("signature", data.len(), limits.cert)?;
    let mut out = Vec::new();
    for packet in frame(data, limits)? {
        match packet.tag {
            tag::SIGNATURE => {
                cap("signatures", out.len() + 1, limits.signatures)?;
                let raw = data.get(packet.range).ok_or(BAD)?;
                out.push((raw, look_at_signature(packet.body.as_deref().ok_or(BAD)?).1));
            }
            tag::MARKER | tag::PADDING | 40.. => {}
            _ => return Err(BAD),
        }
    }
    if out.is_empty() {
        return Err(Error::Malformed("no-signature"));
    }
    Ok(out)
}

/// An encrypted message, looked at from outside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sealed {
    pub recipients: Recipients,
    /// The message without the session keys that nobody here could open.
    pub data: Vec<u8>,
}

/// Looks at an encrypted message.
///
/// # Errors
///
/// `Refused("no-integrity")` for data that anyone could have altered, `Malformed` for anything that is no
/// encrypted message, `TooLarge` above a cap.
pub(crate) fn sealed(data: &[u8], limits: &Limits) -> Result<Sealed, Error> {
    cap("message", data.len(), limits.message)?;
    let mut out = Sealed { recipients: Recipients::default(), data: Vec::with_capacity(data.len()) };
    let mut packets = frame(data, limits)?.into_iter();
    let mut named = 0usize;
    for packet in packets.by_ref() {
        let raw = data.get(packet.range.clone()).ok_or(BAD)?;
        match packet.tag {
            tag::ENCRYPTED_KEY => {
                named += 1;
                cap("recipients", named, limits.recipients)?;
                if let Some((id, algorithm)) = recipient(packet.body.as_deref().ok_or(BAD)?) {
                    match id {
                        Some(id) => out.recipients.ids.push(id),
                        None => out.recipients.hidden += 1,
                    }
                    if matches!(algorithm, 1 | 2 | 18 | 25) {
                        out.data.extend_from_slice(raw);
                    }
                }
            }
            // A password opens it as well; nobody is asked for one here.
            tag::PASSWORD_KEY | tag::MARKER | tag::PADDING | 40.. => {}
            tag::UNPROTECTED => return Err(Error::Refused("no-integrity")),
            tag::PROTECTED | tag::GNUPG_AEAD => {
                out.data.extend_from_slice(raw);
                // Behind the data there is nothing.
                return if packets.all(|p| matches!(p.tag, tag::MARKER | tag::PADDING | 40..)) { Ok(out) } else { Err(BAD) };
            }
            _ => return Err(BAD),
        }
    }
    Err(Error::Malformed("not-encrypted"))
}

/// The recipient a session key packet names (`None`: hidden) and the algorithm.
fn recipient(body: &[u8]) -> Option<(Option<KeyId>, u8)> {
    let mut body = Bytes(body);
    match body.u8()? {
        3 => {
            let id = KeyId(body.take(8)?.try_into().ok()?);
            Some(((id != KeyId::HIDDEN).then_some(id), body.u8()?))
        }
        6 => {
            let len = usize::from(body.u8()?);
            let id = match len {
                0 => None,
                _ => {
                    let version = body.u8()?;
                    let fingerprint = crate::engine::Fingerprint::new(body.take(len - 1)?)?;
                    if !matches!((version, len), (4, 21) | (6, 33)) {
                        return None;
                    }
                    Some(fingerprint.key_id())
                }
            };
            Some((id, body.u8()?))
        }
        _ => None,
    }
}

/// The largest signature packet looked at inside a message. A real one has a few hundred bytes, an RSA one of 8192
/// bits with every note of GnuPG's a few thousand.
const SIGNATURE_MAX: usize = 64 * 1024;

/// What an encrypted message holds.
pub(crate) struct Inside {
    pub text: Zeroizing<Vec<u8>>,
    /// The signature packets, each with its look. They are over the text.
    pub signatures: Vec<(Vec<u8>, Look)>,
}

/// Where the text of a message is.
enum Text {
    /// In the data itself.
    At(Range<usize>),
    /// Put together from pieces; it begins at this byte.
    Joined(Zeroizing<Vec<u8>>, usize),
}

/// Reads the opened content of an encrypted message: compressed data is unpacked, up to `largest` bytes in all layers
/// together, and then there is one text with its signatures. The library gets none of this; it checks the
/// signatures that pass, one by one. The text is not copied: with `largest` bytes of it, twice as many are held at most.
///
/// # Errors
///
/// `TooLarge` above a cap, before the memory is used; `Refused` for a second encryption or an unknown compression;
/// `Malformed` for anything that is not one text with its signatures.
pub(crate) fn inside(mut data: Zeroizing<Vec<u8>>, largest: usize, limits: &Limits) -> Result<Inside, Error> {
    const BAD_INSIDE: Error = Error::Malformed("inside");
    let mut left = largest;
    let mut layers = 0usize;
    loop {
        let mut packets = frame_at(&data, Where::Inside, limits)?;
        packets.retain(|p| !matches!(p.tag, tag::MARKER | tag::PADDING | 40..));
        if let [Packet { tag: tag::COMPRESSED, body: Some(body), .. }] = packets.as_slice() {
            layers += 1;
            cap("nesting", layers, limits.nesting)?;
            let unpacked = unpack(body, left)?;
            left -= unpacked.len();
            drop(packets);
            data = unpacked;
            continue;
        }
        let mut text: Option<Text> = None;
        let mut signatures: Vec<(Vec<u8>, Look)> = Vec::new();
        // A signature behind the text is announced before it; one in front of the text is of the old form.
        let (mut announced, mut behind) = (0usize, 0usize);
        for packet in packets {
            let body = packet.body.ok_or(BAD_INSIDE)?;
            match packet.tag {
                tag::ONE_PASS if text.is_none() => {
                    announced += 1;
                    cap("signatures", announced, limits.signatures)?;
                }
                tag::SIGNATURE => {
                    cap("signature", body.len(), SIGNATURE_MAX)?;
                    cap("signatures", signatures.len() + 1, limits.signatures)?;
                    let raw = data.get(packet.range.clone()).ok_or(BAD_INSIDE)?;
                    signatures.push((raw.to_vec(), look_at_signature(&body).1));
                    behind += usize::from(text.is_some());
                }
                tag::LITERAL if text.is_none() => {
                    // How the text is meant, a file name and a time: none of it is signed, none is used.
                    let mut rest = Bytes(&body);
                    rest.take(1).ok_or(BAD_INSIDE)?;
                    let name = usize::from(rest.u8().ok_or(BAD_INSIDE)?);
                    rest.take(name + 4).ok_or(BAD_INSIDE)?;
                    let len = rest.0.len();
                    cap("plain", len, largest)?;
                    text = Some(match body {
                        // A body in one piece is the end of its packet.
                        Cow::Borrowed(_) => Text::At(packet.range.end - len..packet.range.end),
                        Cow::Owned(joined) => {
                            let from = joined.len() - len;
                            Text::Joined(Zeroizing::new(joined), from)
                        }
                    });
                }
                tag::ENCRYPTED_KEY | tag::PASSWORD_KEY | tag::UNPROTECTED | tag::PROTECTED | tag::GNUPG_AEAD => {
                    return Err(Error::Refused("encrypted-twice"));
                }
                _ => return Err(BAD_INSIDE),
            }
        }
        if announced != behind {
            return Err(BAD_INSIDE);
        }
        let text = match text.ok_or(BAD_INSIDE)? {
            Text::At(range) => {
                data.truncate(range.end);
                data.drain(..range.start);
                data
            }
            Text::Joined(mut joined, from) => {
                joined.drain(..from);
                joined
            }
        };
        return Ok(Inside { text, signatures });
    }
}

/// The content of a compressed packet, at most `left` bytes.
fn unpack(body: &[u8], left: usize) -> Result<Zeroizing<Vec<u8>>, Error> {
    let (algorithm, packed) = body.split_first().ok_or(Error::Malformed("compression"))?;
    let mut from: Box<dyn Read + '_> = match algorithm {
        0 => Box::new(packed),
        1 => Box::new(flate2::read::DeflateDecoder::new(packed)),
        2 => Box::new(flate2::read::ZlibDecoder::new(packed)),
        _ => return Err(Error::Refused("compression")),
    };
    // One byte more than is allowed tells that there is more, and nothing after it is unpacked.
    let most = left.saturating_add(1);
    let mut out = Zeroizing::new(Vec::with_capacity(packed.len().saturating_mul(4).max(4096).min(most)));
    while out.len() < most {
        if out.len() == out.capacity() {
            // A new buffer, never a larger one than is allowed; the one before is wiped.
            let mut more = Zeroizing::new(Vec::with_capacity(out.capacity().saturating_mul(2).min(most)));
            more.extend_from_slice(&out);
            out = more;
        }
        let at = out.len();
        let room = (out.capacity() - at).min(most - at).min(64 * 1024);
        out.resize(at + room, 0);
        let read = from.read(out.get_mut(at..).unwrap_or_default());
        out.truncate(at + read.as_ref().map_or(0, |n| *n));
        match read {
            Ok(0) => break,
            Ok(_) => {}
            Err(why) if why.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return Err(Error::Malformed("compression")),
        }
    }
    cap("plain", out.len(), left)?;
    Ok(out)
}

#[cfg(test)]
#[path = "packets_test.rs"]
mod packets_test;
