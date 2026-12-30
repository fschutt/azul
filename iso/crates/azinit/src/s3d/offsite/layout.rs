//! The names of the files and directories of the off-site copy.
//!
//! The store says the names to the program that has the login of the target ([`super::program`]). That
//! program takes the names of this list and no other one. So somebody who took over the store does not
//! read or change what else lies at the provider, for example the exports of the control database.

use super::journal;
use super::GroupDir;

/// What a file of the copy is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The bytes of a version, as the server holds them ([`super::object_path`]).
    Object,
    /// What belongs to these bytes: bucket, key, headers.
    Sidecar,
    /// A snapshot of the metadata ([`super::snapshot_path`]).
    Snapshot,
    /// The checksum and the time of a snapshot.
    SnapshotInfo,
    /// How far the copier came.
    Cursor,
    /// Lines about erased accounts and removed devices ([`super::journal`]). Such a file is written once and never goes.
    Journal,
}

/// A file of the copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct File {
    pub kind: Kind,
    pub state: State,
}

/// Whether a file has its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Whole,
    /// It is on its way there: its name ends in [`PART`].
    Part,
}

/// The end of the name of a file that is not whole yet.
pub const PART: &str = ".part";

/// The name under which the file `path` is uploaded.
#[must_use]
pub fn part_of(path: &str) -> String {
    format!("{path}{PART}")
}

fn digits(text: &str, count: usize) -> bool {
    text.len() == count && text.bytes().all(|b| b.is_ascii_digit())
}

/// `count` hexadecimal digits as [`azlin_proto::hex`] writes them.
fn hex(text: &str, count: usize) -> bool {
    text.len() == count && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The file with the name `path`, below the directory of a group. None: the copy has no such name.
#[must_use]
pub fn file(path: &str) -> Option<File> {
    let (name, state) = match path.strip_suffix(PART) {
        Some(name) => (name, State::Part),
        None => (path, State::Whole),
    };
    let kind = match *name.split('/').collect::<Vec<_>>().as_slice() {
        ["cursor.json"] => Kind::Cursor,
        ["meta", file] => {
            let (index, end) = file.strip_prefix("snap-")?.split_once('.')?;
            match end {
                "db" if digits(index, 20) => Kind::Snapshot,
                "json" if digits(index, 20) => Kind::SnapshotInfo,
                _ => return None,
            }
        }
        ["journal", day, file] if digits(day, journal::DAY_DIGITS) => {
            let name = file.strip_suffix(journal::END)?;
            hex(name, journal::NAME_DIGITS).then_some(Kind::Journal)?
        }
        ["objects", bucket, range, file] if hex(bucket, 16) && digits(range, 16) => {
            let (version, rest) = file.split_once('-')?;
            let (key, end) = rest.split_once('.')?;
            match end {
                "obj" if digits(version, 20) && hex(key, 16) => Kind::Object,
                "json" if digits(version, 20) && hex(key, 16) => Kind::Sidecar,
                _ => return None,
            }
        }
        _ => return None,
    };
    Some(File { kind, state })
}

/// Whether `path` is a directory of the copy that is looked into: the directory itself (empty), or one
/// below it, with a `/` at the end.
#[must_use]
pub fn is_dir(path: &str) -> bool {
    match *path.split('/').collect::<Vec<_>>().as_slice() {
        [""] | ["groups" | "journal" | "meta" | "objects", ""] => true,
        ["journal", day, ""] => digits(day, journal::DAY_DIGITS),
        ["objects", bucket, ""] => hex(bucket, 16),
        ["objects", bucket, range, ""] => hex(bucket, 16) && digits(range, 16),
        _ => false,
    }
}

/// Whether `dir` is the directory of a group: `groups/<generation>-<id>/`, or empty for the root.
#[must_use]
pub fn is_group(dir: &str) -> bool {
    dir.is_empty()
        || dir
            .strip_prefix(super::GROUPS)
            .and_then(GroupDir::parse)
            .is_some_and(|group| group.dir == dir)
}

#[cfg(test)]
#[path = "layout_test.rs"]
mod tests;
