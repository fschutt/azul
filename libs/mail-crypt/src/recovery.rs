//! The recovery file of an own key.
//!
//! It is a text file with an armored OpenPGP secret key (`PGP PRIVATE KEY BLOCK`) whose passphrase is a
//! recovery code of 256 random bits ([`azul_crypto::recovery_code`]: 13 groups of four). The app shows
//! the code once and keeps it nowhere. GnuPG and Thunderbird read the file: `gpg --import`, with the
//! code as it is written (capitals, hyphens) as the passphrase.
//!
//! The strength is in the code: 256 bits need no slow hash, so the file does not depend on what an
//! OpenPGP program supports there.

use azul_crypto::{
    recovery_code::{code_from_text, code_to_text, CODE_BYTES},
    Rng,
};
use zeroize::Zeroizing;

use crate::{
    armor::{self, Kind},
    engine::{Engine, SecretKey},
    error::{cap, Error},
    limits::Limits,
    secret::SecretText,
};

/// A recovery file and the code that opens it. They must not be kept in one place.
#[derive(Debug)]
pub struct Recovery {
    /// The text of the file. It is no secret without the code.
    pub file: String,
    pub code: SecretText,
}

/// Makes the recovery file of a key, with a new code.
///
/// # Errors
///
/// `Rng`, the engine's.
pub fn make(key: &SecretKey, engine: &dyn Engine, rng: &mut dyn Rng) -> Result<Recovery, Error> {
    let mut bytes = Zeroizing::new([0u8; CODE_BYTES]);
    rng.fill(&mut *bytes)?;
    let code: SecretText = code_to_text(&bytes).into();
    let locked = engine.lock(key, &code, rng)?;
    let file = format!(
        "AzMail recovery file\r\nAddress: {}\r\nFingerprint: {}\r\nPassphrase: the recovery code, in capitals and with its hyphens\r\n\r\n{}",
        key.cert.address().unwrap_or_default(),
        key.cert.fingerprint.groups(),
        armor::write(Kind::PrivateKey, &locked)
    );
    Ok(Recovery { file, code })
}

/// The keys of a recovery file. `typed` is the code as a person writes it: any case, blanks for hyphens,
/// `O` for `0` and `I` or `L` for `1`.
///
/// # Errors
///
/// `WrongPassphrase` for another code, also for one that is none; `Malformed` for another file.
pub fn open(file: &[u8], typed: &str, engine: &dyn Engine, limits: &Limits) -> Result<Vec<SecretKey>, Error> {
    let code = code_from_text(typed).map_err(|_| Error::WrongPassphrase)?;
    import(file, Some(&code_to_text(code.expose()).into()), engine, limits)
}

/// The secret keys of any key file (GnuPG's, Thunderbird's), armored or binary, with its passphrase.
///
/// # Errors
///
/// `WrongPassphrase` when it needs one and this is not it, `Malformed`, `TooLarge`.
pub fn import(file: &[u8], passphrase: Option<&SecretText>, engine: &dyn Engine, limits: &Limits) -> Result<Vec<SecretKey>, Error> {
    cap("key-file", file.len(), limits.key_file)?;
    let data = Zeroizing::new(armor::data_of(file, Kind::PrivateKey, limits)?);
    let keys = engine.secret_keys(&data, passphrase, limits)?;
    cap("keys", keys.len(), limits.keys_in_file)?;
    if keys.is_empty() {
        return Err(Error::Malformed("no-secret-key"));
    }
    Ok(keys)
}

#[cfg(test)]
#[path = "recovery_test.rs"]
mod recovery_test;
