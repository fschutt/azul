//! The own keys: the public half in a list, the secret half sealed in a file of its own whose key is in
//! the system keyring.
//!
//! A keyring entry is too small for a key on some systems (Windows takes 2560 bytes, an RSA key with its
//! signatures is larger), so there is one way for all of them: 32 random bytes in the keyring, and a
//! file `<FINGERPRINT>.key` with the secret key sealed under them. The file alone opens nothing, and
//! nothing is ever written in the clear. Without a keyring no key is made or imported.
//!
//! ```text
//! own.json              the list: address, fingerprint, public key. No secret; reading it asks nobody.
//! <FINGERPRINT>.key     AZX header (key record), then nonce, ciphertext, tag
//! ```
//!
//! The order of the steps: the keyring entry first, read back and compared, then the file, then the
//! list. A stop in between leaves an entry nobody needs and never a key that cannot be opened.

use azul_crypto::{
    aead::{aead_open, aead_seal, AeadAlg, KEY_BYTES},
    ct::ct_eq,
    header::{Header, Kind, HEADER_BYTES},
    ids::KeyId as RecordId,
    limits::Limits as CryptoLimits,
    registry::SUITE_STRONG_1024,
    Rng,
};
use azul_storage::keyring::KeyringStore;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    address,
    engine::{Cert, Engine, Fingerprint, KeyId, SecretKey, Validity},
    error::{cap, Error},
    limits::Limits,
    read::OwnKeys,
    secret::SecretBytes,
};

/// The folder of the key files. A write replaces the file in one step and is on the disk when it returns.
pub trait KeyFiles {
    /// The file; `None` when there is none.
    ///
    /// # Errors
    ///
    /// When it cannot be read.
    fn read(&self, name: &str) -> std::io::Result<Option<Vec<u8>>>;
    /// Writes the file.
    ///
    /// # Errors
    ///
    /// When it cannot be written.
    fn write(&self, name: &str, bytes: &[u8]) -> std::io::Result<()>;
    /// Removes the file; one that is not there is no error.
    ///
    /// # Errors
    ///
    /// When it cannot be removed.
    fn remove(&self, name: &str) -> std::io::Result<()>;
}

/// An own key as the list has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnKey {
    pub cert: Cert,
    /// The address it is used for, normalised.
    pub address: String,
    /// Whether the person made a recovery file of it.
    pub saved: bool,
}

/// The own keys of one account.
pub struct Custody<'a> {
    pub files: &'a dyn KeyFiles,
    pub ring: &'a dyn KeyringStore,
    pub engine: &'a dyn Engine,
    /// What the names of the keyring entries start with: `azmail/<account>`.
    pub scope: String,
    pub limits: &'a Limits,
}

const LIST: &str = "own.json";
const FORMAT: &str = "azmail.own-keys";
const VERSION: u64 = 1;
/// The layout of a key file.
const RECORD_VERSION: u8 = 1;
/// The most own keys of an account.
const OWN_MAX: usize = 64;

#[derive(Serialize, Deserialize)]
struct ListFile {
    format: String,
    version: u64,
    keys: Vec<ListedKey>,
}

#[derive(Serialize, Deserialize)]
struct ListedKey {
    address: String,
    fingerprint: String,
    #[serde(default)]
    saved: bool,
    key: String,
}

/// What the seal of a key file is bound to besides its key.
fn bound(header: &[u8], fingerprint: &Fingerprint) -> Vec<u8> {
    [header, b"azmail own OpenPGP key v1", fingerprint.bytes()].concat()
}

fn file_name(fingerprint: &Fingerprint) -> String {
    format!("{}.key", fingerprint.hex())
}

/// The own keys, the one in use for an address first. Asks the keyring nothing.
///
/// # Errors
///
/// `Malformed` for a list that does not read, `Refused` for one of a newer AzMail, `Io`.
pub fn own_keys(files: &dyn KeyFiles, engine: &dyn Engine, limits: &Limits) -> Result<Vec<OwnKey>, Error> {
    let Some(bytes) = files.read(LIST)? else {
        return Ok(Vec::new());
    };
    cap("own-keys", bytes.len(), limits.key_file)?;
    let file: ListFile = serde_json::from_slice(&bytes).map_err(|_| Error::Malformed("own-keys"))?;
    if file.format != FORMAT {
        return Err(Error::Malformed("own-keys"));
    }
    if file.version > VERSION {
        return Err(Error::Refused("own-keys-version"));
    }
    cap("own-keys", file.keys.len(), OWN_MAX)?;
    file.keys
        .into_iter()
        .map(|listed| {
            const BAD: Error = Error::Malformed("own-keys");
            let data = STANDARD.decode(&listed.key).map_err(|_| BAD)?;
            let cert = engine.public_keys(&data, limits)?.into_iter().next().ok_or(BAD)?;
            if Fingerprint::parse(&listed.fingerprint).as_ref() != Some(&cert.fingerprint) {
                return Err(BAD);
            }
            Ok(OwnKey { cert, address: listed.address, saved: listed.saved })
        })
        .collect()
}

impl Custody<'_> {
    fn entry(&self, fingerprint: &Fingerprint) -> String {
        format!("{}/pgp/{}", self.scope, fingerprint.hex())
    }

    /// The own keys ([`own_keys`]).
    ///
    /// # Errors
    ///
    /// As [`own_keys`].
    pub fn list(&self) -> Result<Vec<OwnKey>, Error> {
        own_keys(self.files, self.engine, self.limits)
    }

    fn write_list(&self, keys: &[OwnKey]) -> Result<(), Error> {
        cap("own-keys", keys.len(), OWN_MAX)?;
        let file = ListFile {
            format: FORMAT.to_string(),
            version: VERSION,
            keys: keys
                .iter()
                .map(|k| ListedKey {
                    address: k.address.clone(),
                    fingerprint: k.cert.fingerprint.hex(),
                    saved: k.saved,
                    key: STANDARD.encode(&k.cert.data),
                })
                .collect(),
        };
        let json = serde_json::to_vec_pretty(&file).map_err(|_| Error::Malformed("own-keys"))?;
        self.files.write(LIST, &json)?;
        Ok(())
    }

    /// The key that signs for an address and opens what is kept: the first one in the list that is valid.
    ///
    /// # Errors
    ///
    /// As [`Custody::list`].
    pub fn in_use(&self, wanted: &str, now: i64) -> Result<Option<OwnKey>, Error> {
        let mut keys = self.list()?;
        keys.retain(|k| {
            address::same(&k.address, wanted) && k.cert.for_encryption(now) == Validity::Valid && k.cert.for_signing(now) == Validity::Valid
        });
        Ok(keys.into_iter().next())
    }

    /// Keeps a key for `address` and puts it in use. A key that is there already gets what this copy says besides.
    ///
    /// # Errors
    ///
    /// `Refused` for a key without the address, `Keyring` when the keyring does not keep the entry, `Io`,
    /// `Rng`. Nothing is in the list then.
    pub fn keep(&self, key: &SecretKey, wanted: &str, rng: &mut dyn Rng) -> Result<(), Error> {
        let wanted = address::normal(wanted).filter(|a| key.cert.has_address(a)).ok_or(Error::Refused("user-id"))?;
        cap("own-key", key.secret.len(), self.limits.cert)?;
        let mut keys = self.list()?;
        let known = keys.iter().find(|k| k.cert.fingerprint == key.cert.fingerprint);
        let saved = known.is_some_and(|k| k.saved);
        // Another copy of the key (an older recovery file, an export of another program) adds to the one that is
        // there: it takes no subkey away and no revocation back.
        let joined = match known {
            None => None,
            Some(known) => {
                let old = match self.open(&key.cert.fingerprint) {
                    Ok(old) => Some(old),
                    // It is gone for good, so the copy must have all of it (`join` asks for that).
                    Err(Error::KeyMissing | Error::Damaged) => None,
                    // The keyring did not answer, the disk did not, or a newer AzMail wrote it: it may open another time
                    // and stays as it is.
                    Err(why) => return Err(why),
                };
                Some(self.engine.join(key, old.as_ref(), &known.cert, self.limits)?)
            }
        };
        let key = joined.as_ref().unwrap_or(key);
        self.write_secret(key, rng)?;
        keys.retain(|k| k.cert.fingerprint != key.cert.fingerprint);
        keys.insert(0, OwnKey { cert: key.cert.clone(), address: wanted, saved });
        self.write_list(&keys)
    }

    fn write_secret(&self, key: &SecretKey, rng: &mut dyn Rng) -> Result<(), Error> {
        let fingerprint = &key.cert.fingerprint;
        let entry = self.entry(fingerprint);
        let _held = self.ring.hold(&entry)?;
        let wrap = match self.wrap(fingerprint)? {
            Some(wrap) => wrap,
            None => {
                let mut fresh = Zeroizing::new([0u8; KEY_BYTES]);
                rng.fill(&mut *fresh)?;
                self.ring.set(&entry, &Zeroizing::new(STANDARD.encode(&*fresh)))?;
                match self.wrap(fingerprint)? {
                    Some(back) if ct_eq(&*back, &*fresh) => back,
                    _ => return Err(Error::Refused("keyring-lost-the-entry")),
                }
            }
        };
        let header =
            Header { kind: Kind::KeyRecord, fmt_ver: RECORD_VERSION, suite: SUITE_STRONG_1024, key_id: record_id(fingerprint), flags: 0 }.to_bytes();
        let sealed = aead_seal(AeadAlg::XChaCha20Poly1305, &*wrap, &bound(&header, fingerprint), key.secret.expose(), &CryptoLimits::default(), rng)?;
        self.files.write(&file_name(fingerprint), &[&header[..], &sealed].concat())?;
        Ok(())
    }

    /// The 32 bytes of the keyring for a key.
    fn wrap(&self, fingerprint: &Fingerprint) -> Result<Option<Zeroizing<[u8; KEY_BYTES]>>, Error> {
        let Some(text) = self.ring.get(&self.entry(fingerprint))?.map(Zeroizing::new) else {
            return Ok(None);
        };
        let bytes = Zeroizing::new(STANDARD.decode(text.trim()).map_err(|_| Error::Malformed("keyring-entry"))?);
        let bytes: [u8; KEY_BYTES] = bytes.as_slice().try_into().map_err(|_| Error::Malformed("keyring-entry"))?;
        Ok(Some(Zeroizing::new(bytes)))
    }

    /// Opens a secret key. This is what asks the keyring.
    ///
    /// # Errors
    ///
    /// `KeyMissing` when its file or its keyring entry is not there, `Damaged` when the file was altered,
    /// `Keyring`.
    pub fn open(&self, fingerprint: &Fingerprint) -> Result<SecretKey, Error> {
        let bytes = self.files.read(&file_name(fingerprint))?.ok_or(Error::KeyMissing)?;
        cap("own-key", bytes.len(), self.limits.cert + 1024)?;
        let (header_bytes, sealed) = bytes.split_at_checked(HEADER_BYTES).ok_or(Error::Damaged)?;
        let header = Header::from_bytes(header_bytes).map_err(|_| Error::Damaged)?;
        header.accepted(Kind::KeyRecord, RECORD_VERSION, &[SUITE_STRONG_1024]).map_err(|_| Error::Refused("own-key-version"))?;
        let wrap = self.wrap(fingerprint)?.ok_or(Error::KeyMissing)?;
        let secret: SecretBytes =
            aead_open(AeadAlg::XChaCha20Poly1305, &*wrap, &bound(header_bytes, fingerprint), sealed, &CryptoLimits::default())?.into();
        let keys = self.engine.secret_keys(secret.expose(), None, self.limits)?;
        keys.into_iter().find(|key| key.cert.fingerprint == *fingerprint).ok_or(Error::Damaged)
    }

    /// Writes down that the person has a recovery file of the key.
    ///
    /// # Errors
    ///
    /// As [`Custody::list`], `Io`.
    pub fn mark_saved(&self, fingerprint: &Fingerprint) -> Result<(), Error> {
        let mut keys = self.list()?;
        for key in keys.iter_mut().filter(|k| k.cert.fingerprint == *fingerprint) {
            key.saved = true;
        }
        self.write_list(&keys)
    }

    /// Deletes a key: the list, the file, then the keyring entry. Messages encrypted to it stay closed
    /// from then on, unless there is a recovery file; the app asks before.
    ///
    /// # Errors
    ///
    /// `Io`, `Keyring`. The key is out of use as soon as the list is written.
    pub fn delete(&self, fingerprint: &Fingerprint) -> Result<(), Error> {
        let mut keys = self.list()?;
        keys.retain(|k| k.cert.fingerprint != *fingerprint);
        self.write_list(&keys)?;
        self.files.remove(&file_name(fingerprint))?;
        self.ring.delete(&self.entry(fingerprint))?;
        Ok(())
    }
}

fn record_id(fingerprint: &Fingerprint) -> RecordId {
    RecordId::of_bundle(SUITE_STRONG_1024, fingerprint.bytes())
}

/// The own keys for the reader of messages. The keyring is asked only for a key that a message names.
impl OwnKeys for Custody<'_> {
    fn with_ids(&self, ids: &[KeyId]) -> Result<Vec<Fingerprint>, Error> {
        Ok(self.list()?.into_iter().filter(|k| ids.iter().any(|id| k.cert.has_id(*id))).map(|k| k.cert.fingerprint).collect())
    }

    fn all(&self) -> Result<Vec<Fingerprint>, Error> {
        Ok(self.list()?.into_iter().map(|k| k.cert.fingerprint).collect())
    }

    fn open(&self, fingerprint: &Fingerprint) -> Result<SecretKey, Error> {
        Custody::open(self, fingerprint)
    }
}

#[cfg(test)]
#[path = "custody_test.rs"]
mod custody_test;
