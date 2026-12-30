//! `/etc/azlin/drop.json`: where the mails of this server go, and the PUBLIC key that they are sealed to. It is the one file
//! about the storage that the deliver side reads, and there is no secret in it. How to reach the storage stands in
//! `drive.json`, which is the sync side's and which the deliver user cannot read. The sync side cannot write this file, so it
//! cannot say whose storage counts.
//!
//! ```text
//! { "version": 2,
//!   "storage": { "root": "<96 digits: the root key of the storage>", "cluster": "eu1" },
//!   "space": "<32 digits>", "request": "<32 digits>", "key": "<base64: the public key of the request>" }
//! ```

use azlin_client::Anchors;
use azlin_cluster_map::names::{ClusterName, RootId};
use azlin_regbase::{BoundError, SealPublic};
use azul_crypto::KeyId;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::{Deserialize, Serialize};

use crate::proof::Place;

/// The version of the drop file that this build reads and writes. A file of version 1 is of a drive in a bucket, where no
/// server signs for a mail.
pub const DROP_FILE_VERSION: u32 = 2;
/// The most bytes of the drop file that are read.
pub const MAX_FILE_BYTES: usize = 1024 * 1024;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Storage {
    root: String,
    cluster: String,
}

/// The form of the file. The line that sets up a server ([`setup`](crate::setup)) has it inside.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct DropFile {
    version: u32,
    storage: Storage,
    space: String,
    request: String,
    key: String,
}

/// What `drop.json` says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dropped {
    pub place: Place,
    pub key: SealPublic,
}

impl Dropped {
    /// The suite of the key.
    #[must_use]
    pub fn suite(&self) -> u16 {
        self.key.suite().0
    }

    /// The name of the key, 32 digits: every sealed mail begins with it.
    #[must_use]
    pub fn key_id(&self) -> String {
        KeyId::of_bundle(self.key.suite(), self.key.keys()).to_hex()
    }

    /// The key as the file has it, in base64.
    #[must_use]
    pub fn key_text(&self) -> String {
        STANDARD.encode(self.key.to_bytes())
    }

    /// The text of the file.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string(&DropFile::of(self)).unwrap_or_default()
    }
}

impl DropFile {
    pub(crate) fn of(said: &Dropped) -> DropFile {
        DropFile {
            version: DROP_FILE_VERSION,
            storage: Storage {
                root: said.place.anchors.root.to_string(),
                cluster: said.place.anchors.cluster.clone().unwrap_or_default(),
            },
            space: said.place.space.to_string(),
            request: said.place.request.to_string(),
            key: said.key_text(),
        }
    }
}

/// Reads the bytes of `drop.json`.
///
/// # Errors
///
/// A code: `drop-file-bad:<field>` (`size`, `json`, `version`, `storage.root`, `storage.cluster`, `space`, `request`, `key`),
/// or `drop-suite-unknown:<n>` for a key of a suite that this version does not know. The program seals nothing and deletes
/// nothing then.
pub fn load_drop(bytes: &[u8]) -> Result<Dropped, String> {
    let bad = |field: &str| format!("drop-file-bad:{field}");
    if bytes.len() > MAX_FILE_BYTES {
        return Err(bad("size"));
    }
    read(&serde_json::from_slice(bytes).map_err(|_| bad("json"))?)
}

/// What the file says, with the codes of [`load_drop`].
pub(crate) fn read(file: &DropFile) -> Result<Dropped, String> {
    let bad = |field: &str| format!("drop-file-bad:{field}");
    if file.version != DROP_FILE_VERSION {
        return Err(bad("version"));
    }
    let key = STANDARD.decode(file.key.trim()).map_err(|_| bad("key"))?;
    let key = SealPublic::from_bytes(&key).map_err(|why| {
        if let BoundError::UnknownSuite { suite, .. } = why {
            format!("drop-suite-unknown:{suite}")
        } else {
            bad("key")
        }
    })?;
    let cluster = ClusterName::parse(&file.storage.cluster).map_err(|_| bad("storage.cluster"))?;
    Ok(Dropped {
        place: Place {
            anchors: Anchors {
                root: RootId::parse(&file.storage.root).map_err(|_| bad("storage.root"))?,
                cluster: Some(cluster.as_str().to_string()),
            },
            space: file.space.parse().map_err(|_| bad("space"))?,
            request: file.request.parse().map_err(|_| bad("request"))?,
        },
        key,
    })
}

#[cfg(test)]
#[path = "dropfile_test.rs"]
mod dropfile_test;
