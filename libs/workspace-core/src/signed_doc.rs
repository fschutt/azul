//! A document that the signing key of the workspace signs, as a file: the shape, the signature and the key. The settings of the groups
//! (`groups_settings`) are one, the account of the login (`account`) keeps its key in the same text.
//!
//! The signature is made and checked by `azlin-crypto`, by role: this module takes a domain, the policy and the keys from its caller. The
//! suite is the one of the keys; the policy decides which suites are written and accepted. An unknown suite is a refusal with its number,
//! never skipped.
//!
//! The file is a [`SignedSettings`]: a plain header (kind `File`, no secret in it), the document as base64 (so that the signed bytes are
//! exactly the bytes in the file), and the signature sets, each in the binary form of `azlin-crypto`. A stronger set later goes beside the
//! first.
//!
//! The signing key of the workspace is made once and lives in the key store only, as text: the number of the suite, a colon and the seeds
//! in base64. What is written to a file is the signed document and the public half of the key.

use std::{fmt::Write as _, fs, path::Path};

use azul_crypto::{
    ids::{AlgId, SuiteId},
    policy::Policy,
    rng::Rng,
    sig::{self, KeyDirectory, Reason, SigSet, SigningKeys, Verdict, VerifyKey, VerifyKeys},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

use crate::{
    key_store::KeyStore,
    record::{Header, Kind},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The most bytes of a document that is read: 1 MiB. A workspace at its caps stays far below.
pub const MAX_SETTINGS_BYTES: usize = 1024 * 1024;

/// The name of the signing key in the key store.
pub const SIGNING_KEY_NAME: &str = "azlin-workspace-runner-settings-signing";

/// The public key that a signature is checked with, next to the signed file.
pub const KEY_FILE: &str = "runner-settings.key.json";

/// The layout version of the public key file.
pub const KEY_FILE_FMT: u8 = 1;

/// A signed document as a file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedSettings {
    /// The header every record starts with.
    pub header: Header,
    /// The document, in base64.
    pub document: String,
    /// The signature sets over the document, each in base64.
    pub signatures: Vec<String>,
}

/// The public half of the signing key as it is written to the folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicKeyFile {
    /// The header every record starts with.
    pub header: Header,
    /// The suite of the key.
    pub suite: u16,
    /// The id of the bundle of public keys, in hexadecimal.
    pub key_id: String,
    /// One public key per component of the suite, in the suite's order.
    pub parts: Vec<PublicPart>,
}

/// One public key of one component.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicPart {
    pub alg: u16,
    pub ver: u16,
    /// The public key, in base64.
    pub public: String,
}

impl PublicKeyFile {
    /// The file for a key.
    #[must_use]
    pub fn of(keys: &VerifyKeys) -> PublicKeyFile {
        PublicKeyFile {
            header: Header::plain(Kind::File, KEY_FILE_FMT),
            suite: keys.suite.0,
            key_id: keys.bundle_id().to_hex(),
            parts: keys.parts.iter().map(|part| PublicPart { alg: part.alg.0, ver: part.ver, public: STANDARD.encode(&part.public) }).collect(),
        }
    }

    /// The keys a signature is checked with.
    ///
    /// # Errors
    ///
    /// `azworkspace-runners-settings-bad` when the file is not one of this layout, its keys are not base64, or its id is not the one of
    /// its keys: whoever writes a file can write any id into it.
    pub fn keys(&self) -> Outcome<VerifyKeys> {
        let bad = || Words::new("azworkspace-runners-settings-bad");
        if self.header.kind()? != Kind::File || self.header.fmt_ver == 0 || self.header.fmt_ver > KEY_FILE_FMT {
            return Err(bad());
        }
        let parts = self
            .parts
            .iter()
            .map(|part| STANDARD.decode(&part.public).map(|public| VerifyKey { alg: AlgId(part.alg), ver: part.ver, public }).map_err(|_| bad()))
            .collect::<Outcome<Vec<VerifyKey>>>()?;
        let keys = VerifyKeys { suite: SuiteId(self.suite), parts };
        if keys.bundle_id().to_hex() != self.key_id {
            return Err(bad());
        }
        Ok(keys)
    }
}

fn crypto_words(error: &azul_crypto::CryptoError) -> Words {
    Words::new("azworkspace-runners-sign-failed").arg("why", error.code())
}

/// Signs `bytes` under `domain` and returns the file: the bytes as base64 and the signature set.
/// The one place that makes a [`SignedSettings`].
///
/// # Errors
///
/// The document is over its cap (`azworkspace-runners-settings-too-big`), the policy refuses to
/// write under the suite of the keys, or the random source failed (`azworkspace-runners-sign-failed`).
pub(crate) fn sign_document(bytes: &[u8], fmt_ver: u8, domain: &str, policy: &Policy, keys: &SigningKeys, rng: &mut dyn Rng) -> Outcome<SignedSettings> {
    if bytes.len() > MAX_SETTINGS_BYTES {
        return Err(Words::new("azworkspace-runners-settings-too-big").arg("max", MAX_SETTINGS_BYTES));
    }
    let set = sig::sign(policy, keys, domain, bytes, rng).map_err(|e| crypto_words(&e))?;
    Ok(SignedSettings { header: Header::plain(Kind::File, fmt_ver), document: STANDARD.encode(bytes), signatures: vec![STANDARD.encode(set.to_bytes())] })
}

fn reason_code(reason: Reason) -> &'static str {
    match reason {
        Reason::NoSignature => "no-signature",
        Reason::UnknownSuite => "unknown-suite",
        Reason::NotAccepted => "not-accepted",
        Reason::MissingComponent => "missing-component",
        Reason::NoVerifier => "no-verifier",
        Reason::TooLarge => "too-large",
        Reason::UnknownKey => "unknown-key",
        Reason::BadSignature => "bad-signature",
    }
}

/// The bytes of a signed file whose signature set verifies under `domain`, and only those. The one
/// place that reads a [`SignedSettings`]: the signature is checked before the document is parsed.
///
/// # Errors
///
/// The file is not what it says (`azworkspace-runners-settings-bad`), too big
/// (`-settings-too-big`), or no signature set verifies (`-settings-unverified`, with the reason).
pub(crate) fn open_document(signed: &SignedSettings, domain: &str, policy: &Policy, directory: &dyn KeyDirectory) -> Outcome<Vec<u8>> {
    let bad = || Words::new("azworkspace-runners-settings-bad");
    if signed.header.kind()? != Kind::File {
        return Err(bad());
    }
    if signed.document.len() / 4 * 3 > MAX_SETTINGS_BYTES + 3 {
        return Err(Words::new("azworkspace-runners-settings-too-big").arg("max", MAX_SETTINGS_BYTES));
    }
    let bytes = STANDARD.decode(&signed.document).map_err(|_| bad())?;
    let mut sets = Vec::new();
    for text in &signed.signatures {
        let raw = STANDARD.decode(text).map_err(|_| bad())?;
        sets.push(SigSet::from_bytes(&raw, &policy.limits).map_err(|_| bad())?);
    }
    match sig::verify_any(policy, directory, domain, &bytes, &sets) {
        Verdict::Verified(_) => Ok(bytes),
        Verdict::Unverified(failure) => Err(Words::new("azworkspace-runners-settings-unverified").arg("why", reason_code(failure.reason))),
    }
}

pub(crate) fn key_failed(why: &str) -> Words {
    Words::new("azworkspace-runners-sign-failed").arg("why", why)
}

/// The key as the text the key store keeps: suite, colon, seeds in base64. No other copy is made.
/// The account key of the login (`account`) is kept in the same text.
pub(crate) fn keys_text(keys: &SigningKeys) -> Secret {
    let seeds = keys.to_bytes();
    let mut text = String::with_capacity(8 + seeds.len() * 4 / 3);
    let _ = write!(text, "{}:", keys.suite().0);
    STANDARD.encode_string(seeds.as_slice(), &mut text);
    Secret::from_string(text)
}

/// The key of that text.
///
/// # Errors
///
/// `azworkspace-runners-sign-failed` for a text that is no key.
pub fn keys_of_text(text: &Secret) -> Outcome<SigningKeys> {
    let (suite, seeds) = text.expose().split_once(':').ok_or_else(|| key_failed("key-bad"))?;
    let suite: u16 = suite.parse().map_err(|_| key_failed("key-bad"))?;
    let seeds = zeroize::Zeroizing::new(STANDARD.decode(seeds).map_err(|_| key_failed("key-bad"))?);
    SigningKeys::from_bytes(SuiteId(suite), &seeds).map_err(|e| key_failed(e.code()))
}

/// The signing key of the workspace when the key store has one, and `None` when it has not (no key
/// is made).
///
/// # Errors
///
/// `azworkspace-key-store-failed` when the store cannot be asked; `azworkspace-runners-sign-failed`
/// with the reason `key-bad` when what the store holds under the name is not a key.
pub fn stored_signing_keys(store: &dyn KeyStore) -> Outcome<Option<SigningKeys>> {
    store.get(SIGNING_KEY_NAME)?.map(|found| keys_of_text(&found)).transpose()
}

/// The signing key of the workspace: the one in the key store, or, the first time, a new one that
/// is put there. The second value is true when the key was made now.
///
/// # Errors
///
/// `azworkspace-key-store-failed` when the store refuses; `azworkspace-runners-sign-failed` with
/// the reason `key-bad` when what the store holds under the name is not a key, or with the code of
/// the crypto error when no key can be made.
pub fn signing_keys(store: &dyn KeyStore, rng: &mut dyn Rng) -> Outcome<(SigningKeys, bool)> {
    if let Some(keys) = stored_signing_keys(store)? {
        return Ok((keys, false));
    }
    let (_public, keys) = sig::sig_keygen(sig::default_suite(false), rng).map_err(|e| key_failed(e.code()))?;
    store.put(SIGNING_KEY_NAME, &keys_text(&keys))?;
    Ok((keys, true))
}

/// Writes `bytes` to `path` through a file of the same folder, so that nobody reads half a file.
pub(crate) fn write_whole(path: &Path, bytes: &[u8]) -> Outcome<()> {
    let folder = path.parent().unwrap_or(Path::new("."));
    let failed = |why: &std::io::Error| Words::new("azworkspace-runners-publish-failed").arg("folder", folder.display()).arg("why", why.kind().to_string());
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let temporary = folder.join(format!("{name}.tmp"));
    fs::write(&temporary, bytes).map_err(|e| failed(&e))?;
    fs::rename(&temporary, path).map_err(|e| failed(&e))
}

#[cfg(test)]
#[path = "signed_doc_test.rs"]
mod signed_doc_test;
