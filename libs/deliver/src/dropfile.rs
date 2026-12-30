//! `/etc/azlin/drop.json`: the drive's PUBLIC drop key and where the mails go, the one file of the drive that the deliver
//! side reads. How to reach the storage is in `drive.json`, which is the sync side's and which the deliver user cannot
//! read. The sync side cannot write this file, so it cannot say whose storage counts.
//!
//! ```text
//! { "version": 2,
//!   "storage": { "root": "<96 digits: the root key of the storage>", "cluster": "main" },
//!   "space": "<32 digits>", "request": "<32 digits>",
//!   "drop": { "suite": 5, "key_id": "<32 digits>", "public": "<base64>" } }
//! ```

use azlin_client::Anchors;
use azlin_cluster_map::names::{ClusterName, RootId};
use azlin_drop::{DropError, DropPublic, DropPublicRecord};
use serde::{Deserialize, Serialize};

use crate::proof::Place;

/// The version of the drop file that this build writes, and the newest that it reads.
pub const DROP_FILE_VERSION: u32 = 2;
/// The most bytes of the drop file that are read.
pub const MAX_FILE_BYTES: usize = 1024 * 1024;

#[derive(Default, Serialize, Deserialize)]
struct Storage {
    #[serde(default)]
    root: String,
    #[serde(default)]
    cluster: String,
}

#[derive(Serialize, Deserialize)]
struct DropFile {
    version: u32,
    #[serde(default)]
    storage: Storage,
    #[serde(default)]
    space: String,
    #[serde(default)]
    request: String,
    drop: DropPublicRecord,
}

/// What `drop.json` says.
pub struct Dropped {
    pub key: DropPublic,
    pub place: Place,
}

/// The text of the file for these two.
#[must_use]
pub fn text(place: &Place, key: &DropPublic) -> String {
    let file = DropFile {
        version: DROP_FILE_VERSION,
        storage: Storage {
            root: place.anchors.root.to_string(),
            cluster: place.anchors.cluster.clone().unwrap_or_default(),
        },
        space: place.space.to_string(),
        request: place.request.to_string(),
        drop: DropPublicRecord::of(key),
    };
    serde_json::to_string(&file).unwrap_or_default()
}

/// The code of a drop error as the drop file check names it.
fn code_of(e: &DropError) -> String {
    match e {
        DropError::UnknownSuite(_) => e.code(),
        DropError::BadRecord(why) => format!("drop-file-bad:{why}"),
        _ => "drop-key-bad".to_string(),
    }
}

fn read(bytes: &[u8]) -> Result<DropFile, String> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err("drop-file-bad:size".to_string());
    }
    let file: DropFile = serde_json::from_slice(bytes).map_err(|_| "drop-file-bad:json".to_string())?;
    if file.version == 0 || file.version > DROP_FILE_VERSION {
        return Err("drop-file-bad:version".to_string());
    }
    Ok(file)
}

/// Only the drive's public drop key out of the bytes of `drop.json`, for somebody who seals and deletes nothing. A file of
/// version 1, which does not say where the mails go, has it too.
///
/// # Errors
///
/// As [`load_drop`].
pub fn load_key(bytes: &[u8]) -> Result<DropPublic, String> {
    read(bytes)?.drop.to_public().map_err(|e| code_of(&e))
}

/// The drive's public drop key out of the bytes of `drop.json`, and where the mails go.
///
/// # Errors
///
/// A code: `drop-file-bad:json`, `drop-file-bad:version` (a newer file, or one that does not say where the mails go),
/// `drop-suite-unknown:<n>` (the program seals nothing and deletes nothing then), `drop-file-bad:drop.public`,
/// `drop-file-bad:drop.key_id`, `drop-key-bad`, `drop-file-bad:storage.root`, `drop-file-bad:storage.cluster`,
/// `drop-file-bad:space`, `drop-file-bad:request`.
pub fn load_drop(bytes: &[u8]) -> Result<Dropped, String> {
    let file = read(bytes)?;
    let key = file.drop.to_public().map_err(|e| code_of(&e))?;
    if file.version < DROP_FILE_VERSION {
        return Err("drop-file-bad:version".to_string());
    }
    let root = RootId::parse(&file.storage.root).map_err(|_| "drop-file-bad:storage.root".to_string())?;
    let cluster = ClusterName::parse(&file.storage.cluster).map_err(|_| "drop-file-bad:storage.cluster".to_string())?;
    let place = Place {
        anchors: Anchors {
            root,
            cluster: Some(cluster.as_str().to_string()),
        },
        space: file.space.parse().map_err(|_| "drop-file-bad:space".to_string())?,
        request: file.request.parse().map_err(|_| "drop-file-bad:request".to_string())?,
    };
    Ok(Dropped { key, place })
}
