//! Seals one key for a backup file, and opens it again.
//!
//! ```text
//! azlin_keybox seal    standard input: secret (64 bytes), length of the context (2 bytes, big endian), context, key
//! azlin_keybox open    standard input: secret (64 bytes), length of the context (2 bytes, big endian), context, box
//! ```
//!
//! The answer goes to the standard output. Nothing is read from a file, an argument or the environment, so no secret
//! stands where another program sees it. Exit status: 0 done, 1 the box does not open (another secret, another context or a
//! changed byte; one line on stderr says which), 2 a bad call or a failure that says nothing about the box.
//!
//! The box is the 24-byte AZX header (kind key record, format 1, suite 3, the id of the key), then nonce, ciphertext and tag of
//! the suite's AEAD. Key and key id are 32 and 16 bytes of `azul_crypto::kdf` over the secret for one context of their own. The
//! header and the caller's context are bound in. The secret must be uniform: this is no password box.
//!
//! `scripts/release_custody` uses it for the Android signing key: the secret is the second secret of the key parts.

use std::io::{Read, Write};
use std::process::ExitCode;

use azul_crypto::aead::{aead_open, aead_seal, AeadAlg, KEY_BYTES};
use azul_crypto::header::{Header, Kind, HEADER_BYTES};
use azul_crypto::ids::KEY_ID_BYTES;
use azul_crypto::kdf::{kdf, Context};
use azul_crypto::limits::Limits;
use azul_crypto::registry::{self, SUITE_STRONG_1024};
use azul_crypto::rng::OsRng;
use azul_crypto::{KeyId, Secret};
use zeroize::Zeroizing;

/// The layout of a box.
const FORMAT: u8 = 1;

/// The secret of a caller, in bytes.
const SECRET_BYTES: usize = 64;

/// A key and its context are a few kilobytes; a larger input is neither.
const MAX_INPUT: u64 = 1 << 16;

/// What the key is derived for. No other use of the secret has this context.
const PURPOSE: Context = Context("azlin-release/key-backup/v1");

/// The exit status and the line for stderr.
type Failure = (u8, String);

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err((code, text)) => {
            eprintln!("azlin_keybox: {text}");
            ExitCode::from(code)
        }
    }
}

fn broken(what: &str, why: impl std::fmt::Debug) -> Failure {
    (2, format!("{what}: {why:?}"))
}

/// The key of `secret` for this purpose and its id.
fn key_of(secret: &[u8]) -> Result<(Secret<KEY_BYTES>, KeyId), Failure> {
    let mut out = Zeroizing::new([0u8; KEY_BYTES + KEY_ID_BYTES]);
    kdf(&PURPOSE, &[secret], &mut *out).map_err(|e| broken("the key derivation failed", e))?;
    let (key, id) = out.split_at(KEY_BYTES);
    let key = Secret::from_slice(key).ok_or((2, "the key derivation failed".to_string()))?;
    let mut key_id = [0u8; KEY_ID_BYTES];
    key_id.copy_from_slice(id);
    Ok((key, KeyId(key_id)))
}

fn cipher() -> Result<AeadAlg, Failure> {
    let suite = registry::suite(SUITE_STRONG_1024).map_err(|e| broken("suite 3 is missing", e))?;
    AeadAlg::from_id(suite.aead).map_err(|e| broken("the cipher of suite 3 is missing", e))
}

fn seal(secret: &[u8], context: &[u8], key: &[u8]) -> Result<Vec<u8>, Failure> {
    let (own, id) = key_of(secret)?;
    let header = Header::new(Kind::KeyRecord, FORMAT, SUITE_STRONG_1024, id).to_bytes();
    let bound = [&header[..], context].concat();
    let body = aead_seal(cipher()?, own.expose(), &bound, key, &Limits::default(), &mut OsRng).map_err(|e| broken("sealing failed", e))?;
    Ok([&header[..], &body[..]].concat())
}

fn open(secret: &[u8], context: &[u8], sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, Failure> {
    let header = Header::from_bytes(sealed).map_err(|e| (1, format!("not a box: {e}")))?;
    header.accepted(Kind::KeyRecord, FORMAT, &[SUITE_STRONG_1024]).map_err(|e| (1, format!("not a box this program reads: {e}")))?;
    let (own, id) = key_of(secret)?;
    if header.key_id != id {
        return Err((1, "sealed under another secret".to_string()));
    }
    let (header, body) = sealed.split_at(HEADER_BYTES);
    let bound = [header, context].concat();
    aead_open(cipher()?, own.expose(), &bound, body, &Limits::default()).map_err(|e| (1, format!("the box or its context was changed: {e:?}")))
}

fn run() -> Result<(), Failure> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let mode: fn(&[u8], &[u8], &[u8]) -> Result<Vec<u8>, Failure> = match arguments.iter().map(String::as_str).collect::<Vec<&str>>().as_slice() {
        ["seal"] => seal,
        ["open"] => |secret, context, sealed| open(secret, context, sealed).map(|key| key.to_vec()),
        _ => return Err((2, "usage: azlin_keybox seal|open, see the top of its source".to_string())),
    };
    let mut input = Zeroizing::new(Vec::new());
    std::io::stdin().take(MAX_INPUT + 1).read_to_end(&mut input).map_err(|e| broken("the input cannot be read", e))?;
    if input.len() as u64 > MAX_INPUT {
        return Err((2, format!("the input is longer than {MAX_INPUT} bytes")));
    }
    let short = || (2, "the input is too short".to_string());
    let (secret, rest) = input.split_at_checked(SECRET_BYTES).ok_or_else(short)?;
    let (length, rest) = rest.split_at_checked(2).ok_or_else(short)?;
    let length = usize::from(u16::from_be_bytes([length[0], length[1]]));
    let (context, data) = rest.split_at_checked(length).ok_or_else(short)?;
    if data.is_empty() {
        return Err(short());
    }
    let answer = Zeroizing::new(mode(secret, context, data)?);
    let mut out = std::io::stdout().lock();
    out.write_all(&answer).and_then(|()| out.flush()).map_err(|e| broken("the output cannot be written", e))
}
