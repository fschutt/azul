//! `/etc/azlin/drop.json`: the drive's PUBLIC drop key, the one file of the drive that the deliver
//! side reads. The credentials are in `drive.json`, which is the sync side's and which the deliver user cannot
//! read. The name of the storage is in both: what was copied to one storage may not be deleted because of another.

use serde::Deserialize;

use azlin_drop::{handover::sha256_hex, DropError, DropPublic, DropPublicRecord};

/// The version of the drop file this build reads.
pub const DROP_FILE_VERSION: u32 = 1;
/// The most bytes of the drop file that are read.
pub const MAX_FILE_BYTES: usize = 1024 * 1024;

#[derive(Deserialize)]
struct DropFile {
    version: u32,
    drop: DropPublicRecord,
    #[serde(default)]
    drive: String,
    /// Where the storage is: its address and the bucket. A file of an earlier app does not say it.
    #[serde(default)]
    store: String,
}

/// What `drop.json` says.
pub struct Dropped {
    pub key: DropPublic,
    /// Which storage the copies go to, as 16 hexadecimal digits: another drive, address or bucket is another
    /// one, another key of the same drive is not.
    pub store: String,
}

/// The code of a drop error as the drop file check names it.
fn code_of(e: &DropError) -> String {
    match e {
        DropError::UnknownSuite(_) => e.code(),
        DropError::BadRecord(why) => format!("drop-file-bad:{why}"),
        _ => "drop-key-bad".to_string(),
    }
}

/// The drive's public drop key out of the bytes of `drop.json`, and which storage it belongs to.
///
/// # Errors
///
/// A code: `drop-file-bad:json`, `drop-file-bad:version` (a newer file is refused), `drop-suite-unknown:<n>`
/// (the program seals nothing and deletes nothing then), `drop-file-bad:drop.public`,
/// `drop-file-bad:drop.key_id`, `drop-key-bad`.
pub fn load_drop(bytes: &[u8]) -> Result<Dropped, String> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err("drop-file-bad:size".to_string());
    }
    let file: DropFile = serde_json::from_slice(bytes).map_err(|_| "drop-file-bad:json".to_string())?;
    if file.version == 0 || file.version > DROP_FILE_VERSION {
        return Err("drop-file-bad:version".to_string());
    }
    let key = file.drop.to_public().map_err(|e| code_of(&e))?;
    let store = sha256_hex(format!("{}\n{}", file.drive, file.store).as_bytes());
    Ok(Dropped { key, store: store[..16].to_string() })
}
