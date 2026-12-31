//! Two states of the index of the chunks that went on apart become one.
//!
//! It happens when a sync program carries the folder of a drive between two computers, and both have written into it without a connection
//! ([`crate::meta::join`]). What one of them has added is there afterwards, and a pack that one of them has taken out stays out. When a file still needs
//! something of such a pack, the next cleaning copies it into a new one, as long as the pack is there.

use azlin_content::index::NotMerged;

use super::{inner, open_index, own, places::Files, KEYS};
use crate::DriveError;

/// The files of `.azlin/chunks` that hold what both states have. `base` is the last state that both have in their past; it can be empty.
///
/// # Errors
///
/// The two do not belong together, or one of them is damaged.
pub(crate) fn joined(base: &Files, ours: &Files, theirs: &Files) -> Result<Files, DriveError> {
    if ours == theirs || ours == base || ours.is_empty() {
        return Ok(theirs.clone());
    }
    if theirs == base || theirs.is_empty() {
        return Ok(ours.clone());
    }
    let (Some(our_keys), Some(their_keys)) = (ours.get(KEYS), theirs.get(KEYS)) else {
        return Err(DriveError::Protocol(String::from("two states of a space cannot be joined on a computer: the storage says which one is the newer one")));
    };
    let keys = own::joined(their_keys, our_keys)?;
    let space = own::space_of(&keys)?;
    let common = open_index(space, base)?.at();
    let (ours, theirs) = (open_index(space, ours)?, open_index(space, theirs)?);
    let mut files = Files::new();
    if ours.at().is_some() || theirs.at().is_some() {
        let (both, _) = theirs.merged(&ours, common).map_err(|why| not_merged(&why))?;
        let objects = both.save().map_err(|why| inner("the index of the chunks", why))?;
        files.extend(objects.into_iter().map(|(name, bytes)| (name.to_string(), bytes)));
    }
    files.insert(KEYS.to_string(), keys);
    Ok(files)
}

fn not_merged(why: &NotMerged) -> DriveError {
    match why {
        NotMerged::TooFarApart { .. } => DriveError::Unsupported(format!("the two states of this drive cannot be joined: {why}")),
        NotMerged::OtherSpace | NotMerged::OtherPack => DriveError::Corrupt {
            key: super::places::CHUNKS.to_string(),
            reason: why.to_string(),
        },
    }
}

#[cfg(test)]
#[path = "join_test.rs"]
mod tests;
