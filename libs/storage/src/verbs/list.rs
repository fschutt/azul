//! `list`: the entries below a prefix of a drive.

use serde::Serialize;

use super::{check_key, Entry, OpsError};
use crate::{limits::named, ops, Drive};

/// A listing, cut at the cap the caller gave.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Listing {
    /// Folders first, then objects, each in the order the drive gave.
    pub entries: Vec<Entry>,
    /// Whether the listing was cut at `max_entries`. There is more under the prefix.
    pub truncated: bool,
}

/// Lists below `prefix`: one level (folders and objects) or, with `recursive`, every object under
/// it. `prefix` is empty for the root, or a folder that ends with `/`, or a folder and the start of
/// a name. The listing keeps at most `max_entries` entries and says when it cut.
///
/// # Errors
///
/// `Usage` for a prefix a drive refuses, `Limit` when the drive's own listing cap is hit (a drive
/// that never ends a listing), and whatever the drive answers.
pub fn list(
    drive: &dyn Drive,
    prefix: &str,
    recursive: bool,
    max_entries: usize,
) -> Result<Listing, OpsError> {
    if !prefix.is_empty() {
        check_key(prefix)?;
    }
    let ceiling = max_entries.min(named::LISTING_ENTRIES);
    let mut entries = Vec::new();
    if recursive {
        for info in ops::list_all(drive, prefix)? {
            entries.push(Entry::of_object(info));
        }
    } else {
        let page = ops::list_folder_all(drive, prefix)?;
        for folder in page.folders {
            entries.push(Entry::of_folder(folder));
        }
        for info in page.objects {
            entries.push(Entry::of_object(info));
        }
    }
    let truncated = entries.len() > ceiling;
    entries.truncate(ceiling);
    Ok(Listing { entries, truncated })
}
