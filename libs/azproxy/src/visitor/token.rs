//! The sealed texts of a site: the token of a visitor, the session in the cookie, and the short-lived ones of a sign-in.
//!
//! ```text
//! base64url( header (24 bytes: AZX, kind token, suite, key id) || nonce || AEAD( JSON ) )
//! ```
//!
//! The AEAD is the one of the suite in the header (suite 3: XChaCha20-Poly1305). Its additional data is the header, the purpose and the
//! host, so a token of one site does not open at another, and a session is no token. The key id picks the key of the ring
//! ([`super::access`]); every server of the site has the ring, so every server opens what any of them made.
//!
//! The nonce is a MAC of the purpose, the host and the text (as in SIV): the same text gives the same token on every server, and two
//! texts never share a nonce. That is what bounds the limits of a visitor: a session has one token in five minutes, not as many as it asks for.

use azul_crypto::{
    aead::{aead_open_with_nonce, aead_seal_with_nonce, AeadAlg},
    header::{Header, Kind, HEADER_BYTES},
    ids::KeyId,
    kdf::{kdf, mac, Context},
    registry::{suite, SUITE_STRONG_1024},
    SuiteId,
};
use azlin_sdt::text::base64url;
use serde_json::Value;
use zeroize::Zeroizing;

use super::access::Access;

/// The layout of the sealed text.
const FORMAT: u8 = 1;
/// The suite that new texts are made under.
const SUITE: SuiteId = SUITE_STRONG_1024;
/// The suites that are opened. A new suite is added here first, and made the one of [`SUITE`] when every server knows it.
const ACCEPTED: [SuiteId; 1] = [SUITE_STRONG_1024];
/// The longest sealed text that is opened.
pub const MAX_TEXT: usize = 8 * 1024;

/// What a sealed text is for. One is never taken for another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// The token of a visitor: `Authorization: Bearer`, fifteen minutes.
    Token,
    /// The session, in the cookie.
    Session,
    /// What the browser holds during a sign-in: state, nonce and verifier, or the challenge of a passkey.
    Flow,
    /// The link in a mail.
    Mail,
    /// An invitation to add a passkey.
    Invite,
    /// The challenge that a native app signs.
    Challenge,
    /// A browser in which a person has signed in before.
    Known,
    /// The proof that a list of sign-outs and passkeys comes from a server of the site.
    Share,
}

impl Purpose {
    fn word(self) -> &'static str {
        match self {
            Purpose::Token => "token",
            Purpose::Session => "session",
            Purpose::Flow => "flow",
            Purpose::Mail => "mail",
            Purpose::Invite => "invite",
            Purpose::Challenge => "challenge",
            Purpose::Known => "known",
            Purpose::Share => "share",
        }
    }
}

/// One key of the ring with what is derived from it.
struct Derived {
    id: KeyId,
    seal: Zeroizing<[u8; 32]>,
    nonce: Zeroizing<[u8; 32]>,
}

/// The ring of a site, ready to seal and to open.
pub struct Ring {
    host: String,
    access: Access,
    keys: Vec<Derived>,
}

impl std::fmt::Debug for Ring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Ring({}, {} keys)", self.host, self.keys.len())
    }
}

/// The parts with their lengths, so that two lists of parts never give the same bytes.
fn joined(parts: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(parts.iter().map(|part| part.len() + 8).sum());
    for part in parts {
        out.extend_from_slice(&(part.len() as u64).to_be_bytes());
        out.extend_from_slice(part);
    }
    out
}

impl Ring {
    /// The ring of `access`.
    ///
    /// # Errors
    ///
    /// The words of the key derivation, which does not refuse these lengths.
    pub fn new(access: &Access) -> Result<Ring, String> {
        let derive = |label: &'static str, secret: &[u8; 32], out: &mut [u8]| kdf(&Context(label), &[secret], out).map_err(|error| format!("the keys of the site: {error:?}"));
        let mut keys = Vec::with_capacity(access.keys.len());
        for key in &access.keys {
            let (mut id, mut seal, mut nonce) = ([0u8; 16], Zeroizing::new([0u8; 32]), Zeroizing::new([0u8; 32]));
            derive("azproxy visitor 1 key id", &key.secret, &mut id)?;
            derive("azproxy visitor 1 seal", &key.secret, &mut *seal)?;
            derive("azproxy visitor 1 nonce", &key.secret, &mut *nonce)?;
            keys.push(Derived { id: KeyId(id), seal, nonce });
        }
        Ok(Ring { host: access.site.clone(), access: access.clone(), keys })
    }

    #[must_use]
    pub fn access(&self) -> &Access {
        &self.access
    }

    fn bound(&self, header: &Header, purpose: Purpose) -> Vec<u8> {
        joined(&[&header.to_bytes(), b"azproxy-visitor-1", purpose.word().as_bytes(), self.host.as_bytes()])
    }

    /// Seals `claims` for `purpose` with the key that is in use at `now`.
    ///
    /// # Errors
    ///
    /// A short sentence when the text would be longer than [`MAX_TEXT`], or the crypto refuses.
    pub fn seal(&self, purpose: Purpose, claims: &Value, now: u64) -> Result<String, String> {
        let key = self.keys.get(self.access.current(now)).ok_or("the site has no key")?;
        let header = Header::new(Kind::Token, FORMAT, SUITE, key.id);
        let alg = suite(SUITE).and_then(|suite| AeadAlg::from_id(suite.aead)).map_err(|error| format!("{error:?}"))?;
        let plain = Zeroizing::new(claims.to_string().into_bytes());
        let sum = mac(&*key.nonce, &joined(&[purpose.word().as_bytes(), self.host.as_bytes(), &plain])).map_err(|error| format!("{error:?}"))?;
        let nonce = &sum[..alg.nonce_len()];
        let sealed = aead_seal_with_nonce(alg, &*key.seal, nonce, &self.bound(&header, purpose), &plain).map_err(|error| format!("{error:?}"))?;
        let text = base64url(&[&header.to_bytes(), nonce, &sealed].concat());
        if text.len() > MAX_TEXT {
            return Err("the claims are too long".to_string());
        }
        Ok(text)
    }

    /// Opens a text that [`Ring::seal`] made for the same purpose and host, with a key that is still alive at `now`. The times in it are
    /// for the caller to check.
    #[must_use]
    pub fn open(&self, purpose: Purpose, text: &str, now: u64) -> Option<Value> {
        if text.is_empty() || text.len() > MAX_TEXT {
            return None;
        }
        let bytes = crate::acme::unbase64(text, true)?;
        let header = Header::from_bytes(&bytes).ok()?;
        header.accepted(Kind::Token, FORMAT, &ACCEPTED).ok()?;
        let (at, key) = self.keys.iter().enumerate().find(|(_, key)| key.id == header.key_id)?;
        if !self.access.alive(at, now) {
            return None;
        }
        let alg = suite(header.suite).and_then(|suite| AeadAlg::from_id(suite.aead)).ok()?;
        let rest = &bytes[HEADER_BYTES..];
        if rest.len() < alg.nonce_len() {
            return None;
        }
        let (nonce, sealed) = rest.split_at(alg.nonce_len());
        let plain = aead_open_with_nonce(alg, &*key.seal, nonce, &self.bound(&header, purpose), sealed).ok()?;
        serde_json::from_slice(&plain).ok()
    }

    /// The id of a person at this site: a keyed hash of what names them there (the issuer and its subject, a key). It says nothing about
    /// the person, it is another one at another site, and it stays the same when the keys of the ring change.
    #[must_use]
    pub fn subject(&self, parts: &[&[u8]]) -> String {
        mac(&*self.access.subject_key, &joined(parts)).map(|sum| azlin_sdt::text::hex(&sum[..16])).unwrap_or_default()
    }
}

/// Seals an invitation: for a member of the team, or for a new person of the mode passkeys.
///
/// # Errors
///
/// The words of the random source or the crypto.
pub fn invitation(ring: &Ring, member: Option<&str>, seconds: u64, now: u64) -> Result<String, String> {
    let id = super::random(16).map_err(|_| "the random source of this server did not answer".to_string())?;
    ring.seal(Purpose::Invite, &serde_json::json!({"j": id, "m": member, "e": now + seconds}), now)
}

#[cfg(test)]
#[path = "token_test.rs"]
mod tests;
