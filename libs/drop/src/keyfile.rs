//! The drop key's secret half as it waits in the drive: a small JSON file, sealed under a key the
//! caller names (the team drive's key folder holds it, sealed under a key derived from the drive
//! key). The file says which key sealed it, so a device that holds another key can tell "not mine"
//! from "damaged".
//!
//! ```text
//! {"format":"azlin-drop-key","version":1,"suite":5,"key_id":"<32 hex>","wrapped_by":"<32 hex>",
//!  "public":"<base64 bundle>","nonce":"<base64 24 bytes>","sealed":"<base64 secret + tag>"}
//! aad = "azlin-drop/1 key file" || suite u16 BE || key_id (16) || wrapped_by (16)
//!       || u32 BE len(context) || context
//! ```
//!
//! The context is the caller's: the drive's id. A file moved to another drive does not open.

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

use crate::{
    entropy::Entropy,
    error::DropError,
    handover::to_hex,
    keys::{DropPublic, DropSecret},
    suite::{self, NONCE_LEN, WRAP_KEY_LEN},
};

/// The `format` member of the file.
pub static FORMAT: &str = "azlin-drop-key";
/// The layout version of the file this build writes and reads.
pub const FILE_VERSION: u32 = 1;
/// The most bytes of a key file that are read.
pub const MAX_FILE_BYTES: usize = 16 * 1024;
/// The first bytes of the associated data.
const AAD_LABEL: &[u8] = b"azlin-drop/1 key file";

#[derive(Serialize, Deserialize)]
struct Json {
    format: String,
    version: u32,
    suite: u16,
    key_id: String,
    wrapped_by: String,
    public: String,
    nonce: String,
    sealed: String,
}

/// A drop key's secret sealed under a wrapping key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyFile {
    suite: u16,
    key_id: [u8; 16],
    wrapped_by: [u8; 16],
    bundle: Vec<u8>,
    nonce: [u8; NONCE_LEN],
    sealed: Vec<u8>,
}

fn aad(suite_id: u16, key_id: &[u8; 16], wrapped_by: &[u8; 16], context: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(AAD_LABEL.len() + 2 + 16 + 16 + 4 + context.len());
    out.extend_from_slice(AAD_LABEL);
    out.extend_from_slice(&suite_id.to_be_bytes());
    out.extend_from_slice(key_id);
    out.extend_from_slice(wrapped_by);
    out.extend_from_slice(
        &u32::try_from(context.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    out.extend_from_slice(context);
    out
}

fn from_hex16(text: &str) -> Result<[u8; 16], DropError> {
    let bytes = text.as_bytes();
    if bytes.len() != 32 {
        return Err(DropError::BadRecord("key file hex"));
    }
    let digit = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    let mut out = [0u8; 16];
    for (slot, pair) in out.iter_mut().zip(bytes.chunks(2)) {
        let hi = pair
            .first()
            .copied()
            .and_then(digit)
            .ok_or(DropError::BadRecord("key file hex"))?;
        let lo = pair
            .get(1)
            .copied()
            .and_then(digit)
            .ok_or(DropError::BadRecord("key file hex"))?;
        *slot = (hi << 4) | lo;
    }
    Ok(out)
}

impl KeyFile {
    /// `secret` sealed under `wrapping_key`. `wrapped_by` names that key (the drive key's id), and
    /// `context` binds the file to its place (the drive's id).
    ///
    /// # Errors
    ///
    /// [`DropError::BadSecretKey`], [`DropError::Entropy`], [`DropError::Auth`].
    pub fn seal(
        secret: &DropSecret,
        wrapped_by: &[u8; 16],
        wrapping_key: &[u8; WRAP_KEY_LEN],
        context: &[u8],
        ent: &mut dyn Entropy,
    ) -> Result<KeyFile, DropError> {
        let public = secret.public()?;
        let key_id = public.key_id();
        let (nonce, sealed) = suite::wrap(
            wrapping_key,
            &aad(secret.suite(), &key_id, wrapped_by, context),
            secret.expose(),
            ent,
        )?;
        Ok(KeyFile {
            suite: secret.suite(),
            key_id,
            wrapped_by: *wrapped_by,
            bundle: public.bundle().to_vec(),
            nonce,
            sealed,
        })
    }

    /// The secret. [`DropError::WrongKey`] when the file was sealed under another key or for another
    /// context, or was changed.
    ///
    /// # Errors
    ///
    /// [`DropError::UnknownSuite`], [`DropError::WrongKey`], [`DropError::BadSecretKey`],
    /// [`DropError::BadRecord`] when the secret is not the one the file names.
    pub fn open(
        &self,
        wrapping_key: &[u8; WRAP_KEY_LEN],
        context: &[u8],
    ) -> Result<DropSecret, DropError> {
        suite::suite(self.suite)?;
        let plain = suite::unwrap(
            wrapping_key,
            &self.nonce,
            &aad(self.suite, &self.key_id, &self.wrapped_by, context),
            &self.sealed,
        )
        .map_err(|_| DropError::WrongKey)?;
        let secret = DropSecret::from_bytes(self.suite, &plain)?;
        if secret.public()?.key_id() != self.key_id {
            return Err(DropError::BadRecord("key file secret"));
        }
        Ok(secret)
    }

    /// The suite of the key.
    #[must_use]
    pub fn suite(&self) -> u16 {
        self.suite
    }

    /// The key id of the public half.
    #[must_use]
    pub fn key_id(&self) -> [u8; 16] {
        self.key_id
    }

    /// The id of the key that sealed the file.
    #[must_use]
    pub fn wrapped_by(&self) -> [u8; 16] {
        self.wrapped_by
    }

    /// The public half the file names.
    ///
    /// # Errors
    ///
    /// [`DropError::UnknownSuite`], [`DropError::BadPublicKey`].
    pub fn public(&self) -> Result<DropPublic, DropError> {
        DropPublic::from_bundle(self.suite, &self.bundle)
    }

    /// The file's bytes.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let json = Json {
            format: FORMAT.to_string(),
            version: FILE_VERSION,
            suite: self.suite,
            key_id: to_hex(&self.key_id),
            wrapped_by: to_hex(&self.wrapped_by),
            public: STANDARD.encode(&self.bundle),
            nonce: STANDARD.encode(self.nonce),
            sealed: STANDARD.encode(&self.sealed),
        };
        let mut bytes = serde_json::to_vec_pretty(&json).unwrap_or_default();
        bytes.push(b'\n');
        bytes
    }

    /// The key file of these bytes.
    ///
    /// # Errors
    ///
    /// [`DropError::TooLarge`], [`DropError::BadRecord`] for text that is no key file, a newer version
    /// or a key id that is not the bundle's, [`DropError::UnknownSuite`], [`DropError::BadPublicKey`].
    pub fn parse(bytes: &[u8]) -> Result<KeyFile, DropError> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err(DropError::TooLarge {
                max: MAX_FILE_BYTES,
            });
        }
        let json: Json =
            serde_json::from_slice(bytes).map_err(|_| DropError::BadRecord("key file json"))?;
        if json.format != FORMAT {
            return Err(DropError::BadRecord("key file format"));
        }
        if json.version != FILE_VERSION {
            return Err(DropError::BadRecord("key file version"));
        }
        let bundle = STANDARD
            .decode(json.public.trim())
            .map_err(|_| DropError::BadRecord("key file public"))?;
        let public = DropPublic::from_bundle(json.suite, &bundle)?;
        let key_id = from_hex16(&json.key_id)?;
        if public.key_id() != key_id {
            return Err(DropError::BadRecord("key file key_id"));
        }
        let nonce_bytes = STANDARD
            .decode(json.nonce.trim())
            .map_err(|_| DropError::BadRecord("key file nonce"))?;
        let nonce: [u8; NONCE_LEN] = nonce_bytes
            .as_slice()
            .try_into()
            .map_err(|_| DropError::BadRecord("key file nonce"))?;
        let sealed = STANDARD
            .decode(json.sealed.trim())
            .map_err(|_| DropError::BadRecord("key file sealed"))?;
        Ok(KeyFile {
            suite: json.suite,
            key_id,
            wrapped_by: from_hex16(&json.wrapped_by)?,
            bundle,
            nonce,
            sealed,
        })
    }
}
