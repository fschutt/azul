//! `azlin-pay create-key FILE`: the key that signs what somebody has paid for.
//!
//! It is made on a computer, once, before the site is there:
//!
//! ```text
//!  azlin-pay create-key payments.key > payments.pub
//!     payments.key   the secret PAYMENTS_KEY of the site; only pay.sign gets it
//!     payments.pub   for the operator of the storage: azctl map payments-key set --file payments.pub
//! ```
//!
//! The storage believes an entitlement when the signed map names the key behind it. So the operator compares the short code
//! that both programs show, and nobody can slip him another key.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use azlin_creds::{SeedSigner, Signer};
use azlin_keys::OsEntropy;
use azlin_proto::placement::address::fingerprint;
use azlin_proto::placement::sign::PublicKeys;
use azlin_proto::{b64, b64_decode};
use azlin_regbase::DocumentKey;

/// The half of the key that anybody may see.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Public {
    /// One line of base64, as a map has it.
    pub key: String,
    /// The short code of it.
    pub code: String,
}

/// Makes a key and writes it into `file`, which was not there before. Only its owner can read it.
///
/// # Errors
///
/// A sentence for the operator. A file that is there stays as it is.
pub fn create(file: &Path) -> Result<Public, String> {
    let key = DocumentKey::generate(&mut OsEntropy).map_err(|why| why.to_string())?;
    let secret = b64(&key.secret());
    let public = public_half(&secret)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut new = options.open(file).map_err(|why| why.to_string())?;
    new.write_all(secret.as_bytes())
        .and_then(|()| new.sync_all())
        .map_err(|why| why.to_string())?;
    Ok(public)
}

/// The public half of the key in `file`.
///
/// # Errors
///
/// A sentence for the operator. Nothing of the file is in it.
pub fn public_of(file: &Path) -> Result<Public, String> {
    let secret = std::fs::read_to_string(file).map_err(|why| why.to_string())?;
    public_half(secret.trim())
}

fn public_half(secret: &str) -> Result<Public, String> {
    let none = || "this is no key that signs entitlements".to_string();
    let secret = b64_decode(secret).ok_or_else(none)?;
    let key = SeedSigner::from_secret(&secret).map_err(|_| none())?;
    let key = PublicKeys::from_signer(&key.public().to_bytes()).map_err(|_| none())?;
    Ok(Public {
        code: fingerprint(&key.signer_id()),
        key: key.into(),
    })
}

#[cfg(test)]
#[path = "new_key_test.rs"]
mod tests;
