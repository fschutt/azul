//! The key that seals the secrets file of a state folder ([`crate::secrets`]), and where it is.
//!
//! A drive's session rotates: every refresh gives a new drive token, and an old one, used again, locks the device out. So the
//! session stays in the state folder's file, where one durable write replaces it, and the file holds it sealed. The key that seals
//! it is made once, never changes, and is an entry of the system's keyring; `secrets.key` in the state folder refers to it
//! ([`azul_storage::key_file`]) and goes wherever the folder goes.
//!
//! The first run with a keyring makes the key and seals nothing. A later run that reads the key from the keyring seals. So nothing
//! is sealed with a key that no other run has seen: a keyring that lost the key when the power went, or that lives in the memory
//! of a debug build, does not cost the session.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::SystemTime,
};

use azul_crypto::{
    aead::{aead_open, aead_seal, AeadAlg, KEY_BYTES},
    header::{Header, Kind, HEADER_BYTES},
    limits::Limits,
    registry::{self, SUITE_ROOT_1024},
    rng::{OsRng, Rng},
    vectors::{decode_hex, encode_hex},
    KeyId,
};
use azul_storage::{
    key_file::{self, KeyName, Kept, Peek},
    keyring::{KeyringStore, Protection},
    secret::SecretText,
};
use base64::Engine as _;
use zeroize::Zeroizing;

use crate::error::{fail, CloudError, CloudResult};

/// The name of the reference in the state folder.
pub const KEY_FILE: &str = "secrets.key";
/// The first line of the key's text.
const HEADER: &str = "azcloud-secrets-key 1";
/// The layout of a sealed entry.
const FORMAT: u8 = 1;
/// The longest sealed entry that is opened, as text.
const MAX_SEALED_BYTES: usize = 64 << 10;

type Key = Zeroizing<[u8; KEY_BYTES]>;

/// The key of one state folder, read once.
pub struct Sealing {
    keyring: Arc<dyn KeyringStore>,
    path: PathBuf,
    /// When this run began to use the folder.
    since: SystemTime,
    read: Mutex<Option<Arc<Key>>>,
}

fn key_id(key: &[u8; KEY_BYTES]) -> KeyId {
    let mut named = Zeroizing::new(b"azcloud secrets file 1".to_vec());
    named.extend_from_slice(key);
    KeyId::of_bundle(SUITE_ROOT_1024, &named)
}

fn key_of(text: &str) -> Option<Key> {
    let hex = text.strip_prefix(HEADER)?.trim().strip_prefix("key=")?;
    let bytes = Zeroizing::new(decode_hex(hex)?);
    Some(Zeroizing::new(bytes.as_slice().try_into().ok()?))
}

fn name_of(text: &str) -> Result<KeyName, String> {
    let key = key_of(text).ok_or("this is no key of a secrets file")?;
    let id = key_id(&key).to_hex();
    Ok(KeyName { item: format!("azcloud/secrets-file/{id}"), id })
}

fn cipher() -> CloudResult<AeadAlg> {
    registry::suite(SUITE_ROOT_1024)
        .and_then(|suite| AeadAlg::from_id(suite.aead))
        .map_err(|_| CloudError::failed("this build has no cipher for the secrets file"))
}

/// What an entry is bound to: its name, so that no sealed entry opens under another one.
fn bound(header: &[u8], name: &str) -> Vec<u8> {
    [header, b"azcloud secrets entry\0", name.as_bytes()].concat()
}

impl Sealing {
    /// The key of the state folder `root`, whose entry is in `keyring`. Nothing is asked here.
    #[must_use]
    pub fn new(keyring: Arc<dyn KeyringStore>, root: &std::path::Path) -> Sealing {
        Sealing {
            keyring,
            path: root.join(KEY_FILE),
            since: SystemTime::now(),
            read: Mutex::new(None),
        }
    }

    /// The key, from the keyring the first time.
    fn key(&self) -> CloudResult<Arc<Key>> {
        let mut read = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(key) = read.as_ref() {
            return Ok(key.clone());
        }
        let loaded = key_file::load(self.keyring.as_ref(), &self.path, &name_of).map_err(|e| CloudError::failed(e.to_string()))?;
        let Some(loaded) = loaded else { fail!("{} is missing: it names the key of the secrets file", self.path.display()) };
        let key = key_of(loaded.text.expose()).ok_or_else(|| CloudError::failed("the key of the secrets file is damaged"))?;
        let key = Arc::new(key);
        *read = Some(key.clone());
        Ok(key)
    }

    /// The key to seal with, or `None` while the file has to stay as it is: there is no keyring that keeps the key, or the
    /// key was made in this run. The first call makes the key.
    fn key_for_sealing(&self) -> Option<Arc<Key>> {
        if self.keyring.protection() != Protection::Os {
            return None;
        }
        match key_file::peek(&self.path) {
            Ok(Some(Peek::Reference(_))) => {
                let made = std::fs::metadata(&self.path).and_then(|meta| meta.modified()).ok()?;
                // a file's time is a little behind the clock, and a power cut takes back what was written last
                let by_an_earlier_run = made.checked_add(key_file::CONFIRM_AFTER).is_some_and(|sure| sure <= self.since);
                by_an_earlier_run.then(|| self.key().ok()).flatten()
            }
            Ok(None) => {
                self.make();
                None
            }
            // a key in the clear beside the file would seal nothing
            Ok(Some(Peek::Key)) | Err(_) => None,
        }
    }

    /// Makes the key, for the runs after this one. A keyring that does not answer or does not take it leaves no trace.
    fn make(&self) {
        // asked first, so that a computer without a keyring gets no key file
        if self.keyring.get("azcloud/secrets-file").is_err() {
            return;
        }
        let mut key: Key = Zeroizing::new([0u8; KEY_BYTES]);
        if OsRng.fill(key.as_mut_slice()).is_err() {
            return;
        }
        let text = SecretText::new(format!("{HEADER}\nkey={}\n", encode_hex(key.as_slice())));
        if let Ok(Kept::File(_)) = key_file::create(self.keyring.as_ref(), &self.path, &text, &name_of) {
            // the keyring went away between the two calls: the key has sealed nothing, so nothing is lost with it
            let _ = std::fs::remove_file(&self.path);
        }
    }

    /// `secret` of the entry `name`, sealed; `None` while it has to be kept as it is ([`Sealing`]).
    pub(crate) fn seal(&self, name: &str, secret: &str) -> CloudResult<Option<String>> {
        let Some(key) = self.key_for_sealing() else { return Ok(None) };
        let header = Header::new(Kind::KeyRecord, FORMAT, SUITE_ROOT_1024, key_id(&key)).to_bytes();
        let body = aead_seal(cipher()?, key.as_slice(), &bound(&header, name), secret.as_bytes(), &Limits::default(), &mut OsRng)
            .map_err(|_| CloudError::failed(format!("{name} could not be sealed")))?;
        let text = base64::engine::general_purpose::STANDARD.encode([&header[..], &body[..]].concat());
        // what cannot be opened again is not written
        if self.open(name, &text)?.as_str() != secret {
            fail!("{name} could not be sealed");
        }
        Ok(Some(text))
    }

    /// The secret of the entry `name` from its sealed form.
    pub(crate) fn open(&self, name: &str, sealed: &str) -> CloudResult<Zeroizing<String>> {
        let damaged = || CloudError::failed(format!("{name} in the secrets file does not open with the key of this folder"));
        if sealed.len() > MAX_SEALED_BYTES {
            return Err(damaged());
        }
        let bytes = base64::engine::general_purpose::STANDARD.decode(sealed).map_err(|_| damaged())?;
        let header = Header::from_bytes(&bytes).map_err(|_| damaged())?;
        header.accepted(Kind::KeyRecord, FORMAT, &[SUITE_ROOT_1024]).map_err(|_| damaged())?;
        let key = self.key()?;
        if header.key_id != key_id(&key) {
            return Err(damaged());
        }
        let (header, body) = bytes.split_at(HEADER_BYTES);
        let opened = aead_open(cipher()?, key.as_slice(), &bound(header, name), body, &Limits::default()).map_err(|_| damaged())?;
        String::from_utf8(opened.to_vec()).map(Zeroizing::new).map_err(|_| damaged())
    }
}

#[cfg(test)]
#[path = "sealing_test.rs"]
mod tests;
