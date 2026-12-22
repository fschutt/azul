//! The token a device holds (planning/architecture.md section 5.3 `reg_family`: "Devices use
//! rotating families"; section 2.4 "token families, reuse detection"; build unit S9, lane W1-S9b).
//!
//! A token is `dt_` + the family id (32 lower-case hex digits) + `.` + the secret (43 URL-safe
//! base64 characters, no padding: 32 bytes). The REGISTRY NEVER STORES IT: it stores
//! `TokenHash::of_secret` of the secret (azlin-regbase's one derivation, BLAKE3 under
//! `azlin-token-hash-v1`), and a presented token is hashed once and then only compared by hash
//! (`family::classify`).
//!
//! The secret half lives only in [`azlin_keys::Secret`] (wiped on drop, no `Clone`, no `Copy`, no
//! `Default`, no `Display`, a `Debug` that prints `***`), and the three types of this file are
//! witnesses (`azlin_proto::witness!`: a derive of `Clone` or `Default`, or a `From<&str>`, breaks
//! the build of the crate):
//!
//! - [`Token`]: a token the server MADE (only [`crate::session::PendingToken::into_answer`] makes
//!   one), on its way to the device;
//! - [`PresentedSecret`]: the secret half a client PRESENTED, only to be hashed;
//! - [`parse_token`]: the one strict reader of the text form; it refuses everything that is not
//!   exactly the form above (a wrong prefix, an upper-case family, a short or long secret,
//!   padding, white space, a NUL, a last character whose spare bits are not zero: two texts never
//!   name one secret) and its error says nothing about the text.
//!
//! What the three refuse, each with the control that compiles (rustc 1.99, E0599 and E0277):
//!
//! ```compile_fail,E0599
//! fn copy(t: azlin_registry::session::Token) -> (azlin_registry::session::Token, azlin_registry::session::Token) {
//!     (t.clone(), t)
//! }
//! ```
//!
//! ```compile_fail,E0599
//! fn make() -> azlin_registry::session::PresentedSecret {
//!     azlin_registry::session::PresentedSecret::default()
//! }
//! ```
//!
//! ```compile_fail,E0277
//! fn from_text() -> azlin_registry::session::Token {
//!     "dt_0000000000000000000000000000000.AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".into()
//! }
//! ```
//!
//! The control reads what a token may be asked:
//!
//! ```
//! fn family_of(t: &azlin_registry::session::Token) -> azlin_registry::base::FamilyId {
//!     t.family()
//! }
//! fn hash_of(s: &azlin_registry::session::PresentedSecret) -> azlin_registry::base::TokenHash {
//!     azlin_registry::session::token_hash(s)
//! }
//! ```

use core::fmt;

use azlin_creds::FamilyToken;
use azlin_keys::Secret;
use azlin_regbase::{FamilyId, TokenHash};
use zeroize::{Zeroize, ZeroizeOnDrop};

/// The text every token starts with.
pub const TOKEN_PREFIX: &str = "dt_";

/// How many hex digits the family id of a token has.
pub const TOKEN_FAMILY_LEN: usize = 32;

/// How many base64 characters the secret of a token has (32 bytes, no padding).
pub const TOKEN_SECRET_LEN: usize = 43;

/// How many bytes the text of a token has: the prefix, the family, the dot and the secret.
pub const TOKEN_TEXT_LEN: usize = 3 + TOKEN_FAMILY_LEN + 1 + TOKEN_SECRET_LEN;

/// How many bytes the secret of a token has.
const SECRET_LEN: usize = 32;

/// Why a text is not a token. One word: it names no part of the text (a refusal that said which
/// part failed would be an oracle on the bytes of a secret).
///
/// Caller: `parse_token`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TokenError {
    /// The text is not exactly `dt_<32 hex>.<43 base64url>`.
    #[error("not a device token")]
    Malformed,
}

/// A device token the server made: the family it belongs to and the secret half. It exists only in
/// the answer of a refresh ([`crate::session::PendingToken::into_answer`] makes it) and leaves it as
/// a [`FamilyToken`] (the frame of azlin-creds) or as text.
///
/// No `Clone`, no `Copy`, no `Default`, no `From<&str>` (a witness); `Debug` prints the family and
/// `***`.
///
/// Implements planning/architecture.md section 5.3 (`reg_family`: the token is what the device
/// holds, its hash is what the registry stores).
///
/// Caller: `RefreshAnswer::token`; S9i's `finish_refresh` (the one place a token leaves), S9h's
/// tests.
pub struct Token {
    family: FamilyId,
    secret: Secret<SECRET_LEN>,
}

azlin_proto::witness!(Token);

impl Token {
    /// The token of this family with this secret: only the answer of a refresh makes one.
    pub(crate) fn new(family: FamilyId, secret: Secret<SECRET_LEN>) -> Token {
        Token { family, secret }
    }

    /// The family the token belongs to (public data: it is in every credential of the family).
    pub fn family(&self) -> FamilyId {
        self.family
    }

    /// The token as the frame of azlin-creds carries it (binary: the family and the 32-byte secret).
    /// The secret MOVES: nothing is copied.
    ///
    /// Caller: S9i's `finish_refresh`.
    pub fn into_family_token(self) -> FamilyToken {
        FamilyToken::new(self.family, self.secret)
    }

    /// The text of the token, `dt_<family>.<secret>`, in a buffer that is wiped on drop: the one
    /// rendering of the form [`parse_token`] reads.
    ///
    /// Seam: the token server's switch-over (S9-int), whose routes carry a token as text.
    pub fn text(&self) -> Secret<TOKEN_TEXT_LEN> {
        render(&self.family, &self.secret)
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Token({:?}, secret ***)", self.family)
    }
}

/// The secret half of a token a client presented: it is hashed ([`token_hash`]) and nothing else.
/// Wiped on drop; no `Clone`, no `Copy`, no `Default`, no `From<&str>` (a witness); `Debug` prints
/// `PresentedSecret(***)`.
///
/// Implements planning/architecture.md section 5.3 (only a hash of a token is stored).
///
/// Caller: `parse_token`, `token_hash`; S6's verb handler (a token that arrives as text).
pub struct PresentedSecret(Secret<SECRET_LEN>);

azlin_proto::witness!(PresentedSecret);

impl PresentedSecret {
    /// The presented secret of these 32 bytes (a frame of azlin-creds carries it as a
    /// `Secret<32>`).
    ///
    /// Seam: the verb handler of S6.
    pub fn new(secret: Secret<SECRET_LEN>) -> PresentedSecret {
        PresentedSecret(secret)
    }

    /// The text of a token with this secret in this family, in a wiped buffer: what [`parse_token`]
    /// reads back.
    ///
    /// Seam: the tests of S9h and the token server's switch-over (S9-int).
    pub fn text(&self, family: &FamilyId) -> Secret<TOKEN_TEXT_LEN> {
        render(family, &self.0)
    }
}

impl fmt::Debug for PresentedSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PresentedSecret(***)")
    }
}

impl Zeroize for PresentedSecret {
    fn zeroize(&mut self) {
        self.0.zeroize();
    }
}

impl ZeroizeOnDrop for PresentedSecret {}

/// The hash of a presented secret: `TokenHash::of_secret` (BLAKE3 in its `derive_key` mode under
/// `azlin-token-hash-v1`), the one derivation of a token hash. What the registry compares and
/// stores.
///
/// Implements planning/architecture.md section 5.3 (`reg_family`: "current and previous token
/// hash").
///
/// Caller: `prepare_refresh` hashes the secret of a frame the same way; the verb handler of S6.
pub fn token_hash(secret: &PresentedSecret) -> TokenHash {
    TokenHash::of_secret(&secret.0)
}

/// The family and the secret of a token text. STRICT: exactly `dt_` (lower case), 32 lower-case hex
/// digits, a dot and 43 URL-safe base64 characters whose last character has its two spare bits
/// zero; anything else (another length, padding, white space, a NUL, another alphabet, a second
/// dot) is [`TokenError::Malformed`], and the error names nothing of the text. Whatever parses
/// renders back to exactly the same text ([`PresentedSecret::text`]).
///
/// Implements planning/architecture.md section 5.3 (the form of `dt_<family>.<secret>`).
///
/// Seam: the verb handler of S6 and the token server's switch-over (S9-int): a token that arrives
/// as text.
pub fn parse_token(text: &str) -> Result<(FamilyId, PresentedSecret), TokenError> {
    let rest = text
        .strip_prefix(TOKEN_PREFIX)
        .ok_or(TokenError::Malformed)?;
    let (family_text, secret_text) = rest.split_once('.').ok_or(TokenError::Malformed)?;
    if family_text.len() != TOKEN_FAMILY_LEN || secret_text.len() != TOKEN_SECRET_LEN {
        return Err(TokenError::Malformed);
    }
    let family = FamilyId::parse_hex(family_text).map_err(|_| TokenError::Malformed)?;
    let secret = decode_secret(secret_text.as_bytes())?;
    Ok((family, PresentedSecret(secret)))
}

/// The six-bit value of a URL-safe base64 character; `None` for any other byte (padding and white
/// space included).
fn sextet(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'-' => Some(62),
        b'_' => Some(63),
        _ => None,
    }
}

/// The URL-safe base64 character of a six-bit value (the callers mask to six bits).
fn sextet_char(value: u8) -> u8 {
    match value {
        0..=25 => b'A' + value,
        26..=51 => b'a' + (value - 26),
        52..=61 => b'0' + (value - 52),
        62 => b'-',
        _ => b'_',
    }
}

/// The 32 bytes of a 43-character base64 text, written straight into a [`Secret`]: canonical only
/// (the two spare bits of the last character are zero, so one secret has one text). On any refusal
/// the half-written secret is dropped, which wipes it.
fn decode_secret(text: &[u8]) -> Result<Secret<SECRET_LEN>, TokenError> {
    let mut secret = Secret::<SECRET_LEN>::from_bytes([0u8; SECRET_LEN]);
    let out = secret.expose_mut();
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    let mut written = 0usize;
    for &character in text {
        let value = sextet(character).ok_or(TokenError::Malformed)?;
        acc = (acc << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            let slot = out.get_mut(written).ok_or(TokenError::Malformed)?;
            *slot = ((acc >> bits) & 0xff) as u8;
            written += 1;
            acc &= (1u32 << bits) - 1;
        }
    }
    // 43 characters are 258 bits: 32 bytes and two spare bits, which must be zero
    let canonical = written == SECRET_LEN && bits == 2 && acc == 0;
    acc.zeroize();
    if canonical {
        Ok(secret)
    } else {
        Err(TokenError::Malformed)
    }
}

/// The text of a token: the prefix, the family in hex, a dot and the secret in base64, in a buffer
/// that is wiped on drop (the secret never passes through a `String`).
fn render(family: &FamilyId, secret: &Secret<SECRET_LEN>) -> Secret<TOKEN_TEXT_LEN> {
    let mut text = Secret::<TOKEN_TEXT_LEN>::from_bytes([0u8; TOKEN_TEXT_LEN]);
    let mut cursor = text.expose_mut().iter_mut();
    // the lengths add up to the buffer's exactly (TOKEN_TEXT_LEN): a write past it cannot happen,
    // and the render test compares the whole text with an independent encoder
    let mut put = |byte: u8| {
        if let Some(slot) = cursor.next() {
            *slot = byte;
        }
    };
    for byte in TOKEN_PREFIX.bytes() {
        put(byte);
    }
    for byte in family.to_hex().bytes() {
        put(byte);
    }
    put(b'.');
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for &byte in secret.expose() {
        acc = (acc << 8) | u32::from(byte);
        bits += 8;
        while bits >= 6 {
            bits -= 6;
            put(sextet_char(((acc >> bits) & 0x3f) as u8));
        }
        acc &= (1u32 << bits) - 1;
    }
    if bits > 0 {
        put(sextet_char(((acc << (6 - bits)) & 0x3f) as u8));
    }
    acc.zeroize();
    text
}
