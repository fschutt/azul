//! The file of a SECRET drop key, as `azdrive keygen` writes it and `azdrive get` and `restore` read it:
//!
//! ```json
//! {"version":1,"suite":5,"key_id":"<32 hex digits>","secret":"<base64>"}
//! ```
//!
//! The file is the only copy of the key that can open what the backup hosts sealed. It belongs on
//! the owner's computer, mode 0600, and on no backup host. The public half is the drop file shape
//! of `drop.json`, see [`crate::handover::DropPublicRecord`].

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    error::DropError,
    handover::to_hex,
    keys::DropSecret,
    suite::key_id,
};

/// The version of the secret key file this build reads and writes.
pub const SECRET_FILE_VERSION: u32 = 1;
/// The most bytes of the file that are read.
pub const MAX_FILE_BYTES: usize = 64 * 1024;

#[derive(Serialize, Deserialize)]
struct SecretFile {
    version: u32,
    suite: u16,
    key_id: String,
    secret: String,
}

/// The bytes of the file for `secret`.
///
/// # Errors
///
/// [`DropError::BadSecretKey`] when the public half cannot be made from it.
pub fn to_json(secret: &DropSecret) -> Result<Zeroizing<String>, DropError> {
    let public = secret.public()?;
    let file = SecretFile {
        version: SECRET_FILE_VERSION,
        suite: secret.suite(),
        key_id: public.key_id_hex(),
        secret: STANDARD.encode(secret.expose()),
    };
    let text = serde_json::to_string_pretty(&file).map_err(|_| DropError::BadSecretKey)?;
    Ok(Zeroizing::new(format!("{text}\n")))
}

/// The secret key out of the bytes of the file.
///
/// # Errors
///
/// A code: `secret-file-bad:size`, `secret-file-bad:json`, `secret-file-bad:version` (a newer file is
/// refused), `secret-file-bad:secret` (not base64), `secret-suite-unknown:<n>`, `secret-file-bad:key`
/// (not a key of its suite), `secret-file-bad:key_id` (the id does not belong to the key).
pub fn from_json(bytes: &[u8]) -> Result<DropSecret, String> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err("secret-file-bad:size".to_string());
    }
    let file: SecretFile =
        serde_json::from_slice(bytes).map_err(|_| "secret-file-bad:json".to_string())?;
    let secret_text = Zeroizing::new(file.secret);
    if file.version == 0 || file.version > SECRET_FILE_VERSION {
        return Err("secret-file-bad:version".to_string());
    }
    let raw = Zeroizing::new(
        STANDARD
            .decode(secret_text.trim())
            .map_err(|_| "secret-file-bad:secret".to_string())?,
    );
    let secret = DropSecret::from_bytes(file.suite, &raw).map_err(|e| match e {
        DropError::UnknownSuite(n) => format!("secret-suite-unknown:{n}"),
        _ => "secret-file-bad:key".to_string(),
    })?;
    let public = secret.public().map_err(|_| "secret-file-bad:key".to_string())?;
    if to_hex(&key_id(file.suite, public.bundle())) != file.key_id.to_ascii_lowercase() {
        return Err("secret-file-bad:key_id".to_string());
    }
    Ok(secret)
}
