//! The account's key behind a passkey: the key store of the web build.
//!
//! A page in a browser has no keyring it may use. There the private half of the account (the same
//! key text the keyring of a computer holds) is kept sealed in the account file, and only a passkey
//! opens it. The passkey's PRF output (the WebAuthn `prf` extension, 32 bytes, for the salt kept beside
//! the wrap) derives the wrapping key with BLAKE3 `derive_key` under [`WRAP_CONTEXT`] over
//! `prf || credential id || key id`, so the PRF output keys nothing else. The key text is sealed with an
//! AEAD of the registry whose id is kept in the wrap ([`PasskeyWrap::alg`], XChaCha20-Poly1305 today): a
//! later algorithm changes the id, not this code. The associated data binds the credential, the salt and
//! the key id, so a wrap cannot be moved to another account or another passkey.
//!
//! [`PasskeyKeys`] is a [`KeyStore`] over one PRF output: `get` opens the wrap it was given, `put` seals a
//! new one that the caller then writes into the account file ([`AccountFile::with_passkey`]).
//!
//! The PRF output never leaves the memory of the page and is never written.

use std::sync::Mutex;

use azul_crypto::{
    aead::{aead_open, aead_seal, AeadAlg},
    ids::AlgId,
    kdf::Blake3Derive,
    limits::Limits as CryptoLimits,
    rng::Rng,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    account::{AccountFile, ACCOUNT_KEY_NAME},
    key_store::KeyStore,
    runner_publish::{keys_of_text, PublicKeyFile},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// BLAKE3 `derive_key` context of the wrapping key of the account's key (from a passkey's PRF output).
pub const WRAP_CONTEXT: &str = "Azlin 2026-12-19 workspace account: passkey PRF wrapping";
/// The first bytes of the associated data of a wrap.
const AD_LABEL: &[u8] = b"Azlin workspace account key v1";
/// The bytes of a PRF output.
pub const PRF_BYTES: usize = 32;
/// The bytes of the salt a wrap asks the passkey's PRF with.
pub const SALT_BYTES: usize = 32;
/// The longest credential id WebAuthn allows.
pub const MAX_CREDENTIAL_BYTES: usize = 1023;
/// The AEAD of a new wrap.
const NEW_WRAP_ALG: AeadAlg = AeadAlg::XChaCha20Poly1305;

/// The account's key sealed to one passkey: what the account file keeps for it. Nothing in it is secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasskeyWrap {
    /// The id of the passkey's credential, base64url as WebAuthn writes it.
    pub credential_id: String,
    /// The input of the PRF, base64url: the passkey gives the same output for it every time.
    pub salt: String,
    /// The id of the AEAD the key is sealed with.
    pub alg: u16,
    /// The sealed key text (nonce, ciphertext, tag), base64url.
    pub sealed: String,
}

impl PasskeyWrap {
    /// The credential id as bytes.
    ///
    /// # Errors
    ///
    /// `azworkspace-login-failed` (`passkey-bad`) for a wrap whose text is not base64url.
    pub fn credential(&self) -> Outcome<Vec<u8>> {
        decode(&self.credential_id)
    }

    /// The salt as bytes.
    ///
    /// # Errors
    ///
    /// `azworkspace-login-failed` (`passkey-bad`) for a salt that is not 32 bytes of base64url.
    pub fn salt(&self) -> Outcome<[u8; SALT_BYTES]> {
        decode(&self.salt)?.try_into().map_err(|_| failed("passkey-bad"))
    }
}

impl AccountFile {
    /// The file with `wrap` among its passkeys: a wrap of the same credential is replaced.
    #[must_use]
    pub fn with_passkey(mut self, wrap: PasskeyWrap) -> AccountFile {
        self.passkeys.retain(|w| w.credential_id != wrap.credential_id);
        self.passkeys.push(wrap);
        self
    }

    /// The wrap of the credential `credential_id` (base64url), if the file has one.
    #[must_use]
    pub fn passkey(&self, credential_id: &str) -> Option<&PasskeyWrap> {
        self.passkeys.iter().find(|w| w.credential_id == credential_id)
    }
}

fn failed(why: &str) -> Words {
    Words::new("azworkspace-login-failed").arg("why", why)
}

fn decode(text: &str) -> Outcome<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).map_err(|_| failed("passkey-bad"))
}

/// A fresh salt for a new wrap.
///
/// # Errors
///
/// `azworkspace-login-failed` (`rng`) when the system gives no random bytes.
pub fn new_salt(rng: &mut dyn Rng) -> Outcome<[u8; SALT_BYTES]> {
    let mut salt = [0u8; SALT_BYTES];
    rng.fill(&mut salt).map_err(|_| failed("rng"))?;
    Ok(salt)
}

fn check_credential(credential: &[u8]) -> Outcome<()> {
    if credential.is_empty() || credential.len() > MAX_CREDENTIAL_BYTES {
        return Err(failed("passkey-bad"));
    }
    Ok(())
}

fn wrapping_key(prf: &[u8; PRF_BYTES], credential: &[u8], key_id: &str) -> Zeroizing<[u8; 32]> {
    let mut derive = Blake3Derive::new(WRAP_CONTEXT);
    derive.update(prf);
    // lengths first, so no two inputs run into each other
    derive.update(&u32::try_from(credential.len()).unwrap_or(u32::MAX).to_be_bytes());
    derive.update(credential);
    derive.update(key_id.as_bytes());
    derive.finish()
}

fn associated(credential: &[u8], salt: &[u8; SALT_BYTES], key_id: &str) -> Vec<u8> {
    let mut ad = Vec::with_capacity(AD_LABEL.len() + 4 + credential.len() + SALT_BYTES + key_id.len());
    ad.extend_from_slice(AD_LABEL);
    ad.extend_from_slice(&u32::try_from(credential.len()).unwrap_or(u32::MAX).to_be_bytes());
    ad.extend_from_slice(credential);
    ad.extend_from_slice(salt);
    ad.extend_from_slice(key_id.as_bytes());
    ad
}

/// Seals the key text `text` of the key `key_id` to the passkey `credential`, whose PRF gave `prf` for `salt`.
///
/// # Errors
///
/// `azworkspace-login-failed` (`passkey-bad`) for an empty or too long credential id; (`seal`) when the AEAD
/// refuses.
pub fn seal(
    prf: &[u8; PRF_BYTES],
    credential: &[u8],
    salt: &[u8; SALT_BYTES],
    key_id: &str,
    text: &Secret,
    rng: &mut dyn Rng,
) -> Outcome<PasskeyWrap> {
    check_credential(credential)?;
    let key = wrapping_key(prf, credential, key_id);
    let sealed = aead_seal(NEW_WRAP_ALG, key.as_slice(), &associated(credential, salt, key_id), text.expose().as_bytes(), &CryptoLimits::default(), rng)
        .map_err(|_| failed("seal"))?;
    Ok(PasskeyWrap {
        credential_id: URL_SAFE_NO_PAD.encode(credential),
        salt: URL_SAFE_NO_PAD.encode(salt),
        alg: NEW_WRAP_ALG.id().0,
        sealed: URL_SAFE_NO_PAD.encode(sealed),
    })
}

/// Opens `wrap` of the key `key_id` with the PRF output `prf` of its passkey.
///
/// # Errors
///
/// `azworkspace-login-other-key` when the PRF output, the key id or the wrap do not belong together (another
/// passkey, another account, a changed file); `azworkspace-login-failed` (`passkey-bad`) for a wrap that cannot be
/// read, (`passkey-alg`) for an AEAD this build does not know.
pub fn open(prf: &[u8; PRF_BYTES], wrap: &PasskeyWrap, key_id: &str) -> Outcome<Secret> {
    let credential = wrap.credential()?;
    check_credential(&credential)?;
    let salt = wrap.salt()?;
    let alg = AeadAlg::from_id(AlgId(wrap.alg)).map_err(|_| failed("passkey-alg"))?;
    let sealed = decode(&wrap.sealed)?;
    let key = wrapping_key(prf, &credential, key_id);
    let text = aead_open(alg, key.as_slice(), &associated(&credential, &salt, key_id), &sealed, &CryptoLimits::default())
        .map_err(|_| Words::new("azworkspace-login-other-key"))?;
    let text = String::from_utf8(text.to_vec()).map_err(|_| failed("passkey-bad"))?;
    Ok(Secret::from_string(text))
}

/// The key store of a page: the account's key, sealed to one passkey whose PRF output this run holds.
pub struct PasskeyKeys {
    prf: Zeroizing<[u8; PRF_BYTES]>,
    credential: Vec<u8>,
    salt: [u8; SALT_BYTES],
    /// The wrap of the account's key and the id of that key: the ones of the account file, or the ones `put` made.
    held: Mutex<Option<(PasskeyWrap, String)>>,
    rng: Mutex<Box<dyn Rng + Send>>,
}

impl PasskeyKeys {
    /// A store over the PRF output `prf` of the passkey `credential` for `salt`. `held` is the wrap of the
    /// account file with the id of the account's key; `None` for a new account.
    #[must_use]
    pub fn new(
        prf: [u8; PRF_BYTES],
        credential: Vec<u8>,
        salt: [u8; SALT_BYTES],
        held: Option<(PasskeyWrap, String)>,
        rng: Box<dyn Rng + Send>,
    ) -> PasskeyKeys {
        PasskeyKeys { prf: Zeroizing::new(prf), credential, salt, held: Mutex::new(held), rng: Mutex::new(rng) }
    }

    /// The store of a page over `file`: the wrap of the passkey `credential`, if the file has one.
    #[must_use]
    pub fn for_file(prf: [u8; PRF_BYTES], credential: Vec<u8>, salt: [u8; SALT_BYTES], file: Option<&AccountFile>, rng: Box<dyn Rng + Send>) -> PasskeyKeys {
        let id = URL_SAFE_NO_PAD.encode(&credential);
        let held = file.and_then(|f| f.passkey(&id).map(|w| (w.clone(), f.key_id().to_string())));
        PasskeyKeys::new(prf, credential, salt, held, rng)
    }

    /// The wrap the store holds now: after `put`, the one to write into the account file.
    #[must_use]
    pub fn wrap(&self) -> Option<PasskeyWrap> {
        self.held.lock().ok().and_then(|h| h.as_ref().map(|(w, _)| w.clone()))
    }
}

fn store_failed(name: &str) -> Words {
    Words::new("azworkspace-key-store-failed").arg("name", name)
}

impl KeyStore for PasskeyKeys {
    fn put(&self, name: &str, key: &Secret) -> Outcome<()> {
        if name != ACCOUNT_KEY_NAME {
            return Err(store_failed(name));
        }
        let key_id = PublicKeyFile::of(&keys_of_text(key)?.verify_keys()).key_id;
        let wrap = {
            let mut rng = self.rng.lock().map_err(|_| store_failed(name))?;
            seal(&self.prf, &self.credential, &self.salt, &key_id, key, rng.as_mut())?
        };
        *self.held.lock().map_err(|_| store_failed(name))? = Some((wrap, key_id));
        Ok(())
    }

    fn get(&self, name: &str) -> Outcome<Option<Secret>> {
        if name != ACCOUNT_KEY_NAME {
            return Ok(None);
        }
        let held = self.held.lock().map_err(|_| store_failed(name))?.clone();
        let Some((wrap, key_id)) = held else { return Ok(None) };
        open(&self.prf, &wrap, &key_id).map(Some)
    }

    fn remove(&self, name: &str) -> Outcome<()> {
        if name == ACCOUNT_KEY_NAME {
            *self.held.lock().map_err(|_| store_failed(name))? = None;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "account_passkey_test.rs"]
mod account_passkey_test;
