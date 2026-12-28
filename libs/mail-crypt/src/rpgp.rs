//! The OpenPGP engine: rPGP (crate `pgp`). This file is the only one that names the library.
//!
//! What the library does: the packets' contents, the public-key and symmetric cryptography, the hashes. What is
//! decided here, because the library leaves it to its caller:
//!
//! - which packets it gets at all ([`crate::packets`]);
//! - what of a key counts: the newest self-signature of each part, revocations, expiry, key flags, the
//!   back signature of a signing subkey ([`judge`]);
//! - that a hash is strong enough (the library takes SHA-1 and MD5), that a critical part of a signature that
//!   is not understood makes it void, and for whom a signature inside a message was meant;
//! - how much a message may unpack to and how much work a passphrase may ask for;
//! - what stands inside an encrypted message: the library decrypts it and checks its integrity, [`packets::inside`]
//!   reads it, and the library gets the signature packets that pass.
//!
//! RSA: a private operation runs in `rsa` 0.10, constant in time, and is blinded with random bytes of the
//! system (feature `rsa-blinding` of azlin-crypto). New keys are never RSA.

use std::io::{Cursor, Read as _};

use azul_crypto::{kdf::Blake3Stream, Rng};
use pgp::{
    composed::{
        DecryptionOptions, Deserializable, DetachedSignature, Edata, Esk, KeyType, Message, MessageBuilder, PlainSessionKey, SignedKeyDetails,
        SignedPublicKey, SignedPublicSubKey, SignedSecretKey, SignedSecretSubKey, SubpacketConfig,
    },
    crypto::{
        aead::{AeadAlgorithm, ChunkSize},
        ecc_curve::ECCCurve,
        hash::HashAlgorithm,
        sym::SymmetricKeyAlgorithm,
    },
    packet::{
        self, Features, KeyFlags, ProtectedDataConfig, PubKeyInner, PublicKeyEncryptedSessionKey, RevocationCode, Signature, SignatureConfig,
        SignatureType, Subpacket, SubpacketData, SymEncryptedProtectedDataConfig, UserId,
    },
    ser::Serialize,
    types::{
        CompressionAlgorithm, DecryptionKey, EskType, ExpirationDuration, KeyDetails, KeyVersion, Password, PkeskVersion, PublicParams, S2kParams,
        SecretParams, SignedUser, SigningKey, StringToKey, Tag, Timestamp, VerifyingKey,
    },
};
use rand_core::{TryCryptoRng, TryRng};

use crate::{
    address,
    engine::{Cert, Certs, Detached, Engine, Fingerprint, Found, Issuer, KeyId, NewKey, Opened, Recipients, RevocationReason, SecretKey, Status},
    error::{cap, Error},
    limits::Limits,
    packets::{self, Look},
    secret::{SecretBytes, SecretText},
};

/// The engine.
#[derive(Debug, Default, Clone, Copy)]
pub struct Rpgp;

/// The most signatures of one key that are checked.
const CHECKS: usize = 400;
/// The most keys a signature may name as its own.
const ISSUERS: usize = 4;
/// How far the clock of a sender may be ahead.
const CLOCK: i64 = 24 * 3600;

// ==== random bytes ====

/// The caller's random source in the form the library takes, which cannot fail. When the source fails, this
/// goes on with bytes that are not random, so that a loop in the library ends, and remembers it: [`Source::done`]
/// is asked before anything made with it is given out.
struct Source<'a> {
    rng: &'a mut dyn Rng,
    failed: Option<Blake3Stream>,
}

impl<'a> Source<'a> {
    fn new(rng: &'a mut dyn Rng) -> Source<'a> {
        Source { rng, failed: None }
    }

    fn done(&self) -> Result<(), Error> {
        if self.failed.is_some() {
            Err(Error::Rng)
        } else {
            Ok(())
        }
    }
}

impl TryRng for Source<'_> {
    type Error = core::convert::Infallible;

    fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
        let mut bytes = [0u8; 4];
        self.try_fill_bytes(&mut bytes)?;
        Ok(u32::from_le_bytes(bytes))
    }

    fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
        let mut bytes = [0u8; 8];
        self.try_fill_bytes(&mut bytes)?;
        Ok(u64::from_le_bytes(bytes))
    }

    fn try_fill_bytes(&mut self, out: &mut [u8]) -> Result<(), Self::Error> {
        if self.failed.is_none() && self.rng.fill(out).is_err() {
            self.failed = Some(Blake3Stream::keyed(&[0; 32], b"the random source failed"));
        }
        if let Some(stream) = &mut self.failed {
            stream.fill(out);
        }
        Ok(())
    }
}

impl TryCryptoRng for Source<'_> {}

// ==== small translations ====

fn refused(_: pgp::errors::Error) -> Error {
    Error::Refused("openpgp")
}

fn malformed(_: pgp::errors::Error) -> Error {
    Error::Malformed("openpgp")
}

fn time(secs: i64) -> Result<Timestamp, Error> {
    u32::try_from(secs).map(Timestamp::from_secs).map_err(|_| Error::Refused("time"))
}

fn secs(at: Timestamp) -> i64 {
    i64::from(at.as_secs())
}

fn fingerprint_of(key: &impl KeyDetails) -> Result<Fingerprint, Error> {
    // `packets` let versions 4 and 6 through only; the library panics for others.
    Fingerprint::new(key.fingerprint().as_bytes()).ok_or(Error::Malformed("fingerprint"))
}

/// The end of something made at `from`.
fn end(from: i64, lasts: Option<ExpirationDuration>) -> Option<i64> {
    lasts.and_then(ExpirationDuration::as_secs).map(|n| from + i64::from(n))
}

fn is_strong(hash: Option<HashAlgorithm>) -> bool {
    matches!(hash, Some(HashAlgorithm::Sha256 | HashAlgorithm::Sha384 | HashAlgorithm::Sha512 | HashAlgorithm::Sha3_256 | HashAlgorithm::Sha3_512))
}

/// Whether every critical part of the signature is one that is understood here (RFC 9580, section 5.2.3.7:
/// a signature with an unknown critical part is in error).
fn is_understood(sig: &Signature) -> bool {
    sig.config().is_some_and(|config| {
        config.hashed_subpackets().filter(|part| part.is_critical).all(|part| {
            matches!(
                part.data,
                SubpacketData::SignatureCreationTime(_)
                    | SubpacketData::SignatureExpirationTime(_)
                    | SubpacketData::KeyExpirationTime(_)
                    | SubpacketData::IssuerKeyId(_)
                    | SubpacketData::IssuerFingerprint(_)
                    | SubpacketData::KeyFlags(_)
                    | SubpacketData::Features(_)
                    | SubpacketData::IsPrimary(_)
                    | SubpacketData::EmbeddedSignature(_)
                    | SubpacketData::RevocationReason(..)
                    | SubpacketData::Revocable(_)
                    | SubpacketData::SignersUserID(_)
                    | SubpacketData::IntendedRecipientFingerprint(_)
                    | SubpacketData::PreferredSymmetricAlgorithms(_)
                    | SubpacketData::PreferredHashAlgorithms(_)
                    | SubpacketData::PreferredCompressionAlgorithms(_)
                    | SubpacketData::PreferredAeadAlgorithms(_)
                    | SubpacketData::PreferredEncryptionModes(_)
                    | SubpacketData::KeyServerPreferences(_)
            )
        })
    })
}

fn has_flags(sig: &Signature) -> bool {
    sig.config().is_some_and(|c| c.hashed_subpackets().any(|p| matches!(p.data, SubpacketData::KeyFlags(_))))
}

fn newest<'s>(all: impl Iterator<Item = &'s Signature>) -> Option<&'s Signature> {
    all.max_by_key(|sig| sig.created())
}

// ==== what of a key counts ====

/// One key of a certificate that signs or that messages are encrypted to. `sub` is its place among the
/// subkeys; `None` is the main key.
#[derive(Debug, Clone)]
struct Part {
    sub: Option<usize>,
    id: KeyId,
    created: i64,
    expires: Option<i64>,
}

impl Part {
    fn is_valid(&self, at: i64) -> bool {
        self.created <= at && self.expires.is_none_or(|end| at < end)
    }
}

/// A public key after its signatures were checked, reduced to the ones that count.
struct Judged {
    key: SignedPublicKey,
    cert: Cert,
    /// The end of the main key.
    expires: Option<i64>,
    signs: Vec<Part>,
    encrypts: Vec<Part>,
    /// It reads the newer encrypted data (SEIPD version 2).
    reads_v2: bool,
}

/// Counts the signature checks of one key.
struct Checks(usize);

impl Checks {
    fn ok(&mut self, check: impl FnOnce() -> pgp::errors::Result<()>) -> Result<bool, Error> {
        self.0 += 1;
        cap("signature-checks", self.0, CHECKS)?;
        Ok(check().is_ok())
    }
}

/// The signatures of `sigs` that pass `keep` and `check`.
fn good(
    sigs: &[Signature],
    checks: &mut Checks,
    keep: impl Fn(&Signature) -> bool,
    check: impl Fn(&Signature) -> pgp::errors::Result<()>,
) -> Result<Vec<Signature>, Error> {
    let mut out: Vec<Signature> = Vec::new();
    for sig in sigs.iter().filter(|sig| keep(sig) && sig.created().is_some()) {
        if !out.contains(sig) && checks.ok(|| check(sig))? {
            out.push(sig.clone());
        }
    }
    Ok(out)
}

/// The user IDs and subkeys, each once with all its signatures: a copy that leaves a revocation out must not
/// stand beside the one that has it.
fn gathered(key: &SignedPublicKey) -> (Vec<SignedUser>, Vec<SignedPublicSubKey>) {
    let mut users: Vec<SignedUser> = Vec::new();
    for user in &key.details.users {
        match users.iter_mut().find(|known| known.id == user.id) {
            Some(known) => known.signatures.extend_from_slice(&user.signatures),
            None => users.push(user.clone()),
        }
    }
    let mut subkeys: Vec<SignedPublicSubKey> = Vec::new();
    for sub in &key.public_subkeys {
        match subkeys.iter_mut().find(|known| known.key == sub.key) {
            Some(known) => known.signatures.extend_from_slice(&sub.signatures),
            None => subkeys.push(sub.clone()),
        }
    }
    (users, subkeys)
}

/// Looks at everything a key says about itself and keeps what it signed.
fn judge(key: &SignedPublicKey) -> Result<Judged, Error> {
    let (all_users, all_subkeys) = gathered(key);
    let primary = &key.primary_key;
    let checks = &mut Checks(0);
    let is_v6 = primary.version() == KeyVersion::V6;
    let created = secs(primary.created_at());
    let typ = |wanted: SignatureType| move |sig: &Signature| sig.typ() == Some(wanted);
    let counts = |sig: &Signature| is_strong(sig.hash_alg()) && is_understood(sig);

    let revocations = good(&key.details.revocation_signatures, checks, typ(SignatureType::KeyRevocation), |sig| sig.verify_key(primary))?;
    let direct = good(&key.details.direct_signatures, checks, |sig| typ(SignatureType::Key)(sig) && counts(sig), |sig| sig.verify_key(primary))?;
    let direct: Vec<Signature> = newest(direct.iter()).cloned().into_iter().collect();

    // The user IDs: the newest certification of each, unless a revocation is as new.
    let mut users: Vec<SignedUser> = Vec::new();
    let mut names: Vec<(bool, Option<Timestamp>, String)> = Vec::new();
    let mut certified: Vec<Signature> = Vec::new();
    for user in &all_users {
        let Some(name) = user.id.as_str() else {
            continue;
        };
        let check = |sig: &Signature| sig.verify_certification(primary, Tag::UserId, &user.id);
        let is_cert = |sig: &Signature| sig.is_certification() && sig.typ() != Some(SignatureType::CertRevocation) && counts(sig);
        let certs = good(&user.signatures, checks, is_cert, check)?;
        let gone = good(&user.signatures, checks, typ(SignatureType::CertRevocation), check)?;
        let Some(cert) = newest(certs.iter()).cloned() else {
            continue;
        };
        let gone = newest(gone.iter()).cloned();
        if gone.as_ref().is_none_or(|gone| gone.created() < cert.created()) {
            names.push((cert.is_primary(), cert.created(), name.to_string()));
            certified.push(cert.clone());
        }
        users.push(SignedUser { id: user.id.clone(), signatures: [cert].into_iter().chain(gone).collect() });
    }
    // The main one first, then the newest.
    names.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));

    // The signature that says what the main key is for and when it ends: the newest one that says anything of it.
    // A version 6 key says it in its direct signature only.
    let main = if is_v6 {
        direct.first()
    } else {
        let all = || direct.iter().chain(&certified);
        newest(all().filter(|sig| has_flags(sig))).or_else(|| newest(all()))
    };
    let main = match main {
        Some(main) => main,
        // A revoked key may have nothing else left.
        None => revocations.first().ok_or(Error::Refused("no-self-signature"))?,
    };
    let expires = end(created, main.key_expiration_time());
    let uses = |sig: &Signature, key: &dyn KeyDetails| {
        let algorithm = key.algorithm();
        let flags = has_flags(sig).then(|| sig.key_flags());
        let signs = algorithm.can_sign() && flags.as_ref().is_none_or(KeyFlags::sign);
        let encrypts = algorithm.can_encrypt() && flags.as_ref().is_none_or(|f| f.encrypt_comms() || f.encrypt_storage());
        (signs, encrypts)
    };
    let (mut signs, mut encrypts) = (Vec::new(), Vec::new());
    let mut add = |part: Part, (s, e): (bool, bool)| {
        if s {
            signs.push(part.clone());
        }
        if e {
            encrypts.push(part);
        }
    };
    let fingerprint = fingerprint_of(primary)?;
    add(Part { sub: None, id: fingerprint.key_id(), created, expires }, uses(main, primary));

    let mut subkeys: Vec<SignedPublicSubKey> = Vec::new();
    for sub in &all_subkeys {
        let check = |sig: &Signature| sig.verify_subkey_binding(primary, &sub.key);
        let bindings = good(&sub.signatures, checks, |sig| typ(SignatureType::SubkeyBinding)(sig) && counts(sig), check)?;
        let gone = good(&sub.signatures, checks, typ(SignatureType::SubkeyRevocation), check)?;
        let binding = newest(bindings.iter()).cloned();
        if binding.is_none() && gone.is_empty() {
            continue;
        }
        if let Some(binding) = binding.as_ref().filter(|_| gone.is_empty()) {
            let (mut signs, encrypts) = uses(binding, &sub.key);
            // A signing subkey agrees to the binding with a signature of its own. Without it, somebody could bind
            // the subkey of another person and claim the signatures made with it.
            signs = signs
                && match binding.embedded_signature() {
                    Some(back) => {
                        is_strong(back.hash_alg()) && is_understood(back) && checks.ok(|| back.verify_primary_key_binding(&sub.key, primary))?
                    }
                    None => false,
                };
            let made = secs(sub.key.created_at());
            let ends = [expires, end(made, binding.key_expiration_time())].into_iter().flatten().min();
            add(Part { sub: Some(subkeys.len()), id: fingerprint_of(&sub.key)?.key_id(), created: made, expires: ends }, (signs, encrypts));
        }
        subkeys.push(SignedPublicSubKey { key: sub.key.clone(), signatures: binding.into_iter().chain(gone).collect() });
    }

    let last_encryption = if encrypts.iter().any(|p| p.expires.is_none()) { None } else { encrypts.iter().filter_map(|p| p.expires).max() };
    let reads_v2 = main.features().is_some_and(Features::seipd_v2);
    let revoked = !revocations.is_empty();
    let reduced = SignedPublicKey {
        primary_key: primary.clone(),
        details: SignedKeyDetails { revocation_signatures: revocations, direct_signatures: direct, users, user_attributes: Vec::new() },
        public_subkeys: subkeys,
    };
    let cert = Cert {
        data: reduced.to_bytes().map_err(malformed)?,
        algorithm: packets::algorithm_of(&primary.to_bytes().map_err(malformed)?).ok_or(Error::Refused("key-too-weak"))?,
        fingerprint,
        created,
        expires: [expires, last_encryption].into_iter().flatten().min(),
        revoked,
        user_ids: names.into_iter().map(|(_, _, name)| name).collect(),
        encryption_ids: encrypts.iter().map(|p| p.id).collect(),
        signing_ids: signs.iter().map(|p| p.id).collect(),
    };
    Ok(Judged { key: reduced, cert, expires, signs, encrypts, reads_v2 })
}

/// The one key in the data of a [`Cert`].
fn read_cert(cert: &Cert) -> Result<Judged, Error> {
    // The data was written by `judge`: it passed `packets` before.
    judge(&SignedPublicKey::from_bytes(Cursor::new(&cert.data[..])).map_err(malformed)?)
}

fn read_secret(key: &SecretKey) -> Result<(SignedSecretKey, Judged), Error> {
    let secret = SignedSecretKey::from_bytes(Cursor::new(key.secret.expose())).map_err(malformed)?;
    let judged = judge(&secret.to_public_key())?;
    Ok((secret, judged))
}

/// Two copies of one public key as one, with every signature of both. [`judge`] takes what counts.
fn united(mut key: SignedPublicKey, other: SignedPublicKey) -> SignedPublicKey {
    key.details.revocation_signatures.extend(other.details.revocation_signatures);
    key.details.direct_signatures.extend(other.details.direct_signatures);
    key.details.users.extend(other.details.users);
    key.public_subkeys.extend(other.public_subkeys);
    key
}

/// The secret key with the signatures that count, as it is kept.
fn finish(key: SignedSecretKey) -> Result<SecretKey, Error> {
    let public = key.to_public_key();
    finish_as(key, &public)
}

/// `key` with what `public` says of it: the signatures that count, of every copy that is known.
fn finish_as(mut key: SignedSecretKey, public: &SignedPublicKey) -> Result<SecretKey, Error> {
    let judged = judge(public)?;
    key.details = judged.key.details.clone();
    key.public_subkeys = Vec::new();
    let mut subkeys: Vec<SignedSecretSubKey> = Vec::new();
    for sub in key.secret_subkeys.drain(..) {
        let public = sub.key.public_key();
        if let Some(kept) = judged.key.public_subkeys.iter().find(|kept| kept.key == *public) {
            subkeys.push(SignedSecretSubKey { key: sub.key, signatures: kept.signatures.clone() });
        }
    }
    key.secret_subkeys = subkeys;
    // Judged again: a subkey whose secret half is missing is not this key's any more.
    let judged = judge(&key.to_public_key())?;
    Ok(SecretKey { cert: judged.cert, secret: SecretBytes::new(key.to_bytes().map_err(malformed)?) })
}

// ==== signing ====

/// The parts every signature made here has.
fn parts(key: &(impl KeyDetails + ?Sized), now: i64, more: Vec<SubpacketData>) -> Result<(Vec<Subpacket>, Vec<Subpacket>), Error> {
    let mut all = vec![SubpacketData::SignatureCreationTime(time(now)?), SubpacketData::IssuerFingerprint(key.fingerprint())];
    all.extend(more);
    let hashed = all.into_iter().map(Subpacket::regular).collect::<Result<_, _>>().map_err(refused)?;
    let unhashed = if key.version() == KeyVersion::V4 {
        vec![Subpacket::regular(SubpacketData::IssuerKeyId(key.legacy_key_id())).map_err(refused)?]
    } else {
        Vec::new()
    };
    Ok((hashed, unhashed))
}

fn config(
    key: &(impl SigningKey + ?Sized + Sized),
    typ: SignatureType,
    now: i64,
    more: Vec<SubpacketData>,
    source: &mut Source<'_>,
) -> Result<SignatureConfig, Error> {
    let mut config = SignatureConfig::from_key(source, key, typ).map_err(refused)?;
    (config.hashed_subpackets, config.unhashed_subpackets) = parts(key, now, more)?;
    Ok(config)
}

fn lasting(created: i64, expires: Option<i64>) -> Result<Option<SubpacketData>, Error> {
    let Some(at) = expires else {
        return Ok(None);
    };
    let secs = u32::try_from(at - created).ok().and_then(core::num::NonZero::new).ok_or(Error::Refused("expiry"))?;
    Ok(Some(SubpacketData::KeyExpirationTime(ExpirationDuration::from_secs(secs))))
}

/// What a key made here says about itself.
fn preferences() -> Vec<SubpacketData> {
    let mut features = Features::default();
    features.set_seipd_v1(true);
    vec![
        SubpacketData::Features(features),
        SubpacketData::PreferredSymmetricAlgorithms(
            [SymmetricKeyAlgorithm::AES256, SymmetricKeyAlgorithm::AES192, SymmetricKeyAlgorithm::AES128].into_iter().collect(),
        ),
        SubpacketData::PreferredHashAlgorithms([HashAlgorithm::Sha512, HashAlgorithm::Sha384, HashAlgorithm::Sha256].into_iter().collect()),
        SubpacketData::PreferredCompressionAlgorithms(
            [CompressionAlgorithm::Uncompressed, CompressionAlgorithm::ZLIB, CompressionAlgorithm::ZIP].into_iter().collect(),
        ),
    ]
}

/// What an older signature said, without the times and the issuer, to be said again.
fn again(sig: &Signature) -> Vec<SubpacketData> {
    let Some(config) = sig.config() else {
        return Vec::new();
    };
    let embedded = config.unhashed_subpackets().filter(|p| matches!(p.data, SubpacketData::EmbeddedSignature(_)));
    config
        .hashed_subpackets()
        .chain(embedded)
        .map(|p| p.data.clone())
        .filter(|d| {
            !matches!(
                d,
                SubpacketData::SignatureCreationTime(_)
                    | SubpacketData::SignatureExpirationTime(_)
                    | SubpacketData::KeyExpirationTime(_)
                    | SubpacketData::IssuerFingerprint(_)
                    | SubpacketData::IssuerKeyId(_)
            )
        })
        .collect()
}

/// The key of a secret key that signs now.
fn signer<'k>(key: &'k SignedSecretKey, judged: &Judged, now: i64) -> Result<&'k (dyn SigningKey + 'k), Error> {
    if judged.cert.revoked {
        return Err(Error::Refused("signing-key"));
    }
    // A subkey before the main key, the newest first.
    let mut parts: Vec<&Part> = judged.signs.iter().filter(|p| p.is_valid(now)).collect();
    parts.sort_by_key(|p| (p.sub.is_none(), -p.created));
    for part in parts {
        match part.sub.and_then(|at| judged.key.public_subkeys.get(at)) {
            None if part.sub.is_none() => return Ok(&key.primary_key),
            None => {}
            Some(public) => {
                if let Some(sub) = key.secret_subkeys.iter().find(|s| s.key.public_key() == &public.key) {
                    return Ok(&sub.key);
                }
            }
        }
    }
    Err(Error::Refused("signing-key"))
}

// ==== checking signatures ====

/// Finds the key of a signature and asks `check` whether it made it. `recipient` is the own key a message was
/// opened with.
fn found(
    sig: &Signature,
    certs: &dyn Certs,
    now: i64,
    recipient: Option<&Fingerprint>,
    check: impl Fn(&dyn VerifyingKey) -> bool,
) -> Result<Found, Error> {
    // A signature can name thousands of keys: each is looked up once, and no more than a few.
    let named = sig.issuer_fingerprint().into_iter().filter_map(|f| Fingerprint::new(f.as_bytes())).map(|f| f.key_id());
    let mut ids: Vec<KeyId> = Vec::new();
    for id in named.chain(sig.issuer_key_id().into_iter().filter_map(|id| id.as_ref().try_into().ok().map(KeyId))) {
        if ids.len() < ISSUERS && !ids.contains(&id) {
            ids.push(id);
        }
    }
    let mut candidates: Vec<Cert> = Vec::new();
    for cert in ids.iter().flat_map(|id| certs.with_id(*id)) {
        if candidates.iter().all(|known| known.fingerprint != cert.fingerprint) {
            candidates.push(cert);
        }
    }
    let issuer = Issuer { id: ids.first().copied(), fingerprint: sig.issuer_fingerprint().into_iter().find_map(|f| Fingerprint::new(f.as_bytes())) };
    let made = sig.created().map_or(0, secs);
    let answer = |status| Ok(Found { issuer: issuer.clone(), status, made });
    if !is_strong(sig.hash_alg()) {
        return answer(Status::WeakHash);
    }
    if made == 0 || made > now + CLOCK || !is_understood(sig) {
        return answer(Status::Unsupported);
    }
    let mut tried = false;
    for cert in candidates {
        let judged = read_cert(&cert)?;
        for part in judged.signs.iter().filter(|p| ids.contains(&p.id)) {
            let signed = match part.sub {
                None => check(&judged.key.primary_key),
                Some(at) => judged.key.public_subkeys.get(at).is_some_and(|sub| check(&sub.key)),
            };
            tried = true;
            if !signed {
                continue;
            }
            // A signature meant for others that was wrapped again for me says nothing to me.
            let meant: Vec<&pgp::types::Fingerprint> = sig
                .config()
                .into_iter()
                .flat_map(|c| c.hashed_subpackets())
                .filter_map(|p| if let SubpacketData::IntendedRecipientFingerprint(f) = &p.data { Some(f) } else { None })
                .collect();
            if let Some(own) = recipient.filter(|_| !meant.is_empty()) {
                if !meant.iter().any(|f| f.as_bytes() == own.bytes()) {
                    return answer(Status::Bad);
                }
            }
            let ended = end(made, sig.signature_expiration_time()).is_some_and(|at| at <= now);
            let main_valid = judged.cert.created <= made && judged.expires.is_none_or(|at| made < at);
            return answer(match () {
                () if judged.cert.revoked => Status::Revoked(judged.cert),
                () if ended || !main_valid || !part.is_valid(made) => Status::Expired(judged.cert),
                () => Status::Good(judged.cert),
            });
        }
    }
    answer(if tried { Status::Bad } else { Status::UnknownKey })
}

/// Checks one signature packet over `data`. The library sees it only when its look is good.
fn checked(raw: &[u8], look: Look, data: &[u8], certs: &dyn Certs, now: i64, recipient: Option<&Fingerprint>) -> Result<Found, Error> {
    let nobody = |status| Found { issuer: Issuer { id: None, fingerprint: None }, status, made: 0 };
    match look {
        Look::WeakHash => Ok(nobody(Status::WeakHash)),
        Look::Unsupported => Ok(nobody(Status::Unsupported)),
        Look::Passes => match DetachedSignature::from_bytes(Cursor::new(raw)) {
            Ok(sig) => found(&sig.signature, certs, now, recipient, |key| sig.signature.verify(&Checking(key), data).is_ok()),
            Err(_) => Ok(nobody(Status::Bad)),
        },
    }
}

/// The cipher that encrypted data names itself (the newer forms; in the older one the session key does).
fn cipher_of(data: &Edata<'_>) -> Option<SymmetricKeyAlgorithm> {
    let (Edata::SymEncryptedProtectedData { reader } | Edata::GnupgAeadData { reader }) = data else {
        return None;
    };
    match reader.config() {
        ProtectedDataConfig::Seipd(SymEncryptedProtectedDataConfig::V2 { sym_alg, .. }) => Some(*sym_alg),
        ProtectedDataConfig::GnupgAead(config) => Some(config.sym_alg),
        ProtectedDataConfig::Seipd(SymEncryptedProtectedDataConfig::V1) => None,
    }
}

/// A passphrase asks for no more work than the caps allow.
fn cheap(params: &SecretParams, limits: &Limits) -> Result<(), Error> {
    let SecretParams::Encrypted(locked) = params else {
        return Ok(());
    };
    let s2k = match locked.string_to_key_params() {
        S2kParams::Unprotected | S2kParams::LegacyCfb { .. } => return Ok(()),
        S2kParams::Aead { s2k, .. } | S2kParams::Cfb { s2k, .. } | S2kParams::MalleableCfb { s2k, .. } => s2k,
    };
    match s2k {
        StringToKey::Argon2 { t, m_enc, .. } => {
            let kib = 1u64.checked_shl(u32::from(*m_enc)).unwrap_or(u64::MAX);
            cap("passphrase-memory", usize::try_from(kib).unwrap_or(usize::MAX), limits.s2k_memory_kib as usize)?;
            cap("passphrase-passes", usize::from(*t), 16)
        }
        StringToKey::IteratedAndSalted { count, .. } => {
            let bytes = (16u64 + u64::from(count & 15)) << (u32::from(count >> 4) + 6);
            cap("passphrase-work", usize::try_from(bytes).unwrap_or(usize::MAX), usize::try_from(limits.s2k_bytes).unwrap_or(usize::MAX))
        }
        StringToKey::Simple { .. } | StringToKey::Salted { .. } => Ok(()),
        // GnuPG's note that the secret half is somewhere else (a smart card, another computer).
        _ => Err(Error::Refused("secret-not-here")),
    }
}

/// Whether the secret numbers belong to the public ones next to them. A file whose public half was exchanged would
/// give the secret away with the first signature.
fn belongs(params: &SecretParams, public: &PublicParams) -> bool {
    let SecretParams::Plain(plain) = params else {
        return false;
    };
    match (PublicParams::try_from(plain), public) {
        (Ok(PublicParams::ECDH(own)), PublicParams::ECDH(named)) => own.curve_params == named.curve_params,
        (Ok(own), named) => own == *named,
        (Err(_), _) => false,
    }
}

fn is_weak_cipher(cipher: SymmetricKeyAlgorithm) -> bool {
    !matches!(
        cipher,
        SymmetricKeyAlgorithm::AES128
            | SymmetricKeyAlgorithm::AES192
            | SymmetricKeyAlgorithm::AES256
            | SymmetricKeyAlgorithm::Twofish
            | SymmetricKeyAlgorithm::Camellia128
            | SymmetricKeyAlgorithm::Camellia192
            | SymmetricKeyAlgorithm::Camellia256
    )
}

/// The session key of a message, when one of the secret keys opens it.
fn session_key(esk: &[Esk], key: &SignedSecretKey) -> Result<PlainSessionKey, Error> {
    let mut failed = false;
    for sealed in esk {
        let Esk::PublicKeyEncryptedSessionKey(sealed) = sealed else {
            continue;
        };
        let typ = match sealed.version() {
            PkeskVersion::V3 => EskType::V3_4,
            PkeskVersion::V6 => EskType::V6,
            PkeskVersion::Other(_) => continue,
        };
        let open = |sealed: &PublicKeyEncryptedSessionKey, with: &dyn DecryptionKey| {
            sealed.values().and_then(|values| with.decrypt(&Password::empty(), values, typ)).ok().and_then(Result::ok)
        };
        let mut candidates: Vec<&dyn DecryptionKey> = Vec::new();
        for sub in key.secret_subkeys.iter().filter(|s| s.key.algorithm().can_encrypt()) {
            if sealed.match_identity(sub.key.public_key()) {
                candidates.push(&sub.key);
            }
        }
        if key.primary_key.algorithm().can_encrypt() && sealed.match_identity(key.primary_key.public_key()) {
            candidates.push(&key.primary_key);
        }
        let hidden = sealed.id().is_ok_and(pgp::types::KeyId::is_wildcard) || sealed.fingerprint().is_ok_and(|f| f.is_none());
        for with in candidates {
            match open(sealed, with) {
                Some(session) => return Ok(session),
                None => failed |= !hidden,
            }
        }
    }
    Err(if failed { Error::Damaged } else { Error::KeyMissing })
}

impl Engine for Rpgp {
    fn create(&self, new: &NewKey, rng: &mut dyn Rng) -> Result<SecretKey, Error> {
        if address::of_user_id(&new.user_id).is_none() || new.user_id.len() > 512 || new.user_id.chars().any(char::is_control) {
            return Err(Error::Refused("user-id"));
        }
        let source = &mut Source::new(rng);
        let created = time(new.created)?;
        let mut make = |kind: KeyType| {
            let (public, secret) = kind.generate(source)?;
            Ok((PubKeyInner::new(KeyVersion::V4, kind.to_alg(), created, None, public)?, secret))
        };
        // The forms GnuPG 2.4 reads: EdDSA and ECDH on Curve25519 as before RFC 9580.
        let (public, secret) = make(KeyType::Ed25519Legacy).map_err(refused)?;
        let primary = packet::PublicKey::from_inner(public).and_then(|public| packet::SecretKey::new(public, secret)).map_err(refused)?;
        let (public, secret) = make(KeyType::ECDH(ECCCurve::Curve25519Legacy)).map_err(refused)?;
        let sub = packet::PublicSubkey::from_inner(public).and_then(|public| packet::SecretSubkey::new(public, secret)).map_err(refused)?;

        let ends = lasting(new.created, new.expires)?;
        let mut flags = KeyFlags::default();
        flags.set_certify(true);
        flags.set_sign(true);
        let mut says = vec![SubpacketData::KeyFlags(flags), SubpacketData::IsPrimary(true)];
        says.extend(preferences());
        says.extend(ends.clone());
        let id = UserId::from_str(Default::default(), &new.user_id).map_err(refused)?;
        let certified = config(&primary, SignatureType::CertPositive, new.created, says, source)?
            .sign_certification(&primary, primary.public_key(), &Password::empty(), Tag::UserId, &id)
            .map_err(refused)?;
        let mut flags = KeyFlags::default();
        flags.set_encrypt_comms(true);
        flags.set_encrypt_storage(true);
        let says = [SubpacketData::KeyFlags(flags)].into_iter().chain(ends).collect();
        let bound = config(&primary, SignatureType::SubkeyBinding, new.created, says, source)?
            .sign_subkey_binding(&primary, primary.public_key(), &Password::empty(), sub.public_key())
            .map_err(refused)?;
        source.done()?;
        finish(SignedSecretKey::new(
            primary,
            SignedKeyDetails::new(Vec::new(), Vec::new(), vec![SignedUser::new(id, vec![certified])], Vec::new()),
            Vec::new(),
            vec![SignedSecretSubKey::new(sub, vec![bound])],
        ))
    }

    fn public_keys(&self, data: &[u8], limits: &Limits) -> Result<Vec<Cert>, Error> {
        let mut out = Vec::new();
        let mut why = Error::Malformed("no-key");
        for key in packets::keys(data, false, limits)? {
            match SignedPublicKey::from_bytes(Cursor::new(&key[..])).map_err(malformed).and_then(|key| judge(&key)) {
                Ok(judged) => out.push(judged.cert),
                // One key of a file that says nothing good about itself does not take the others along.
                Err(error) => why = error,
            }
        }
        if out.is_empty() {
            Err(why)
        } else {
            Ok(out)
        }
    }

    fn secret_keys(&self, data: &[u8], passphrase: Option<&SecretText>, limits: &Limits) -> Result<Vec<SecretKey>, Error> {
        let password = passphrase.map_or_else(Password::empty, |p| p.with(|text| Password::from(text)));
        packets::keys(data, true, limits)?
            .into_iter()
            .map(|key| {
                let key = zeroize::Zeroizing::new(key);
                let mut key = SignedSecretKey::from_bytes(Cursor::new(&key[..])).map_err(|_| Error::Malformed("no-secret-key"))?;
                cheap(key.primary_key.secret_params(), limits)?;
                if key.primary_key.secret_params().is_encrypted() && passphrase.is_none() {
                    return Err(Error::WrongPassphrase);
                }
                key.primary_key.remove_password(&password).map_err(|_| Error::WrongPassphrase)?;
                for sub in &mut key.secret_subkeys {
                    cheap(sub.key.secret_params(), limits)?;
                    sub.key.remove_password(&password).map_err(|_| Error::WrongPassphrase)?;
                }
                let fits = belongs(key.primary_key.secret_params(), key.primary_key.public_params())
                    && key.secret_subkeys.iter().all(|s| belongs(s.key.secret_params(), s.key.public_params()));
                if !fits {
                    return Err(Error::Refused("secret-does-not-fit"));
                }
                finish(key)
            })
            .collect()
    }

    fn lock(&self, key: &SecretKey, passphrase: &SecretText, rng: &mut dyn Rng) -> Result<Vec<u8>, Error> {
        let source = &mut Source::new(rng);
        let (mut key, _) = read_secret(key)?;
        let password = passphrase.with(|text| Password::from(text));
        let version = key.primary_key.version();
        key.primary_key.set_password_with_s2k(&password, S2kParams::new_default(source, version)).map_err(refused)?;
        for sub in &mut key.secret_subkeys {
            let version = sub.key.version();
            sub.key.set_password_with_s2k(&password, S2kParams::new_default(source, version)).map_err(refused)?;
        }
        source.done()?;
        key.to_bytes().map_err(malformed)
    }

    fn set_expiry(&self, key: &SecretKey, expires: Option<i64>, now: i64, rng: &mut dyn Rng) -> Result<SecretKey, Error> {
        let source = &mut Source::new(rng);
        let (mut key, judged) = read_secret(key)?;
        if judged.cert.revoked {
            return Err(Error::Refused("revoked"));
        }
        let primary = key.primary_key.clone();
        // A signature that is not newer than the one it replaces would not count.
        let last = key
            .details
            .users
            .iter()
            .flat_map(|u| &u.signatures)
            .chain(&key.details.direct_signatures)
            .chain(key.secret_subkeys.iter().flat_map(|s| &s.signatures))
            .filter_map(Signature::created)
            .max()
            .map_or(0, secs);
        let now = now.max(last + 1);
        let created = secs(primary.created_at());
        for sig in &mut key.details.direct_signatures {
            let says = again(sig).into_iter().chain(lasting(created, expires)?).collect();
            *sig = config(&primary, SignatureType::Key, now, says, source)?
                .sign_key(&primary, &Password::empty(), primary.public_key())
                .map_err(refused)?;
        }
        for user in &mut key.details.users {
            let revoked = user.signatures.iter().any(|s| s.typ() == Some(SignatureType::CertRevocation));
            let Some(old) = user.signatures.first().filter(|_| !revoked) else {
                continue;
            };
            let says = again(old).into_iter().chain(lasting(created, expires)?).collect();
            let new = config(&primary, SignatureType::CertPositive, now, says, source)?
                .sign_certification(&primary, primary.public_key(), &Password::empty(), Tag::UserId, &user.id)
                .map_err(refused)?;
            user.signatures = vec![new];
        }
        for sub in &mut key.secret_subkeys {
            let revoked = sub.signatures.iter().any(|s| s.typ() == Some(SignatureType::SubkeyRevocation));
            let Some(old) = sub.signatures.first().filter(|_| !revoked) else {
                continue;
            };
            let says = again(old).into_iter().chain(lasting(secs(sub.key.created_at()), expires)?).collect();
            let new = config(&primary, SignatureType::SubkeyBinding, now, says, source)?
                .sign_subkey_binding(&primary, primary.public_key(), &Password::empty(), sub.key.public_key())
                .map_err(refused)?;
            sub.signatures = vec![new];
        }
        source.done()?;
        finish(key)
    }

    fn revoke(&self, key: &SecretKey, reason: RevocationReason, now: i64, rng: &mut dyn Rng) -> Result<SecretKey, Error> {
        let source = &mut Source::new(rng);
        let (mut key, _) = read_secret(key)?;
        let code = match reason {
            RevocationReason::Unspecified => RevocationCode::NoReason,
            RevocationReason::Superseded => RevocationCode::KeySuperseded,
            RevocationReason::Compromised => RevocationCode::KeyCompromised,
            RevocationReason::Retired => RevocationCode::KeyRetired,
        };
        let says = vec![SubpacketData::RevocationReason(code, Default::default())];
        let sig = config(&key.primary_key, SignatureType::KeyRevocation, now, says, source)?
            .sign_key(&key.primary_key, &Password::empty(), key.primary_key.public_key())
            .map_err(refused)?;
        source.done()?;
        key.details.revocation_signatures.push(sig);
        finish(key)
    }

    fn merge(&self, one: &Cert, other: &Cert, _: &Limits) -> Result<Cert, Error> {
        if one.fingerprint != other.fingerprint {
            return Err(Error::Refused("another-key"));
        }
        Ok(judge(&united(read_cert(one)?.key, read_cert(other)?.key))?.cert)
    }

    fn join(&self, key: &SecretKey, old: Option<&SecretKey>, known: &Cert, _: &Limits) -> Result<SecretKey, Error> {
        if key.cert.fingerprint != known.fingerprint || old.is_some_and(|old| old.cert.fingerprint != known.fingerprint) {
            return Err(Error::Refused("another-key"));
        }
        let (mut joined, _) = read_secret(key)?;
        let known = read_cert(known)?.key;
        match old {
            Some(old) => {
                let (old, _) = read_secret(old)?;
                for sub in old.secret_subkeys {
                    if joined.secret_subkeys.iter().all(|s| s.key.public_key() != sub.key.public_key()) {
                        joined.secret_subkeys.push(sub);
                    }
                }
            }
            // What was there cannot be opened, so nothing of it can be carried over: the copy must have all of it.
            None if known.public_subkeys.iter().any(|sub| joined.secret_subkeys.iter().all(|s| s.key.public_key() != &sub.key)) => {
                return Err(Error::Refused("own-key-incomplete"));
            }
            None => {}
        }
        let mut public = united(joined.to_public_key(), known);
        if let Some(old) = old {
            public = united(public, read_secret(old)?.0.to_public_key());
        }
        finish_as(joined, &public)
    }

    fn only_address(&self, cert: &Cert, wanted: &str, _: &Limits) -> Result<Cert, Error> {
        let judged = read_cert(cert)?;
        let name = judged
            .cert
            .user_ids
            .iter()
            .find(|id| address::of_user_id(id).is_some_and(|own| address::same(&own, wanted)))
            .ok_or(Error::Refused("user-id"))?;
        let mut key = judged.key;
        key.details.users.retain(|user| user.id.as_str() == Some(name));
        Ok(judge(&key)?.cert)
    }

    fn recipients(&self, message: &[u8], limits: &Limits) -> Result<Recipients, Error> {
        Ok(packets::sealed(message, limits)?.recipients)
    }

    fn open(&self, message: &[u8], own: &SecretKey, certs: &dyn Certs, now: i64, limits: &Limits, _: &mut dyn Rng) -> Result<Opened, Error> {
        let data = packets::sealed(message, limits)?.data;
        let largest = data.len().saturating_mul(limits.ratio).max(limits.ratio_free).min(limits.plain);
        let (key, _) = read_secret(own)?;
        let sealed = Message::from_bytes(Cursor::new(data)).map_err(malformed)?;
        let Message::Encrypted { esk, mut edata, .. } = sealed else {
            return Err(Error::Malformed("not-encrypted"));
        };
        let session = session_key(&esk, &key)?;
        if session.sym_algorithm().is_some_and(is_weak_cipher) || cipher_of(&edata).is_some_and(is_weak_cipher) {
            return Err(Error::Refused("weak-cipher"));
        }
        edata.decrypt_with_options(&session, DecryptionOptions::new().enable_gnupg_aead()).map_err(|_| Error::Damaged)?;
        // Read to the end: only then its integrity is checked as a whole. It is not longer than the message.
        let mut clear = zeroize::Zeroizing::new(Vec::new());
        edata.read_to_end(&mut clear).map_err(|_| Error::Damaged)?;
        let inside = packets::inside(clear, largest, limits)?;
        let recipient = Some(&own.cert.fingerprint);
        let signatures =
            inside.signatures.iter().map(|(raw, look)| checked(raw, *look, &inside.text, certs, now, recipient)).collect::<Result<_, _>>()?;
        Ok(Opened { plain: inside.text.into(), signatures })
    }

    fn seal(&self, plain: &[u8], to: &[&Cert], with: Option<&SecretKey>, now: i64, rng: &mut dyn Rng) -> Result<Vec<u8>, Error> {
        if to.is_empty() {
            return Err(Error::KeyMissing);
        }
        let source = &mut Source::new(rng);
        let recipients = to.iter().map(|cert| read_cert(cert)).collect::<Result<Vec<_>, _>>()?;
        let mut keys: Vec<(&packet::PublicKey, Option<&packet::PublicSubkey>)> = Vec::new();
        for judged in &recipients {
            // The newest key for encryption that is valid now.
            let part = judged
                .encrypts
                .iter()
                .filter(|p| !judged.cert.revoked && p.is_valid(now))
                .max_by_key(|p| (p.sub.is_some(), p.created))
                .ok_or(Error::Refused("recipient-key"))?;
            keys.push((&judged.key.primary_key, part.sub.and_then(|at| judged.key.public_subkeys.get(at)).map(|s| &s.key)));
        }
        let secret = with.map(read_secret).transpose()?;
        let signing = secret.as_ref().map(|(key, judged)| signer(key, judged, now)).transpose()?;
        let says = match signing {
            Some(key) => {
                let meant = recipients.iter().map(|r| SubpacketData::IntendedRecipientFingerprint(r.key.primary_key.fingerprint())).collect();
                Some(parts(key, now, meant)?)
            }
            None => None,
        };
        let builder = MessageBuilder::from_bytes("", plain.to_vec());
        // The two kinds of builder have the same functions and no common trait.
        macro_rules! write {
            ($builder:expr) => {{
                let mut builder = $builder;
                if let (Some(key), Some((hashed, unhashed))) = (signing, says) {
                    builder.sign_with_subpackets(key, Password::empty(), key.hash_alg(), SubpacketConfig::UserDefined { hashed, unhashed });
                }
                for (primary, sub) in keys {
                    match sub {
                        Some(sub) => builder.encrypt_to_key(source, sub),
                        None => builder.encrypt_to_key(source, primary),
                    }
                    .map_err(refused)?;
                }
                builder.to_vec(source).map_err(refused)?
            }};
        }
        let out = if recipients.iter().all(|r| r.reads_v2) {
            write!(builder.seipd_v2(source, SymmetricKeyAlgorithm::AES256, AeadAlgorithm::Ocb, ChunkSize::default()))
        } else {
            write!(builder.seipd_v1(source, SymmetricKeyAlgorithm::AES256))
        };
        source.done()?;
        Ok(out)
    }

    fn sign(&self, data: &[u8], key: &SecretKey, now: i64, rng: &mut dyn Rng) -> Result<Detached, Error> {
        let source = &mut Source::new(rng);
        let (key, judged) = read_secret(key)?;
        let key = signer(&key, &judged, now)?;
        let hash = key.hash_alg();
        let micalg = match hash {
            HashAlgorithm::Sha256 => "pgp-sha256",
            HashAlgorithm::Sha384 => "pgp-sha384",
            HashAlgorithm::Sha512 => "pgp-sha512",
            _ => return Err(Error::Refused("hash")),
        };
        let mut config = match key.version() {
            KeyVersion::V4 => SignatureConfig::v4(SignatureType::Binary, key.algorithm(), hash),
            _ => SignatureConfig::v6(source, SignatureType::Binary, key.algorithm(), hash).map_err(refused)?,
        };
        (config.hashed_subpackets, config.unhashed_subpackets) = parts(key, now, Vec::new())?;
        let signature = config.sign(&Boxed(key), &Password::empty(), data).map_err(refused)?;
        source.done()?;
        Ok(Detached { signature: DetachedSignature::new(signature).to_bytes().map_err(malformed)?, micalg })
    }

    fn verify(&self, data: &[u8], signature: &[u8], certs: &dyn Certs, now: i64, limits: &Limits) -> Result<Vec<Found>, Error> {
        packets::signatures(signature, limits)?.into_iter().map(|(raw, look)| checked(raw, look, data, certs, now, None)).collect()
    }
}

// ==== the library wants a type where it could take any key ====

/// Any key that checks, as one type.
#[derive(Debug)]
struct Checking<'k>(&'k dyn VerifyingKey);

/// Any key that signs, as one type.
#[derive(Debug)]
struct Boxed<'k>(&'k (dyn SigningKey + 'k));

macro_rules! same_details {
    ($name:ident) => {
        impl KeyDetails for $name<'_> {
            fn version(&self) -> KeyVersion {
                self.0.version()
            }
            fn legacy_key_id(&self) -> pgp::types::KeyId {
                self.0.legacy_key_id()
            }
            fn fingerprint(&self) -> pgp::types::Fingerprint {
                self.0.fingerprint()
            }
            fn algorithm(&self) -> pgp::crypto::public_key::PublicKeyAlgorithm {
                self.0.algorithm()
            }
            fn created_at(&self) -> Timestamp {
                self.0.created_at()
            }
            fn legacy_v3_expiration_days(&self) -> Option<u16> {
                self.0.legacy_v3_expiration_days()
            }
            fn public_params(&self) -> &PublicParams {
                self.0.public_params()
            }
        }
    };
}
same_details!(Checking);
same_details!(Boxed);

impl VerifyingKey for Checking<'_> {
    fn verify(&self, hash: HashAlgorithm, data: &[u8], sig: &pgp::types::SignatureBytes) -> pgp::errors::Result<()> {
        self.0.verify(hash, data, sig)
    }
}

impl SigningKey for Boxed<'_> {
    fn sign(&self, key_pw: &Password, hash: HashAlgorithm, data: &[u8]) -> pgp::errors::Result<pgp::types::SignatureBytes> {
        self.0.sign(key_pw, hash, data)
    }
    fn hash_alg(&self) -> HashAlgorithm {
        self.0.hash_alg()
    }
}

#[cfg(test)]
#[path = "rpgp_test.rs"]
mod rpgp_test;

#[cfg(test)]
#[path = "gnupg_test.rs"]
mod gnupg_test;

#[cfg(test)]
#[path = "fuzz_test.rs"]
mod fuzz_test;
