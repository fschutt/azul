//! Encryption to age X25519 recipients (age v1, <https://age-encryption.org/v1>), and age's
//! payload stream on its own.
//!
//! The server encrypts its daily export of the control database (B10) as `azctl backup export`
//! does: to the secrets repo's recipients (`age1...`), so the operator's age identity opens it
//! (`azctl backup drill` / `restore`, or `age -d`) and the server that made it cannot. The `age`
//! crate would bring its localisation, scrypt, ML-KEM and plugin machinery into the node's image;
//! this is the X25519 recipient alone, on the primitives already here (X25519, HKDF-SHA256,
//! HMAC-SHA256, ChaCha20Poly1305). azctl's tests open what [`encrypt`] makes with the `age` crate.
//!
//! The payload stream ([`stream_seal`], [`stream_open`]) also seals the off-site copy's metadata
//! (M28) under a key the node holds: the copy's audit and a restore read it back on the server.
//!
//! ```text
//! file_key = 16 random bytes
//! header   = "age-encryption.org/v1\n"
//!            for each recipient R:
//!              e = a fresh X25519 secret, E = X25519(e, basepoint)
//!              wrap = HKDF-SHA256(ikm = X25519(e, R), salt = E || R, info = "age-encryption.org/v1/X25519")
//!              "-> X25519 " b64(E) "\n" b64(ChaCha20Poly1305(wrap, nonce 0, file_key)) "\n"
//!            "---" " " b64(HMAC-SHA256(HKDF(file_key, "", "header"), header up to "---")) "\n"
//! payload  = nonce[16] || STREAM(HKDF(ikm = file_key, salt = nonce, info = "payload"))
//! STREAM   = 64 KiB chunks, each ChaCha20Poly1305 under nonce = counter (11 bytes, big endian)
//!            || 0x01 for the last chunk, 0x00 before it; the last chunk is empty only when the
//!            whole plaintext is
//! ```
//! (b64: standard base64 without padding.)

use std::io::{Read, Write};

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::hmac::{Hmac, Mac};
use x25519_dalek_v2::{x25519, X25519_BASEPOINT_BYTES};

/// The plaintext bytes of one chunk of the payload stream.
pub const CHUNK: usize = 64 * 1024;
/// The Poly1305 tag after each chunk.
pub const TAG: usize = 16;
/// The random nonce in front of the payload stream.
pub const NONCE: usize = 16;

const VERSION_LINE: &str = "age-encryption.org/v1";
const X25519_INFO: &[u8] = b"age-encryption.org/v1/X25519";
/// The `hrp` of an X25519 recipient (`age1...`).
const HRP: &str = "age";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AgeError {
    #[error("{0:?} is not an age X25519 recipient (age1...)")]
    BadRecipient(String),
    #[error("an age recipient is a low-order point: nothing encrypted to it stays secret")]
    WeakRecipient,
    #[error("no recipient to encrypt to")]
    NoRecipient,
    #[error("the sealed stream is cut short, damaged, or sealed under another key")]
    Open,
    #[error("{0}")]
    Io(String),
}

impl From<std::io::Error> for AgeError {
    fn from(e: std::io::Error) -> AgeError {
        AgeError::Io(e.to_string())
    }
}

// ---- bech32 (BIP 173), the encoding of an age recipient ---------------------------------------

const CHARSET: &[u8; 32] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";
const GEN: [u32; 5] = [
    0x3b6a_57b2,
    0x2650_8e6d,
    0x1ea1_19fa,
    0x3d42_33dd,
    0x2a14_62b3,
];

fn polymod(values: impl Iterator<Item = u8>) -> u32 {
    let mut chk: u32 = 1;
    for v in values {
        let top = chk >> 25;
        chk = ((chk & 0x01ff_ffff) << 5) ^ u32::from(v);
        for (i, g) in GEN.iter().enumerate() {
            if (top >> i) & 1 == 1 {
                chk ^= g;
            }
        }
    }
    chk
}

/// The 32 bytes of an age X25519 recipient (`age1` and 58 bech32 characters, one case), never a
/// low-order point.
pub fn parse_recipient(s: &str) -> Result<[u8; 32], AgeError> {
    let bad = || AgeError::BadRecipient(s.chars().take(80).collect());
    let t = s.trim();
    if t.bytes().any(|b| b.is_ascii_uppercase()) && t.bytes().any(|b| b.is_ascii_lowercase()) {
        return Err(bad());
    }
    let t = t.to_ascii_lowercase();
    let (hrp, data) = t.rsplit_once('1').ok_or_else(bad)?;
    if hrp != HRP || data.len() < 6 {
        return Err(bad());
    }
    let mut values = Vec::with_capacity(data.len());
    for c in data.bytes() {
        let v = CHARSET.iter().position(|x| *x == c).ok_or_else(bad)?;
        values.push(u8::try_from(v).map_err(|_| bad())?);
    }
    let expanded = hrp
        .bytes()
        .map(|c| c >> 5)
        .chain(std::iter::once(0))
        .chain(hrp.bytes().map(|c| c & 31));
    if polymod(expanded.chain(values.iter().copied())) != 1 {
        return Err(bad());
    }
    values.truncate(values.len() - 6);
    // 5-bit groups to bytes; the padding must be fewer than 5 zero bits
    let (mut acc, mut bits, mut out) = (0u32, 0u32, Vec::with_capacity(32));
    for v in values {
        acc = (acc << 5) | u32::from(v);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
        }
        acc &= (1 << bits) - 1;
    }
    if bits >= 5 || acc != 0 {
        return Err(bad());
    }
    let key: [u8; 32] = out.try_into().map_err(|_| bad())?;
    if x25519([0x5a; 32], key) == [0u8; 32] {
        return Err(AgeError::WeakRecipient);
    }
    Ok(key)
}

// ---- the parts of age ---------------------------------------------------------------------------

fn hkdf32(ikm: &[u8], salt: &[u8], info: &[u8]) -> [u8; 32] {
    let hk = hkdf::Hkdf::<sha2_v010::Sha256>::new(Some(salt), ikm);
    let mut out = [0u8; 32];
    // 32 bytes is far below HKDF-SHA256's limit (255 * 32): this never fails
    let _ = hk.expand(info, &mut out);
    out
}

fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD_NO_PAD.encode(bytes)
}

/// The key of a payload stream: HKDF-SHA256(ikm, salt = the stream's nonce, info).
pub fn payload_key(ikm: &[u8], nonce: &[u8; NONCE], info: &[u8]) -> [u8; 32] {
    hkdf32(ikm, nonce, info)
}

fn chunk_nonce(counter: u64, last: bool) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[3..11].copy_from_slice(&counter.to_be_bytes());
    n[11] = u8::from(last);
    n
}

/// Reads until `buf` is full or the input ends; how many bytes came.
fn fill(r: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// Seals what `r` gives into `w` as age's payload stream under `key`, without the nonce (the
/// caller writes it first, as it made the key from it). Returns the bytes written.
pub fn stream_seal(key: &[u8; 32], r: &mut impl Read, w: &mut impl Write) -> Result<u64, AgeError> {
    let aead = ChaCha20Poly1305::new(Key::from_slice(key));
    let mut cur = vec![0u8; CHUNK];
    let mut next = vec![0u8; CHUNK];
    let mut have = fill(r, &mut cur)?;
    let (mut counter, mut written) = (0u64, 0u64);
    loop {
        // a full chunk is the last only when nothing follows it
        let more = if have == CHUNK {
            fill(r, &mut next)?
        } else {
            0
        };
        let last = more == 0;
        let ct = aead
            .encrypt(Nonce::from_slice(&chunk_nonce(counter, last)), &cur[..have])
            .map_err(|_| AgeError::Io("a chunk did not seal".into()))?;
        w.write_all(&ct)?;
        written += ct.len() as u64;
        if last {
            return Ok(written);
        }
        std::mem::swap(&mut cur, &mut next);
        have = more;
        counter += 1;
    }
}

/// Opens age's payload stream (without its nonce) under `key` from `r` into `w`: every chunk
/// must open, the last one flagged as last, nothing after it. Returns the plaintext's length.
pub fn stream_open(key: &[u8; 32], r: &mut impl Read, w: &mut impl Write) -> Result<u64, AgeError> {
    let aead = ChaCha20Poly1305::new(Key::from_slice(key));
    let mut cur = vec![0u8; CHUNK + TAG];
    let mut next = vec![0u8; CHUNK + TAG];
    let mut have = fill(r, &mut cur)?;
    let (mut counter, mut out) = (0u64, 0u64);
    loop {
        if have < TAG {
            return Err(AgeError::Open);
        }
        let more = if have == CHUNK + TAG {
            fill(r, &mut next)?
        } else {
            0
        };
        let last = more == 0;
        let plain = aead
            .decrypt(Nonce::from_slice(&chunk_nonce(counter, last)), &cur[..have])
            .map_err(|_| AgeError::Open)?;
        // an empty last chunk after others is not how a stream ends
        if last && plain.is_empty() && counter > 0 {
            return Err(AgeError::Open);
        }
        w.write_all(&plain)?;
        out += plain.len() as u64;
        if last {
            return Ok(out);
        }
        std::mem::swap(&mut cur, &mut next);
        have = more;
        counter += 1;
    }
}

/// The sealed length of `plain_len` bytes as a payload stream (without its nonce): every chunk
/// plus its tag, and one tag for an empty plaintext.
pub fn stream_len(plain_len: u64) -> u64 {
    let chunks = plain_len.div_ceil(CHUNK as u64).max(1);
    plain_len + chunks * TAG as u64
}

/// `plain` encrypted to `recipients` (the 32 bytes of each, [`parse_recipient`]): a binary age
/// v1 file, which `age -d` and the `age` crate open with any one of their identities.
pub fn encrypt(recipients: &[[u8; 32]], plain: &[u8]) -> Result<Vec<u8>, AgeError> {
    let mut file_key = [0u8; 16];
    crate::random_bytes(&mut file_key);
    let mut nonce = [0u8; NONCE];
    crate::random_bytes(&mut nonce);
    let mut ephemeral = Vec::with_capacity(recipients.len());
    for _ in recipients {
        let mut e = [0u8; 32];
        crate::random_bytes(&mut e);
        ephemeral.push(e);
    }
    encrypt_with(recipients, plain, file_key, nonce, &ephemeral)
}

/// [`encrypt`] with the given file key, payload nonce and ephemeral secrets (one per recipient).
fn encrypt_with(
    recipients: &[[u8; 32]],
    plain: &[u8],
    file_key: [u8; 16],
    nonce: [u8; NONCE],
    ephemeral: &[[u8; 32]],
) -> Result<Vec<u8>, AgeError> {
    if recipients.is_empty() {
        return Err(AgeError::NoRecipient);
    }
    let mut header = format!("{VERSION_LINE}\n");
    for (r, e) in recipients.iter().zip(ephemeral) {
        let shared = x25519(*e, *r);
        if shared == [0u8; 32] {
            return Err(AgeError::WeakRecipient);
        }
        let epk = x25519(*e, X25519_BASEPOINT_BYTES);
        let mut salt = [0u8; 64];
        salt[..32].copy_from_slice(&epk);
        salt[32..].copy_from_slice(r);
        let wrap = hkdf32(&shared, &salt, X25519_INFO);
        let body = ChaCha20Poly1305::new(Key::from_slice(&wrap))
            .encrypt(Nonce::from_slice(&[0u8; 12]), &file_key[..])
            .map_err(|_| AgeError::Io("the file key did not wrap".into()))?;
        // 32 bytes are 43 characters: one body line, shorter than the 64 columns of a full one
        header.push_str(&format!("-> X25519 {}\n{}\n", b64(&epk), b64(&body)));
    }
    header.push_str("---");
    let mac_key = hkdf32(&file_key, &[], b"header");
    let mut mac = <Hmac<sha2_v010::Sha256> as Mac>::new_from_slice(&mac_key)
        .map_err(|_| AgeError::Io("the header MAC took no key".into()))?;
    mac.update(header.as_bytes());
    let tag = mac.finalize().into_bytes();
    header.push_str(&format!(" {}\n", b64(&tag)));
    let mut out =
        Vec::with_capacity(header.len() + NONCE + stream_len(plain.len() as u64) as usize);
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(&nonce);
    let key = payload_key(&file_key, &nonce, b"payload");
    stream_seal(&key, &mut &plain[..], &mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// age's own test recipient from its specification's examples and README.
    const RECIPIENT: &str = "age1ql3z7hjy54pw3hyww5ayyfg7zqgvc7w3j2elw8zmrj2kg5sfn9aqmcac8p";

    #[test]
    fn a_recipient_reads_from_its_bech32_and_damage_is_refused() {
        let k = parse_recipient(RECIPIENT).unwrap();
        assert_eq!(parse_recipient(&RECIPIENT.to_uppercase()).unwrap(), k);
        // one character changed: the checksum fails
        let swap = if &RECIPIENT[10..11] == "q" { "p" } else { "q" };
        let mut bad = RECIPIENT.to_string();
        bad.replace_range(10..11, swap);
        assert!(parse_recipient(&bad).is_err());
        // another hrp, mixed case, too short, not bech32 at all
        assert!(parse_recipient(&RECIPIENT.replacen("age1", "agf1", 1)).is_err());
        assert!(parse_recipient(&RECIPIENT.replacen("age1q", "age1Q", 1)).is_err());
        assert!(parse_recipient("age1qqqqqq").is_err());
        assert!(parse_recipient("AGE-SECRET-KEY-1").is_err());
        assert!(parse_recipient("").is_err());
    }

    /// `key` as an age recipient (bech32, `age1`): the encoder the tests need to write a key
    /// that is not one.
    fn bech32_of(key: &[u8; 32]) -> String {
        let (mut acc, mut bits, mut values) = (0u32, 0u32, Vec::new());
        for b in key {
            acc = (acc << 8) | u32::from(*b);
            bits += 8;
            while bits >= 5 {
                bits -= 5;
                values.push(((acc >> bits) & 31) as u8);
            }
            acc &= (1 << bits) - 1;
        }
        if bits > 0 {
            values.push(((acc << (5 - bits)) & 31) as u8);
        }
        let expanded: Vec<u8> = HRP
            .bytes()
            .map(|c| c >> 5)
            .chain(std::iter::once(0))
            .chain(HRP.bytes().map(|c| c & 31))
            .collect();
        let pm = polymod(
            expanded
                .into_iter()
                .chain(values.iter().copied())
                .chain([0u8; 6]),
        ) ^ 1;
        let check = (0..6).map(|i| ((pm >> (5 * (5 - i))) & 31) as u8);
        let data: String = values
            .iter()
            .copied()
            .chain(check)
            .map(|v| CHARSET[usize::from(v)] as char)
            .collect();
        format!("{HRP}1{data}")
    }

    /// TESTREVIEW27 (age.rs:323): a recipient that is a low-order point (all zeros, u = 1, a
    /// point of order 8) is refused as weak - when it is read and when a file would be sealed to
    /// it - so the off-site control-database export never goes to a key anyone can open.
    #[test]
    fn a_low_order_recipient_is_refused_as_weak() {
        // the encoder is right: the test recipient round-trips
        let k = parse_recipient(RECIPIENT).unwrap();
        assert_eq!(bech32_of(&k), RECIPIENT);
        let mut order8 = [0u8; 32];
        order8.copy_from_slice(
            &crate::hex_decode("e0eb7a7c3b41b8ae1656e3faf19fc46ada098deb9c32b1fd866205165f49b800")
                .unwrap(),
        );
        let mut one = [0u8; 32];
        one[0] = 1;
        for weak in [[0u8; 32], one, order8] {
            let r = bech32_of(&weak);
            assert!(
                matches!(parse_recipient(&r), Err(AgeError::WeakRecipient)),
                "{r}"
            );
            assert!(matches!(
                encrypt(&[weak], b"the export"),
                Err(AgeError::WeakRecipient)
            ));
        }
        assert!(
            encrypt(&[k], b"the export").is_ok(),
            "a real recipient seals"
        );
    }

    #[test]
    fn the_payload_stream_opens_to_what_was_sealed_at_every_chunk_boundary() {
        let key = [7u8; 32];
        for n in [0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK, 3 * CHUNK + 5] {
            let plain: Vec<u8> = (0..n).map(|i| (i % 251) as u8).collect();
            let mut sealed = Vec::new();
            let len = stream_seal(&key, &mut &plain[..], &mut sealed).unwrap();
            assert_eq!(len, sealed.len() as u64, "{n}");
            assert_eq!(stream_len(n as u64), len, "{n}");
            let mut back = Vec::new();
            stream_open(&key, &mut &sealed[..], &mut back).unwrap();
            assert_eq!(back, plain, "{n}");
            // another key, a flipped byte, a cut stream: none opens
            assert!(stream_open(&[8u8; 32], &mut &sealed[..], &mut Vec::new()).is_err());
            let mut flipped = sealed.clone();
            flipped[0] ^= 1;
            assert!(stream_open(&key, &mut &flipped[..], &mut Vec::new()).is_err());
            if n > CHUNK {
                // the stream cut after its first chunk: that chunk is not flagged last
                let cut = &sealed[..CHUNK + TAG];
                assert!(
                    stream_open(&key, &mut &cut[..], &mut Vec::new()).is_err(),
                    "{n}"
                );
            }
        }
    }

    #[test]
    fn the_header_names_one_x25519_stanza_per_recipient_and_ends_in_its_mac() {
        let r = parse_recipient(RECIPIENT).unwrap();
        let file = encrypt(&[r, r], b"hello").unwrap();
        let text = String::from_utf8_lossy(&file);
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some(VERSION_LINE));
        for _ in 0..2 {
            let stanza = lines.next().unwrap();
            assert!(stanza.starts_with("-> X25519 "), "{stanza}");
            assert_eq!(stanza.len(), "-> X25519 ".len() + 43);
            assert_eq!(lines.next().unwrap().len(), 43);
        }
        let mac = lines.next().unwrap();
        assert!(mac.starts_with("--- ") && mac.len() == 4 + 43, "{mac}");
        let header_len = text.find("--- ").unwrap() + mac.len() + 1;
        // the nonce, then one chunk of 5 bytes and its tag
        assert_eq!(file.len(), header_len + NONCE + 5 + TAG);
        assert_eq!(encrypt(&[], b"x"), Err(AgeError::NoRecipient));
    }

    #[test]
    fn two_encryptions_of_one_text_differ() {
        let r = parse_recipient(RECIPIENT).unwrap();
        assert_ne!(
            encrypt(&[r], b"same").unwrap(),
            encrypt(&[r], b"same").unwrap()
        );
    }
}
