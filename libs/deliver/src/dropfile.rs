//! `/etc/azlin/drop.json`: the drive's PUBLIC drop key, the one file of the drive that the deliver
//! side reads. The storage address and the credentials are in `drive.json`, which is the sync side's
//! and which the deliver user cannot read.

use serde::Deserialize;

use azlin_drop::{DropError, DropPublic, DropPublicRecord};

/// The version of the drop file this build reads.
pub const DROP_FILE_VERSION: u32 = 1;
/// The most bytes of the drop file that are read.
pub const MAX_FILE_BYTES: usize = 1024 * 1024;

#[derive(Deserialize)]
struct DropFile {
    version: u32,
    drop: DropPublicRecord,
}

/// The code of a drop error as the drop file check names it.
fn code_of(e: &DropError) -> String {
    match e {
        DropError::UnknownSuite(_) => e.code(),
        DropError::BadRecord(why) => format!("drop-file-bad:{why}"),
        _ => "drop-key-bad".to_string(),
    }
}

/// The drive's public drop key out of the bytes of `drop.json`.
///
/// # Errors
///
/// A code: `drop-file-bad:json`, `drop-file-bad:version` (a newer file is refused), `drop-suite-unknown:<n>`
/// (the program seals nothing and deletes nothing then), `drop-file-bad:drop.public`,
/// `drop-file-bad:drop.key_id`, `drop-key-bad`.
pub fn load_drop(bytes: &[u8]) -> Result<DropPublic, String> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err("drop-file-bad:size".to_string());
    }
    let file: DropFile = serde_json::from_slice(bytes).map_err(|_| "drop-file-bad:json".to_string())?;
    if file.version == 0 || file.version > DROP_FILE_VERSION {
        return Err("drop-file-bad:version".to_string());
    }
    file.drop.to_public().map_err(|e| code_of(&e))
}
