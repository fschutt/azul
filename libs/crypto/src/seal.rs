//! Hybrid sealing: `seal_to` and `open`.
//!
//! The envelope (kind 1, `fmt_ver` 1):
//!
//! ```text
//! header (24, see header.rs: suite, key id of the recipient's public bundle)
//! kem part: for each KEM component in suite order, its ephemeral public key or ciphertext
//!           (suite 5: epk 32 | ML-KEM-1024 ciphertext 1568; suite 3: P-384 epk 97 | 1568)
//! nonce (24)
//! ct_len (u32 big endian)
//! ct (XChaCha20-Poly1305, tag included)
//! ```
//!
//! The AEAD key is HKDF-SHA-512 over `ss_lattice || ss_classical [|| ss_third] || epk || kem_cts
//! || recipient classical public || SHA-384(recipient lattice public) [|| SHA-384(third public)]`
//! with the suite's salt and info strings. Binding the ciphertexts and the recipient's public
//! keys into the key makes the combination a proper KEM combiner (both secrets, both
//! transcripts). The associated data is `header || kem part || u32 BE len(ctx) || ctx`, so the
//! context (a drive, a member, a purpose) is bound to the ciphertext.
//!
//! Suite 5 is byte-compatible with what `azlin-drop` 0.1 wrote first.

use zeroize::Zeroizing;

use crate::aead::{aead_open_with_nonce, aead_seal_with_nonce, AeadAlg, TAG_BYTES};
use crate::error::CryptoError;
use crate::header::{Header, Kind, HEADER_BYTES};
use crate::ids::{KeyId, SuiteId};
use crate::kem::{comp_decaps, comp_encaps, comp_info, public_digest, sealing_suite, split_exact, KemPublic, KemSecret, Role};
use crate::kdf::hkdf_sha512;
use crate::limits::cap;
use crate::policy::{Policy, RuleUse};
use crate::registry::{self, Suite};
use crate::rng::Rng;

/// The layout version of an envelope.
pub const ENVELOPE_FMT_VER: u8 = 1;
const NONCE_BYTES: usize = 24;

/// A sealed envelope and, when a peer rule allowed a weaker suite, the record to log and show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sealed {
    pub bytes: Vec<u8>,
    pub weaker_by: Option<RuleUse>,
}

fn context_aad(prefix: &[u8], ctx: &[u8]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(prefix.len() + 4 + ctx.len());
    aad.extend_from_slice(prefix);
    aad.extend_from_slice(&(ctx.len() as u32).to_be_bytes());
    aad.extend_from_slice(ctx);
    aad
}

/// Everything the key derivation reads, in the order it reads it.
struct Transcript<'a> {
    suite: &'a Suite,
    /// Shared secrets, in suite order.
    secrets: Vec<Zeroizing<Vec<u8>>>,
    /// Ephemeral public keys and ciphertexts, in suite order.
    cts: Vec<Vec<u8>>,
    /// The recipient's component public keys, in suite order.
    publics: Vec<&'a [u8]>,
}

impl Transcript<'_> {
    /// The 32-byte AEAD key.
    fn key(&self) -> Result<Zeroizing<[u8; 32]>, CryptoError> {
        let roles: Vec<Role> = self
            .suite
            .kem
            .iter()
            .map(|c| comp_info(c.alg).map(|i| i.role).ok_or(CryptoError::UnknownAlg(c.alg.0)))
            .collect::<Result<_, _>>()?;
        let mut ikm: Zeroizing<Vec<u8>> = Zeroizing::new(Vec::new());
        // Shared secrets: lattice first, then classical, then the third KEM.
        for wanted in [Role::Lattice, Role::Classical, Role::Third] {
            for (index, role) in roles.iter().enumerate() {
                if *role == wanted {
                    ikm.extend_from_slice(&self.secrets[index]);
                }
            }
        }
        // Ephemeral public keys and ciphertexts, in suite order.
        for ct in &self.cts {
            ikm.extend_from_slice(ct);
        }
        // The recipient's public keys: the classical one whole, the others by their SHA-384.
        for (index, role) in roles.iter().enumerate() {
            if *role == Role::Classical {
                ikm.extend_from_slice(self.publics[index]);
            } else {
                ikm.extend_from_slice(&public_digest(self.publics[index]));
            }
        }
        let mut key = Zeroizing::new([0u8; 32]);
        hkdf_sha512(self.suite.labels.salt, &ikm, self.suite.labels.info, &mut *key)?;
        Ok(key)
    }
}

/// Seals `data` to `to`, for a recipient of our own (no peer rule applies). The suite is the
/// recipient's: the sender reads it from the published key. The policy decides whether this
/// program may write under it.
///
/// `ctx` is bound into the associated data: open with the same `ctx` or the tag fails.
///
/// # Errors
///
/// `UnknownSuite`, `Unsupported` (a reserved suite), `Refused` (the policy forbids the suite),
/// `BadKey` (a public key that is not valid), `TooLarge`, `Rng`.
pub fn seal_to(policy: &Policy, to: &KemPublic, ctx: &[u8], data: &[u8], rng: &mut dyn Rng) -> Result<Vec<u8>, CryptoError> {
    seal_inner(policy, None, to, ctx, data, rng).map(|sealed| sealed.bytes)
}

/// As [`seal_to`], for a named peer: a weaker suite is allowed when the policy holds an active
/// [`crate::policy::PeerRule`] for `peer` that names it. The result carries the record to log.
///
/// # Errors
///
/// As [`seal_to`].
pub fn seal_to_peer(policy: &Policy, peer: &str, to: &KemPublic, ctx: &[u8], data: &[u8], rng: &mut dyn Rng) -> Result<Sealed, CryptoError> {
    seal_inner(policy, Some(peer), to, ctx, data, rng)
}

fn seal_inner(policy: &Policy, peer: Option<&str>, to: &KemPublic, ctx: &[u8], data: &[u8], rng: &mut dyn Rng) -> Result<Sealed, CryptoError> {
    cap("plaintext", data.len(), policy.limits.max_plaintext)?;
    cap("context", ctx.len(), policy.limits.max_context)?;
    cap("key-bundle", to.bytes.len(), policy.limits.max_key_bundle)?;
    let suite = registry::suite(to.suite)?;
    let rule = policy.admit_produce(suite, peer)?;
    let bytes = seal_core(to, ctx, data, rng)?;
    Ok(Sealed { bytes, weaker_by: rule.map(|r| r.used(Some(suite.id), None)) })
}

/// The sealing itself, after the policy has said yes. Tests call it to make an envelope under a
/// suite the policy refuses to write (a deprecated one), so the reader can be tested.
pub(crate) fn seal_core(to: &KemPublic, ctx: &[u8], data: &[u8], rng: &mut dyn Rng) -> Result<Vec<u8>, CryptoError> {
    let suite = sealing_suite(to.suite)?;
    to.validate()?;
    let publics = split_exact(suite, &to.bytes, |i| i.public_len, "kem-public-length")?;

    let mut secrets = Vec::with_capacity(suite.kem.len());
    let mut cts = Vec::with_capacity(suite.kem.len());
    for (component, public) in suite.kem.iter().zip(&publics) {
        let (ct, ss) = comp_encaps(component.alg, public, rng)?;
        cts.push(ct);
        secrets.push(ss);
    }
    let transcript = Transcript { suite, secrets, cts, publics };
    let key = transcript.key()?;
    let mut nonce = [0u8; NONCE_BYTES];
    rng.fill(&mut nonce)?;

    let header = Header::new(Kind::Envelope, ENVELOPE_FMT_VER, suite.id, to.key_id());
    let mut prefix = header.to_bytes().to_vec();
    for ct in &transcript.cts {
        prefix.extend_from_slice(ct);
    }
    let aad = context_aad(&prefix, ctx);
    let aead = AeadAlg::from_id(suite.aead)?;
    let body = aead_seal_with_nonce(aead, &*key, &nonce, &aad, data)?;
    let body_len = u32::try_from(body.len()).map_err(|_| CryptoError::TooLarge { what: "plaintext", len: body.len(), max: u32::MAX as usize })?;

    let mut out = prefix;
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&body_len.to_be_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

/// Reads the header of an envelope without opening it: the suite and the key id say which key
/// to try and whether this build knows the suite.
///
/// # Errors
///
/// A [`CryptoError::Malformed`] naming the header problem.
pub fn peek(envelope: &[u8]) -> Result<Header, CryptoError> {
    let header = Header::from_bytes(envelope).map_err(|e| CryptoError::Malformed(match e {
        crate::header::HeaderError::Short => "envelope-short",
        crate::header::HeaderError::BadMagic => "envelope-magic",
        crate::header::HeaderError::BadKind(_) => "envelope-kind",
        crate::header::HeaderError::Flags(_) => "envelope-flags",
        _ => "envelope-header",
    }))?;
    if header.kind != Kind::Envelope {
        return Err(CryptoError::Malformed("envelope-kind"));
    }
    if header.fmt_ver == 0 || header.fmt_ver > ENVELOPE_FMT_VER {
        return Err(CryptoError::Malformed("envelope-fmt-ver"));
    }
    Ok(header)
}

/// Opens an envelope made by [`seal_to`].
///
/// # Errors
///
/// `UnknownSuite(n)` for a suite this build has never heard of (never skipped, never guessed),
/// `Refused` when the policy does not accept the suite, `Unsupported`, `WrongKey` when the secret
/// is not the one the envelope was sealed to, `Malformed` for a bad layout, `AuthFailed` for a
/// bad tag (wrong context, altered bytes), `TooLarge`.
pub fn open(policy: &Policy, secret: &KemSecret, ctx: &[u8], envelope: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    cap("envelope", envelope.len(), policy.limits.max_envelope)?;
    cap("context", ctx.len(), policy.limits.max_context)?;
    let header = peek(envelope)?;
    let suite = registry::suite(header.suite)?;
    policy.admit_consume(suite, None)?;
    let suite = sealing_suite(header.suite)?;
    if secret.suite() != suite.id {
        return Err(CryptoError::WrongKey);
    }
    let own_public = secret.public()?;
    if own_public.key_id() != header.key_id {
        return Err(CryptoError::WrongKey);
    }

    // The layout: kem part, nonce, length, body.
    let mut kem_len = 0usize;
    for component in suite.kem {
        kem_len += comp_info(component.alg).ok_or(CryptoError::UnknownAlg(component.alg.0))?.ct_len;
    }
    let after_header = envelope.get(HEADER_BYTES..).ok_or(CryptoError::Malformed("envelope-short"))?;
    let (kem_part, rest) = after_header.split_at_checked(kem_len).ok_or(CryptoError::Malformed("envelope-short"))?;
    let (nonce, rest) = rest.split_at_checked(NONCE_BYTES).ok_or(CryptoError::Malformed("envelope-short"))?;
    let (len_bytes, body) = rest.split_at_checked(4).ok_or(CryptoError::Malformed("envelope-short"))?;
    let body_len = u32::from_be_bytes([len_bytes[0], len_bytes[1], len_bytes[2], len_bytes[3]]) as usize;
    if body.len() != body_len || body_len < TAG_BYTES {
        return Err(CryptoError::Malformed("envelope-length"));
    }

    let cts = split_exact(suite, kem_part, |i| i.ct_len, "envelope-kem-part")?;
    let seeds = secret.seeds();
    let secret_parts = split_exact(suite, seeds, |i| i.secret_len, "kem-secret-length")?;
    let public_parts = split_exact(suite, &own_public.bytes, |i| i.public_len, "kem-public-length")?;
    let mut secrets = Vec::with_capacity(suite.kem.len());
    for ((component, seed), ct) in suite.kem.iter().zip(&secret_parts).zip(&cts) {
        secrets.push(comp_decaps(component.alg, seed, ct)?);
    }
    let transcript = Transcript { suite, secrets, cts: cts.iter().map(|c| c.to_vec()).collect(), publics: public_parts };
    let key = transcript.key()?;

    let prefix = envelope.get(..HEADER_BYTES + kem_len).ok_or(CryptoError::Malformed("envelope-short"))?;
    let aad = context_aad(prefix, ctx);
    aead_open_with_nonce(AeadAlg::from_id(suite.aead)?, &*key, nonce, &aad, body)
}

/// Opens an envelope with `old` and seals the same plaintext to `to` under a new context. The data
/// the envelope protects (the file bodies) is not touched: only the holder of the old secret can
/// do this, so a server never rewraps. The result is written under the policy's rules, so the
/// new suite must be one the policy may produce.
///
/// # Errors
///
/// As [`open`] and [`seal_to`].
pub fn rewrap(
    policy: &Policy,
    old: &KemSecret,
    old_ctx: &[u8],
    envelope: &[u8],
    to: &KemPublic,
    new_ctx: &[u8],
    rng: &mut dyn Rng,
) -> Result<Vec<u8>, CryptoError> {
    let plain = open(policy, old, old_ctx, envelope)?;
    seal_to(policy, to, new_ctx, &plain, rng)
}

/// The suite and key id an envelope is under: what a dashboard lists for "still under a
/// deprecated suite".
///
/// # Errors
///
/// As [`peek`].
pub fn suite_of(envelope: &[u8]) -> Result<(SuiteId, KeyId), CryptoError> {
    let header = peek(envelope)?;
    Ok((header.suite, header.key_id))
}

/// The bytes of an envelope that `seal_to` makes under `suite` for `data_len` bytes of data: the
/// header, one ephemeral key or ciphertext per KEM component, the nonce, the length word and the
/// ciphertext with its tag. 1,733 bytes more than the data for suite 3, 23,429 more for suite 4 (its FrodoKEM ciphertext
/// of 21,696 bytes includes the 64-byte salt of the standard).
/// A caller that caps a sealed field takes the number from here, never from a constant of its
/// own.
///
/// # Errors
///
/// `UnknownSuite`, `Unsupported` (a suite without a KEM, or one this build cannot run).
pub fn sealed_len(suite: SuiteId, data_len: usize) -> Result<usize, CryptoError> {
    let s = sealing_suite(suite)?;
    let mut total = HEADER_BYTES + NONCE_BYTES + 4 + TAG_BYTES + data_len;
    for component in s.kem {
        total += comp_info(component.alg).ok_or(CryptoError::UnknownAlg(component.alg.0))?.ct_len;
    }
    Ok(total)
}

/// The most that any sealing suite adds to its data ([`sealed_len`] with no data): the suite for
/// roots, 23,429 bytes today. A suite that is added to the registry changes it, so a cap that
/// follows this number follows the registry.
#[must_use]
pub fn sealed_overhead_max() -> usize {
    registry::suites().iter().filter_map(|s| sealed_len(s.id, 0).ok()).max().unwrap_or(0)
}

#[cfg(test)]
#[path = "seal_test.rs"]
mod seal_test;

#[cfg(test)]
#[path = "seal_len_test.rs"]
mod seal_len_test;
