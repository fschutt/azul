//! `head`: what a drive says of one key, without reading it.

use super::{check_key, Entry, OpsError};
use crate::{ops, Drive};

/// The entry of `key`. A key that ends with `/` asks for a folder.
///
/// # Errors
///
/// `NotFound` when nothing is there, `Usage` for a key a drive refuses.
pub fn head(drive: &dyn Drive, key: &str) -> Result<Entry, OpsError> {
    check_key(key)?;
    if key.ends_with('/') {
        return if ops::folder_exists(drive, key)? {
            Ok(Entry::of_folder(key.to_string()))
        } else {
            Err(OpsError::new(super::OpsErrorKind::NotFound, format!("\"{key}\" does not exist")))
        };
    }
    Ok(Entry::of_object(drive.head(key)?))
}
