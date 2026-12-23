//! What the limits of a package leave for the files that only make a download smaller: a site that fits without them fits with them.

use crate::limits::Limits;

/// The signature, the facts of the build and the end of the zip file, at most.
const REST_BYTES: u64 = 128 * 1024;
/// A row of `sdt.toml` besides its name: the digest and the signs around it.
const ROW_BYTES: u64 = 120;
/// The two headers of an entry in the zip file besides its name, which stands in both.
const HEADERS_BYTES: u64 = 140;

/// Whether a file that may stay out is in.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    In,
    NoRoom,
}

/// What is left of the limits.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    path: usize,
    files: u64,
    unpacked: u64,
    rows: u64,
    container: u64,
}

/// What one entry takes of each limit.
struct Cost {
    files: u64,
    unpacked: u64,
    rows: u64,
    container: u64,
}

impl Cost {
    /// `name` is the name in the zip file: only what is below `files/` counts as a file of the site.
    fn of(name: &str, unpacked: u64, packed: u64) -> Cost {
        let site = name.starts_with("files/");
        // A quote or a stroke in a name takes two signs in sdt.toml.
        let rows = 2 * name.len() as u64 + ROW_BYTES;
        Cost { files: u64::from(site), unpacked: if site { unpacked } else { 0 }, rows, container: packed + rows + 2 * name.len() as u64 + HEADERS_BYTES }
    }
}

impl Room {
    /// The room of a package whose `sdt.toml` has `written` bytes before the rows of the files.
    #[must_use]
    pub fn new(limits: &Limits, written: usize) -> Room {
        Room {
            path: limits.path_bytes,
            files: limits.entries as u64,
            unpacked: limits.unpacked_bytes,
            rows: (limits.meta_bytes as u64).saturating_sub(written as u64 + 1024),
            container: limits.container_bytes.saturating_sub(written as u64 + REST_BYTES),
        }
    }

    /// An entry that has to be in the package. One that does not fit leaves no room; the writer says what is wrong.
    pub fn need(&mut self, name: &str, unpacked: u64, packed: u64) {
        let cost = Cost::of(name, unpacked, packed);
        self.files = self.files.saturating_sub(cost.files);
        self.unpacked = self.unpacked.saturating_sub(cost.unpacked);
        self.rows = self.rows.saturating_sub(cost.rows);
        self.container = self.container.saturating_sub(cost.container);
    }

    /// An entry of `len` bytes that lies in the package as it is and may stay out.
    pub fn offer(&mut self, name: &str, len: u64) -> Taken {
        let cost = Cost::of(name, len, len);
        let path = name.strip_prefix("files").unwrap_or(name);
        if path.len() > self.path || cost.files > self.files || cost.unpacked > self.unpacked || cost.rows > self.rows || cost.container > self.container {
            return Taken::NoRoom;
        }
        self.need(name, len, len);
        Taken::In
    }
}

#[cfg(test)]
#[path = "pack_room_test.rs"]
mod tests;
