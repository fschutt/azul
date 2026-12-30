//! `/etc/azlin/drive.json`: which storage takes the mails of this server, and where the key lies with which this server signs in there.
//!
//! ```json
//! {
//!   "version": 2,
//!   "storage": "azlin://203.0.113.7:12611/<key of a server>?map=<name of the root key>",
//!   "cluster": "eu1",
//!   "space": "<id of the space>",
//!   "key": "/run/credentials/azlin-sync.service/drive-key"
//! }
//! ```
//!
//! No secret stands in it. The key is in a file of its own, which systemd opens in memory for this program alone. Which mails go where
//! does not stand here either. That says `drop.json`, which only the sealing side reads: the question next to a sealed file names the
//! request, and it is signed.

use std::path::PathBuf;

use azlin_client::first::{AzlinText, StorageAddress};
use azlin_seams::SpaceId;
use serde::Deserialize;

/// The version of the file that this program reads.
pub const LINK_VERSION: u32 = 2;
/// The most bytes of it that are read.
pub const MAX_FILE_BYTES: usize = 16 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Text {
    version: u32,
    storage: String,
    cluster: String,
    space: String,
    key: String,
}

#[derive(Deserialize)]
struct Version {
    version: u32,
}

/// What the file says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailLink {
    pub storage: StorageAddress,
    /// The name of the storage at its operator. An operator can have several under one root key.
    pub cluster: String,
    /// The space of the mails. A receipt names it.
    pub space: SpaceId,
    /// The file with the key of this server's account. It is read each time the storage is opened.
    pub key: PathBuf,
}

impl MailLink {
    /// Reads the bytes of `drive.json`.
    ///
    /// # Errors
    ///
    /// A stable code: `link-bad:` with `size`, `json`, `version`, `storage`, `cluster`, `space` or `key`.
    pub fn parse(bytes: &[u8]) -> Result<MailLink, String> {
        let bad = |field: &str| format!("link-bad:{field}");
        if bytes.len() > MAX_FILE_BYTES {
            return Err(bad("size"));
        }
        // the version first: the file of another version has other fields
        let Version { version } = serde_json::from_slice(bytes).map_err(|_| bad("json"))?;
        if version != LINK_VERSION {
            return Err(bad("version"));
        }
        let text: Text = serde_json::from_slice(bytes).map_err(|_| bad("json"))?;
        debug_assert_eq!(text.version, LINK_VERSION);
        let Ok(AzlinText::Storage(storage)) = AzlinText::read(&text.storage) else {
            return Err(bad("storage"));
        };
        let is_name = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
        if text.cluster.is_empty() || text.cluster.len() > 32 || !text.cluster.chars().all(is_name) {
            return Err(bad("cluster"));
        }
        let key = PathBuf::from(&text.key);
        if !key.is_absolute() || text.key.contains('\0') {
            return Err(bad("key"));
        }
        Ok(MailLink {
            storage,
            cluster: text.cluster,
            space: text.space.parse().map_err(|_| bad("space"))?,
            key,
        })
    }
}

#[cfg(test)]
#[path = "link_test.rs"]
mod tests;
