//! The place: which drive and which object the proxy follows. A file the owner writes (or AzDrive writes),
//! read by `connect` on the owner's computer and kept on the server as `place.txt`.
//!
//! ```text
//! azproxy-place 1
//! link /home/me/.config/azdrive/drive.json
//! object pages/site.sdt
//! follow latest
//! publisher 9f2c...        (64 hexadecimal digits; optional)
//! ```
//!
//! `link` is the drive link file of AzDrive and `azdrive` (`drive.json`); a `folder /path` stands in its place
//! for a drive that is a folder (the test beds, a drive mounted on the server). `follow latest` is the one rule
//! this version has: the proxy takes the newest file at `object` that it can verify. `publisher` is the id of the
//! publisher that must have signed every version.
//!
//! The main path is a public link of the storage layer:
//!
//! ```text
//! azproxy-place 1
//! url https://drive.azlin.io/l/abcdefghijkl
//! follow latest
//! publisher 9f2c...        (required for a url)
//! ```
//!
//! The proxy asks that address every `poll-seconds` with the ETag it saw last, and a change is fetched, verified
//! and switched in (`link.rs`, `fetch.rs`). The key is the one in the link (`#pk=...`) and the only publisher.

use std::path::PathBuf;

use azdrive_cli::tools::exit::Failure;
use azlin_sdt::text::{hex, unhex};

use crate::{link::PublicLink, strict::Lines};

/// The first line of the file.
pub const HEADER: &str = "azproxy-place 1";
/// The longest object name, in bytes (the drive's own limit for a remote name).
pub const OBJECT_MAX: usize = 1024;

/// Where the drive is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A drive link file (`drive.json`): an S3-compatible bucket and how to sign in.
    Link(PathBuf),
    /// A folder that is the drive.
    Folder(PathBuf),
    /// A public link of the storage layer: one file at one address, no credentials. Its `object` is empty.
    Url(PublicLink),
}

/// One place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub source: Source,
    /// The key of the `.sdt` in the drive, without a leading `/`.
    pub object: String,
    pub publisher: Option<[u8; 32]>,
}

/// Checks the name of an object.
///
/// # Errors
///
/// A config failure (78) that says what is wrong with the name.
pub fn check_object(object: &str) -> Result<(), Failure> {
    let bad = |why: &str| Failure::config("place-object", format!("the object {object:?} {why}"));
    if object.is_empty() || object.len() > OBJECT_MAX {
        return Err(bad(&format!("must be from 1 to {OBJECT_MAX} bytes")));
    }
    if object.starts_with('/') || object.chars().any(char::is_control) {
        return Err(bad("must not start with / or hold a control character"));
    }
    if object.split('/').any(|part| part.is_empty() || part == "." || part == "..") {
        return Err(bad("must be a plain path of names (no empty part, no . or ..)"));
    }
    if object.starts_with(".azlin/") {
        return Err(bad("is in the folder the drive keeps for itself"));
    }
    Ok(())
}

impl Place {
    /// The text of the file.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = format!("{HEADER}\n");
        match &self.source {
            Source::Link(path) => text.push_str(&format!("link {}\n", path.display())),
            Source::Folder(path) => text.push_str(&format!("folder {}\n", path.display())),
            Source::Url(link) => text.push_str(&format!("url {}\n", link.endpoint())),
        }
        if !matches!(self.source, Source::Url(_)) {
            text.push_str(&format!("object {}\n", self.object));
        }
        text.push_str("follow latest\n");
        if let Some(publisher) = &self.publisher {
            text.push_str(&format!("publisher {}\n", hex(publisher)));
        }
        text
    }

    /// Reads the text of a place file.
    ///
    /// # Errors
    ///
    /// A config failure (78): a file that is not a place file, a path that is not absolute, a bad object, a
    /// rule other than `follow latest`, a publisher that is no key.
    pub fn parse(text: &str) -> Result<Place, Failure> {
        let mut lines = Lines::new("the place file", text, HEADER)?;
        let source = if let Some(address) = lines.optional("url")? {
            Source::Url(PublicLink::parse_endpoint(address).map_err(|why| Failure::config("place-url", format!("the url of the place file: {why}")))?)
        } else if let Some(path) = lines.optional("link")? {
            Source::Link(PathBuf::from(path))
        } else if let Some(path) = lines.optional("folder")? {
            Source::Folder(PathBuf::from(path))
        } else {
            return Err(Failure::config("place-source", "the place file names no drive: it needs a line `url ADDRESS` (a public link), `link FILE` (the drive link file) or `folder DIR`"));
        };
        let object = if let Source::Link(path) | Source::Folder(path) = &source {
            if !path.is_absolute() {
                return Err(Failure::config("place-source", format!("the drive in the place file is {} and must be an absolute path", path.display())));
            }
            let object = lines.line("object")?.to_string();
            check_object(&object)?;
            object
        } else {
            String::new()
        };
        let follow = lines.line("follow")?;
        if follow != "latest" {
            return Err(Failure::config("place-follow", format!("`follow {follow}`: this version follows the latest file only (`follow latest`); a pinned root comes with the link runtime")));
        }
        let publisher = match lines.optional("publisher")? {
            Some(text) => Some(unhex::<32>(text).ok_or_else(|| Failure::config("place-publisher", "the publisher is 64 lower-case hexadecimal digits (the id of a publisher)"))?),
            None => None,
        };
        lines.end()?;
        if matches!(source, Source::Url(_)) && publisher.is_none() {
            return Err(Failure::config("place-publisher", "a place with a `url` needs a `publisher` line: the proxy does not learn the key of a page from the first file it sees"));
        }
        Ok(Place { source, object, publisher })
    }
}

#[cfg(test)]
#[path = "place_test.rs"]
mod tests;
