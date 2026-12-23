//! Publishing the signed settings of the runners: the file in the folder of the drive, and the key
//! that signs it.
//!
//! The signing key of the workspace is made once and lives in the key store only. The files that
//! are written hold the signed document (names, never values) and the public half of the key, so
//! that a runner can check the signature. Nothing secret is written to a file.
//!
//! The key is kept in the key store as text: the number of the suite, a colon and the seeds in
//! base64. The suite is the one the policy writes first ([`sig::default_suite`]); a stronger suite
//! later gets a second key and a second signature next to the first, and the first stays.

use std::{
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

use azul_crypto::{
    hash::sha384,
    ids::{AlgId, SuiteId},
    policy::Policy,
    rng::{OsRng, Rng},
    sig::{self, SigningKeys, VerifyKey, VerifyKeys},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

use crate::{
    admin_model::Workspace,
    key_store::KeyStore,
    record::{Header, Kind},
    runner_settings::{doc_bytes, settings_doc, sign_settings},
    runners::PublishedMark,
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The name of the signing key in the key store.
pub const SIGNING_KEY_NAME: &str = "azlin-workspace-runner-settings-signing";

/// The signed settings, in the folder of the drive.
pub const SIGNED_FILE: &str = "runner-settings.json";

/// The public key a runner checks the signature with, next to the signed file.
pub const KEY_FILE: &str = "runner-settings.key.json";

/// The layout version of the public key file.
pub const KEY_FILE_FMT: u8 = 1;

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

    /// The keys a runner checks with.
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

/// What a publish wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Published {
    /// The signed settings file.
    pub file: PathBuf,
    /// The revision the document carries.
    pub rev: u64,
    /// How many runners the document lists.
    pub runners: usize,
    /// The id of the public key bundle that signed it.
    pub key_id: String,
    /// The key was made by this publish (the first one of the workspace).
    pub made_key: bool,
    /// What to remember of this publish.
    pub mark: PublishedMark,
}

/// Where the published settings stand against the workspace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PublishState {
    /// Nothing was published yet.
    Never,
    /// The folder has what the workspace says now (revision).
    Current(u64),
    /// The workspace changed since the revision that was published.
    Changed(u64),
}

fn key_failed(why: &str) -> Words {
    Words::new("azworkspace-runners-sign-failed").arg("why", why)
}

/// The short digest of the document of `ws` as it stands now.
#[must_use]
pub fn digest_of(ws: &Workspace) -> String {
    sha384(&doc_bytes(&settings_doc(ws)))[..16].iter().map(|b| format!("{b:02x}")).collect()
}

/// Where the published settings stand: never, current, or changed since.
#[must_use]
pub fn state_of(ws: &Workspace) -> PublishState {
    match &ws.runners.published {
        None => PublishState::Never,
        Some(mark) if mark.digest == digest_of(ws) => PublishState::Current(mark.rev),
        Some(mark) => PublishState::Changed(mark.rev),
    }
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

/// Writes `bytes` to `path` through a file of the same folder, so that a runner never reads half a file.
pub(crate) fn write_whole(path: &Path, bytes: &[u8]) -> Outcome<()> {
    let folder = path.parent().unwrap_or(Path::new("."));
    let failed = |why: &std::io::Error| Words::new("azworkspace-runners-publish-failed").arg("folder", folder.display()).arg("why", why.kind().to_string());
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let temporary = folder.join(format!("{name}.tmp"));
    fs::write(&temporary, bytes).map_err(|e| failed(&e))?;
    fs::rename(&temporary, path).map_err(|e| failed(&e))
}

/// Signs the settings of `ws` and writes the signed file and the public key into `folder`.
///
/// # Errors
///
/// `azworkspace-runners-publish-folder-missing` when `folder` is no folder (nothing is made then,
/// not even the key); the refusals of [`signing_keys`] and of [`sign_settings`]; and
/// `azworkspace-runners-publish-failed` when a file cannot be written.
pub fn publish(ws: &Workspace, folder: &Path, store: &dyn KeyStore, policy: &Policy, rng: &mut dyn Rng) -> Outcome<Published> {
    if !folder.is_dir() {
        return Err(Words::new("azworkspace-runners-publish-folder-missing").arg("folder", folder.display()));
    }
    let (keys, made_key) = signing_keys(store, rng)?;
    let signed = sign_settings(ws, policy, &keys, rng)?;
    let public = PublicKeyFile::of(&keys.verify_keys());
    let doc = settings_doc(ws);
    let encode = |bytes: Result<Vec<u8>, serde_json::Error>| bytes.map_err(|_| Words::new("azworkspace-runners-settings-bad"));
    // the key goes first: a runner that finds the signed file can already check it
    write_whole(&folder.join(KEY_FILE), &encode(serde_json::to_vec_pretty(&public))?)?;
    let file = folder.join(SIGNED_FILE);
    write_whole(&file, &encode(serde_json::to_vec_pretty(&signed))?)?;
    Ok(Published { file, rev: doc.rev, runners: doc.runners.len(), key_id: public.key_id.clone(), made_key, mark: PublishedMark { rev: doc.rev, digest: digest_of(ws) } })
}

/// [`publish`] under the default policy and with the random source of the system: what the window calls.
///
/// # Errors
///
/// As [`publish`].
pub fn publish_now(ws: &Workspace, folder: &Path, store: &dyn KeyStore) -> Outcome<Published> {
    publish(ws, folder, store, &Policy::default(), &mut OsRng)
}

#[cfg(test)]
#[path = "runner_publish_test.rs"]
mod runner_publish_test;
