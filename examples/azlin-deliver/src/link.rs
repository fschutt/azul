//! The part of the drive link `azlin-deliver` reads: the drive's PUBLIC drop key. The rest of
//! `drive.json` (the endpoint, the credentials) is `azdrive`'s and is never read here.

use serde::Deserialize;

use azlin_drop::{DropError, DropPublic, DropPublicRecord};

/// The version of the link this build reads.
pub const LINK_VERSION: u32 = 1;
/// The most bytes of the link file that are read.
pub const MAX_FILE_BYTES: usize = 1024 * 1024;

#[derive(Deserialize)]
struct Link {
    version: u32,
    drop: DropPublicRecord,
}

/// The code of a drop error as the link check names it.
fn code_of(e: &DropError) -> String {
    match e {
        DropError::UnknownSuite(_) => e.code(),
        DropError::BadRecord(why) => format!("link-bad:{why}"),
        _ => "drop-key-bad".to_string(),
    }
}

/// The drive's public drop key out of the bytes of `drive.json`.
///
/// # Errors
///
/// A code: `link-bad:json`, `link-bad:version` (a newer file is refused), `drop-suite-unknown:<n>`
/// (the program seals nothing and deletes nothing then), `link-bad:drop.public`,
/// `link-bad:drop.key_id`, `drop-key-bad`.
pub fn load_drop(bytes: &[u8]) -> Result<DropPublic, String> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err("link-bad:size".to_string());
    }
    let link: Link = serde_json::from_slice(bytes).map_err(|_| "link-bad:json".to_string())?;
    if link.version == 0 || link.version > LINK_VERSION {
        return Err("link-bad:version".to_string());
    }
    link.drop.to_public().map_err(|e| code_of(&e))
}
