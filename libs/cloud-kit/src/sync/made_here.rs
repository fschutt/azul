//! What this device made itself: the one thing that spares a file that comes down the system's mark "from the internet".
//!
//! Every file of the drive that a pass, an opened cloud file or a mended copy puts on this disk gets the mark
//! ([`super::quarantine`]), so that the system looks at an `.exe` or a script before it runs. One case is different: this device
//! wrote the very same content into the drive, for example a letter that "Free up space" took off this disk and that is opened again.
//!
//! The name of a writer decides nothing. It stands in the index of the drive, and every member of a shared drive writes that: a member who
//! writes `invoice.exe` under the name of my computer would spare his program the question. So this device keeps a record of its own
//! beside the base, in the state folder, which nobody else writes: the hash of each content that it sent and that was new to the
//! drive. A content that the drive had before (somebody else's file that I renamed or copied) is not in it, and neither is a file that carries the
//! mark already, because a browser brought it.
//!
//! A record that is lost or trimmed costs a question that was not needed, and never spares one.

use std::{
    collections::BTreeSet,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use crate::error::{CloudResult, Context};

/// The record's file in a pairing's state folder: one BLAKE3 hash in hex on each line, oldest first.
pub const MADE_HERE_FILE: &str = "made-here.txt";
/// Past this size the older half of the record is dropped (about 120,000 files).
pub const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Where the content of a file that comes down was made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// This device wrote this content into the drive, and it was new there.
    ThisDevice,
    /// Anybody else, whatever name stands beside it. Also another device of the same person.
    Elsewhere,
}

/// The record of one pairing.
#[derive(Debug)]
pub struct MadeHere {
    path: PathBuf,
    /// The hashes, read once when the first file comes down.
    read: OnceLock<BTreeSet<String>>,
}

impl MadeHere {
    /// The record beside the base at `index_path`.
    #[must_use]
    pub fn beside(index_path: &Path) -> MadeHere {
        MadeHere { path: index_path.with_file_name(MADE_HERE_FILE), read: OnceLock::new() }
    }

    /// Where the content with this hash was made.
    #[must_use]
    pub fn origin(&self, hash: &str) -> Origin {
        let known = self.read.get_or_init(|| {
            // drop: a record that cannot be read knows no content, and then the file is marked.
            let text = fs::read_to_string(&self.path).unwrap_or_default(); // collapse-ok: as the line above says
            text.lines().map(str::to_string).collect()
        });
        if super::remote::is_hash(hash) && known.contains(hash) {
            Origin::ThisDevice
        } else {
            Origin::Elsewhere
        }
    }

    /// Adds the contents that this device sent. The files that come down in the same pass are judged with them.
    ///
    /// # Errors
    ///
    /// When the record cannot be written. The files are on the drive all the same; when they come down again, they are marked.
    pub fn add(&mut self, hashes: &BTreeSet<String>) -> CloudResult<()> {
        let new: String = hashes.iter().filter(|hash| self.origin(hash) == Origin::Elsewhere).map(|hash| format!("{hash}\n")).collect();
        if new.is_empty() {
            return Ok(());
        }
        if let Some(state) = self.path.parent() {
            crate::state::create_private_dir(state).with_context(|| state.display())?;
        }
        let mut file = crate::state::open_private_append(&self.path).with_context(|| self.path.display())?;
        file.write_all(new.as_bytes()).and_then(|()| file.flush()).with_context(|| self.path.display())?;
        let size = file.metadata().map(|meta| meta.len()).with_context(|| self.path.display())?;
        drop(file);
        if size > MAX_BYTES {
            let text = fs::read_to_string(&self.path).with_context(|| self.path.display())?;
            let lines: Vec<&str> = text.lines().collect();
            let newer = lines[lines.len() / 2..].join("\n") + "\n";
            crate::state::write_atomic(&self.path, newer.as_bytes(), true).with_context(|| self.path.display())?;
        }
        self.read = OnceLock::new();
        Ok(())
    }
}
