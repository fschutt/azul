//! The password of an old Excel workbook (`.xls`).
//!
//! A workbook of Excel 97 to 2003 keeps its cells in one stream of records. A password to open it is a `FilePass` record near the start,
//! and every record after it is enciphered, in one of three ways ([MS-XLS] 2.2.10, [MS-OFFCRYPTO] 2.3.5 to 2.3.7):
//!
//! - XOR obfuscation: a 16 byte array made from the password, one byte of the record at a time;
//! - RC4: a key from MD5 of the password and a salt, a new key for every 1024 bytes of the stream;
//! - RC4 CryptoAPI: the same, with SHA-1 and a key length the file names.
//!
//! The reader of the workbook (calamine) cannot decipher, and the stream is inside a compound file, so the stream is deciphered and put back
//! into the same sectors ([`crate::cfb_map`]), and the record that said "protected" is renamed to a record no reader knows. What comes out is
//! the workbook as if it had never had a password, and the file the app opens as a conversion (it is not written back over the original).
//!
//! The password of the person is tried alone. When there is none, the two passwords Office itself uses are tried: the fixed one of a
//! workbook marked "read-only recommended", and the empty one.
//!
//! **Not for keeping a secret.** These are the ciphers of 1997. The code only opens files for the person who has the password.

use md5::{Digest, Md5};
use sha1::Sha1;

use crate::cfb_map;

/// Why a workbook was not opened.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    /// No password was given and the two of Office do not fit, or the one given does not.
    NeedsPassword,
    /// A kind of protection this reader does not know.
    Unsupported(&'static str),
    /// The compound file or the record of the protection is damaged.
    Damaged(&'static str),
}

const RT_BOF: u16 = 0x0809;
const RT_FILEPASS: u16 = 0x002F;
const RT_BOUNDSHEET: u16 = 0x0085;
/// Records that are never enciphered ([MS-XLS] 2.2.10): BOF, FilePass, UsrExcl, FileLock, InterfaceHdr, RRDInfo and RRDHead.
static NEVER_ENCIPHERED: [u16; 7] = [RT_BOF, RT_FILEPASS, 0x0194, 0x0195, 0x00E1, 0x0196, 0x0138];
/// What the record of the protection is called afterwards: no record of any version of Excel has this number.
const RT_REPLACED: u16 = 0x0DFF;
/// The stream is enciphered in blocks of this many bytes, each with a key of its own.
const BLOCK: usize = 1024;
/// How far into the stream the record of the protection is looked for.
const SEARCH: usize = 1 << 16;

/// The passwords Office itself uses when the person set none.
static DEFAULT_PASSWORDS: [&str; 2] = ["VelvetSweatshop", ""];

/// The key and the check of an XOR obfuscated workbook start from these ([MS-OFFCRYPTO] 2.3.7.2), by the length of the password.
static INITIAL_CODE: [u16; 15] =
    [0xE1F0, 0x1D0F, 0xCC9C, 0x84C0, 0x110C, 0x0E10, 0xF1CE, 0x313E, 0x1872, 0xE139, 0xD40F, 0x84F9, 0x280C, 0xA96A, 0x4EC3];
/// What fills the 16 bytes of the XOR array behind a short password.
static PAD: [u8; 15] = [0xBB, 0xFF, 0xFF, 0xBA, 0xFF, 0xFF, 0xB9, 0x80, 0x00, 0xBE, 0x0F, 0x00, 0xBF, 0x0F, 0x00];
/// The first of the seven numbers each position of the password contributes to the XOR key; the other six are this one shifted left with
/// the feedback of the CRC-16-CCITT polynomial (that is how the 105 numbers of the specification are made).
static MATRIX_SEEDS: [u16; 15] =
    [0xAEFC, 0x7B61, 0x4563, 0x0375, 0xD849, 0x6F45, 0xEB23, 0x47D3, 0xB861, 0x45A0, 0xAA51, 0x76B4, 0x3730, 0x3331, 0x1021];
static XOR_MATRIX: [u16; 105] = xor_matrix();

const fn xor_matrix() -> [u16; 105] {
    let mut matrix = [0u16; 105];
    let mut group = 0;
    while group < 15 {
        let mut value = MATRIX_SEEDS[group];
        let mut step = 0;
        while step < 7 {
            matrix[group * 7 + step] = value;
            value = (value << 1) ^ if value & 0x8000 != 0 { 0x1021 } else { 0 };
            step += 1;
        }
        group += 1;
    }
    matrix
}

fn le16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn cut() -> Failure {
    Failure::Damaged("the record of the protection is cut short")
}

fn take(bytes: &[u8], at: usize, len: usize) -> Result<&[u8], Failure> {
    bytes.get(at..at.checked_add(len).ok_or_else(cut)?).ok_or_else(cut)
}

fn utf16le(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn md5(data: &[u8]) -> [u8; 16] {
    Md5::digest(data).into()
}

fn sha1(data: &[u8]) -> [u8; 20] {
    Sha1::digest(data).into()
}

/// RC4: the key schedule and the stream of bytes, in 20 lines.
struct Rc4 {
    state: [u8; 256],
    i: u8,
    j: u8,
}

impl Rc4 {
    fn new(key: &[u8]) -> Option<Self> {
        if key.is_empty() {
            return None;
        }
        let mut state = [0u8; 256];
        for (i, s) in state.iter_mut().enumerate() {
            *s = i as u8;
        }
        let mut j = 0u8;
        for i in 0..256 {
            j = j.wrapping_add(state[i]).wrapping_add(key[i % key.len()]);
            state.swap(i, usize::from(j));
        }
        Some(Self { state, i: 0, j: 0 })
    }

    fn apply(&mut self, data: &mut [u8]) {
        for byte in data {
            self.i = self.i.wrapping_add(1);
            self.j = self.j.wrapping_add(self.state[usize::from(self.i)]);
            self.state.swap(usize::from(self.i), usize::from(self.j));
            let k = self.state[usize::from(self.state[usize::from(self.i)].wrapping_add(self.state[usize::from(self.j)]))];
            *byte ^= k;
        }
    }
}

/// The record of the protection, read: which cipher and what the password is checked against.
enum Protection<'a> {
    Xor { key: u16, verifier: u16 },
    Rc4 { salt: &'a [u8], enc_verifier: &'a [u8], enc_hash: &'a [u8] },
    CryptoApi { key_bits: u32, salt: &'a [u8], enc_verifier: &'a [u8], enc_hash: &'a [u8] },
}

fn parse_filepass(data: &[u8]) -> Result<Protection<'_>, Failure> {
    // Excel 5 and 95: the key and the check, and nothing else
    if data.len() == 4 {
        return Ok(Protection::Xor { key: le16(data, 0).ok_or_else(cut)?, verifier: le16(data, 2).ok_or_else(cut)? });
    }
    let kind = le16(data, 0).ok_or_else(cut)?;
    if kind == 0 {
        return Ok(Protection::Xor { key: le16(data, 2).ok_or_else(cut)?, verifier: le16(data, 4).ok_or_else(cut)? });
    }
    if kind != 1 {
        return Err(Failure::Unsupported("a protection of another kind"));
    }
    let (major, minor) = (le16(data, 2).ok_or_else(cut)?, le16(data, 4).ok_or_else(cut)?);
    if (major, minor) == (1, 1) {
        return Ok(Protection::Rc4 { salt: take(data, 6, 16)?, enc_verifier: take(data, 22, 16)?, enc_hash: take(data, 38, 16)? });
    }
    if !(2..=4).contains(&major) || minor != 2 {
        return Err(Failure::Unsupported("a version of the protection that is not known"));
    }
    // CryptoAPI: the version, flags (4), the size of the header (4), the header, then the verifier
    let header_size = le32(data, 10).ok_or_else(cut)? as usize;
    let header = take(data, 14, header_size)?;
    let field = |at: usize| le32(header, at).ok_or_else(cut);
    if field(8)? != 0x6801 || field(12)? != 0x8004 {
        return Err(Failure::Unsupported("a provider of the protection that is not known"));
    }
    let key_bits = match field(16)? {
        0 => 40,
        bits @ (40 | 56 | 64 | 80 | 96 | 112 | 128) => bits,
        _ => return Err(Failure::Damaged("the length of the key is not valid")),
    };
    let verifier = data.get(14 + header_size..).ok_or_else(cut)?;
    if le32(verifier, 0) != Some(16) {
        return Err(Failure::Damaged("the salt of the check is not 16 bytes"));
    }
    Ok(Protection::CryptoApi { key_bits, salt: take(verifier, 4, 16)?, enc_verifier: take(verifier, 20, 16)?, enc_hash: take(verifier, 40, 20)? })
}

/// What a password makes of a workbook: the keys.
enum Keys {
    /// RC4: the first five bytes of the hash that every block key starts from.
    Md5 { intermediate: [u8; 5] },
    /// RC4 CryptoAPI: the hash that every block key starts from, and the length of the key.
    CryptoApi { h0: [u8; 20], key_bits: u32 },
    Xor { array: [u8; 16] },
}

impl Keys {
    /// The RC4 of the block `block`.
    fn cipher(&self, block: u32) -> Option<Rc4> {
        match self {
            Self::Md5 { intermediate } => {
                let mut input = intermediate.to_vec();
                input.extend_from_slice(&block.to_le_bytes());
                Rc4::new(&md5(&input))
            }
            Self::CryptoApi { h0, key_bits } => {
                let mut input = h0.to_vec();
                input.extend_from_slice(&block.to_le_bytes());
                let hash = sha1(&input);
                // a 40 bit key is padded with zeros to 128 bits
                let key = if *key_bits == 40 {
                    let mut padded = hash[..5].to_vec();
                    padded.resize(16, 0);
                    padded
                } else {
                    hash[..(*key_bits / 8) as usize].to_vec()
                };
                Rc4::new(&key)
            }
            Self::Xor { .. } => None,
        }
    }
}

/// The password as the bytes of the old code page, which is what the XOR obfuscation takes: at most 15, each one a character that code page has.
fn xor_password(password: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for c in password.chars() {
        out.push(match u32::from(c) {
            n @ (0..=0x7F | 0xA0..=0xFF) => n as u8,
            // the letters of Windows-1252 between 0x80 and 0x9F
            0x20AC => 0x80,
            0x201A => 0x82,
            0x0192 => 0x83,
            0x201E => 0x84,
            0x2026 => 0x85,
            0x2020 => 0x86,
            0x2021 => 0x87,
            0x02C6 => 0x88,
            0x2030 => 0x89,
            0x0160 => 0x8A,
            0x2039 => 0x8B,
            0x0152 => 0x8C,
            0x017D => 0x8E,
            0x2018 => 0x91,
            0x2019 => 0x92,
            0x201C => 0x93,
            0x201D => 0x94,
            0x2022 => 0x95,
            0x2013 => 0x96,
            0x2014 => 0x97,
            0x02DC => 0x98,
            0x2122 => 0x99,
            0x0161 => 0x9A,
            0x203A => 0x9B,
            0x0153 => 0x9C,
            0x017E => 0x9E,
            0x0178 => 0x9F,
            _ => return None,
        });
    }
    (!out.is_empty() && out.len() <= 15).then_some(out)
}

/// A 15 bit rotation to the left by one.
fn rotate15(value: u16) -> u16 {
    ((value >> 14) & 1) | ((value << 1) & 0x7FFF)
}

/// The check value of the password ([MS-OFFCRYPTO] 2.3.7.1).
fn xor_verifier(password: &[u8]) -> u16 {
    let mut verifier = 0u16;
    for &byte in password.iter().rev() {
        verifier = rotate15(verifier) ^ u16::from(byte);
    }
    rotate15(verifier) ^ password.len() as u16 ^ 0xCE4B
}

/// The key of the password ([MS-OFFCRYPTO] 2.3.7.2).
fn xor_key(password: &[u8]) -> u16 {
    // `xor_password` gives between one and fifteen bytes; for any other length there is no key
    let Some(&start) = INITIAL_CODE.get(password.len().wrapping_sub(1)) else { return 0 };
    let mut key = start;
    let mut element = 104usize;
    for &byte in password.iter().rev() {
        let mut bits = byte;
        for _ in 0..7 {
            if bits & 0x40 != 0 {
                key ^= XOR_MATRIX[element];
            }
            bits <<= 1;
            element = element.saturating_sub(1);
        }
    }
    key
}

/// The 16 bytes that the data is combined with ([MS-OFFCRYPTO] 2.3.7.3).
fn xor_array(password: &[u8], key: u16) -> [u8; 16] {
    let mut array = [0u8; 16];
    for (i, slot) in array.iter_mut().enumerate() {
        *slot = password.get(i).copied().unwrap_or_else(|| PAD[i - password.len()]);
    }
    let key_bytes = key.to_le_bytes();
    for (i, slot) in array.iter_mut().enumerate() {
        *slot = (*slot ^ key_bytes[i & 1]).rotate_left(2);
    }
    array
}

impl Protection<'_> {
    /// The keys, when `password` is the one of the file.
    fn keys_for(&self, password: &str) -> Option<Keys> {
        match self {
            Self::Xor { key, verifier } => {
                let bytes = xor_password(password)?;
                (xor_key(&bytes) == *key && xor_verifier(&bytes) == *verifier).then(|| Keys::Xor { array: xor_array(&bytes, *key) })
            }
            Self::Rc4 { salt, enc_verifier, enc_hash } => {
                let h0 = md5(&utf16le(password));
                let mut input = Vec::with_capacity(16 * (5 + salt.len()));
                for _ in 0..16 {
                    input.extend_from_slice(&h0[..5]);
                    input.extend_from_slice(salt);
                }
                let h1 = md5(&input);
                let keys = Keys::Md5 { intermediate: [h1[0], h1[1], h1[2], h1[3], h1[4]] };
                Self::verified(&keys, enc_verifier, enc_hash, |verifier| md5(verifier).to_vec()).then_some(keys)
            }
            Self::CryptoApi { key_bits, salt, enc_verifier, enc_hash } => {
                let mut input = salt.to_vec();
                input.extend(utf16le(password));
                let keys = Keys::CryptoApi { h0: sha1(&input), key_bits: *key_bits };
                Self::verified(&keys, enc_verifier, enc_hash, |verifier| sha1(verifier).to_vec()).then_some(keys)
            }
        }
    }

    /// Whether the verifier, deciphered with the first bytes of the first block, hashes to the hash that is deciphered after it.
    fn verified(keys: &Keys, enc_verifier: &[u8], enc_hash: &[u8], hash: impl Fn(&[u8]) -> Vec<u8>) -> bool {
        let Some(mut rc4) = keys.cipher(0) else { return false };
        let mut verifier = enc_verifier.to_vec();
        rc4.apply(&mut verifier);
        let mut stored = enc_hash.to_vec();
        rc4.apply(&mut stored);
        hash(&verifier) == stored
    }
}

/// The records of the stream behind the protection, deciphered in place. Every byte of the stream has its place in the stream of keys, the
/// headers of the records and the records that are never enciphered count but stay as they are.
fn decipher(stream: &mut [u8], from: usize, keys: &Keys) -> Result<(), Failure> {
    let mut at = from;
    let mut block_at = u32::MAX;
    let mut block_bytes = [0u8; BLOCK];
    while at + 4 <= stream.len() {
        let rt = le16(stream, at).unwrap_or(0);
        let len = usize::from(le16(stream, at + 2).unwrap_or(0));
        let start = at + 4;
        let end = (start + len).min(stream.len());
        let skip = if NEVER_ENCIPHERED.contains(&rt) {
            len
        } else if rt == RT_BOUNDSHEET {
            4
        } else {
            0
        };
        match keys {
            Keys::Xor { array } => {
                let first = (start + skip).min(end);
                for (offset, byte) in stream[first..end].iter_mut().enumerate() {
                    // the index into the 16 bytes is the length of the record added to the place of the byte in the stream
                    *byte = byte.rotate_left(3) ^ array[(len + first + offset) & 0x0F];
                }
            }
            _ => {
                for pos in (start + skip).min(end)..end {
                    let block = (pos / BLOCK) as u32;
                    if block != block_at {
                        block_bytes = [0u8; BLOCK];
                        keys.cipher(block).ok_or(Failure::Damaged("the key of the protection is empty"))?.apply(&mut block_bytes);
                        block_at = block;
                    }
                    stream[pos] ^= block_bytes[pos % BLOCK];
                }
            }
        }
        at = end;
    }
    Ok(())
}

/// The workbook at `bytes` (a compound file) without its password, as a compound file again; `Ok(None)` when it has no password to open.
///
/// `passwords` are tried in order; the person's alone, or the two of Office when the person gave none ([`unlock_with`]).
pub(crate) fn unlock(bytes: &[u8], passwords: &[&str]) -> Result<Option<Vec<u8>>, Failure> {
    // Excel 97 and later call the stream "Workbook", Excel 5 and 95 call it "Book"
    let pieces = match cfb_map::find(bytes, "Workbook").and_then(|found| found.map_or_else(|| cfb_map::find(bytes, "Book"), |pieces| Ok(Some(pieces)))) {
        Ok(Some(pieces)) => pieces,
        Ok(None) => return Ok(None),
        Err(why) => return Err(Failure::Damaged(why)),
    };
    // the record of the protection is among the first
    let head = pieces.read(bytes, SEARCH + 4 + usize::from(u16::MAX));
    let mut at = 0usize;
    let mut found = None;
    while at + 4 <= head.len() && at < SEARCH {
        let rt = le16(&head, at).unwrap_or(0);
        let len = usize::from(le16(&head, at + 2).unwrap_or(0));
        if rt == RT_FILEPASS {
            found = Some((at, len));
            break;
        }
        at += 4 + len;
    }
    let Some((filepass_at, filepass_len)) = found else { return Ok(None) };
    let data = head.get(filepass_at + 4..filepass_at + 4 + filepass_len).ok_or_else(cut)?;
    let protection = parse_filepass(data)?;
    let keys = passwords.iter().find_map(|password| protection.keys_for(password)).ok_or(Failure::NeedsPassword)?;
    let mut stream = pieces.read(bytes, usize::MAX);
    decipher(&mut stream, filepass_at + 4 + filepass_len, &keys)?;
    // the record that said that the workbook is protected is no record any more
    stream[filepass_at..filepass_at + 2].copy_from_slice(&RT_REPLACED.to_le_bytes());
    let mut plain = bytes.to_vec();
    pieces.write(&mut plain, &stream);
    Ok(Some(plain))
}

/// [`unlock`] with the password the person gave, or with the two of Office when there is none.
pub(crate) fn unlock_with(bytes: &[u8], password: Option<&str>) -> Result<Option<Vec<u8>>, Failure> {
    match password {
        Some(given) => unlock(bytes, &[given]),
        None => unlock(bytes, &DEFAULT_PASSWORDS),
    }
}

#[cfg(test)]
#[path = "xls_crypt_test.rs"]
pub(crate) mod xls_crypt_test;
