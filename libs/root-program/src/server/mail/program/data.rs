//! Which version of the mail server the mail on the disk is from.
//!
//! A new version changes all data at its first start, and an older one cannot read them afterwards. As long as a mail server is set up, its service names
//! the version. When it is taken away the mail stays, and then this file is the only thing that knows it: 1.5.0 was taken away, and an older AzWorkspace
//! that knows only 1.4.0 must not start that one on the mail of 1.5.0.

use std::{fs, io, path::Path};

use azlin_known::{Read, Why};
use azlin_orders::server::{Content, Place};
use zeroize::Zeroizing;

use super::files::DATA;
use crate::mail::program::Version;

/// A folder of root.
const FOLDER: &str = "/var/lib/azlin-root/mail";
const VERSION: &str = "/var/lib/azlin-root/mail/data-version";

fn noted(place: &Place) -> Read<Version> {
    place.read(Path::new(VERSION), 64).and_then(|content| {
        let version = std::str::from_utf8(&content.bytes).ok().and_then(|text| Version::try_from(text.trim_end()).ok());
        version.map_or(Read::NotKnown(Why::Unreadable), Read::Known)
    })
}

/// The version that the data are from. [`Read::NotThere`]: there are no data.
pub fn version(place: &Place) -> Read<Version> {
    match fs::symlink_metadata(place.at(Path::new(DATA))) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Read::NotThere,
        // also a link or a file: whatever it is, a mail server would start on it
        Ok(_) | Err(_) => match noted(place) {
            Read::Known(version) => Read::Known(version),
            Read::NotThere => Read::NotKnown(Why::Unreadable),
            Read::NotKnown(why) => Read::NotKnown(why),
        },
    }
}

/// Notes the version that starts on the data next, or whose copy of the data is there again.
pub fn are_of(place: &Place, version: Version) -> Result<(), Why> {
    place.make_folder(Path::new(FOLDER), 0o700)?;
    place.put(Path::new(VERSION), &Content { bytes: Zeroizing::new(format!("{version}\n").into_bytes()), mode: 0o600 })
}

/// Notes the version that the service names, or will name. A higher one that is noted already stays: it ran on these data, whatever the service says now.
pub fn ran(place: &Place, runs: Version) -> Result<(), Why> {
    match version(place) {
        Read::Known(noted) if noted >= runs => Ok(()),
        Read::Known(_) | Read::NotThere | Read::NotKnown(_) => are_of(place, runs),
    }
}
