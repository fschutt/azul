//! The spool folder: where sealed messages wait for the sync side. The deliver side writes `<name>.azx`
//! (a temp file, flushed, then renamed, so the sync side never sees half a file), reads `<name>.ack` and
//! removes what is done.

use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

use azlin_drop::handover::{
    ack_file, err_file, name_of_sealed, sealed_file, ErrNote, MAX_RECORD_BYTES,
};

/// The most entries of the folder that are looked at in one listing.
pub const MAX_ENTRIES: usize = 200_000;
/// The start of the name of a file that is being written.
pub static TEMP_PREFIX: &str = ".tmp-";

/// What the spool holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// Sealed files.
    pub files: u64,
    /// Their bytes.
    pub bytes: u64,
    /// Acks that wait to be read.
    pub acks: u64,
    /// The listing stopped at [`MAX_ENTRIES`].
    pub capped: bool,
}

/// The spool folder.
#[derive(Clone, Debug)]
pub struct Spool {
    dir: PathBuf,
}

fn text(e: &std::io::Error) -> String {
    e.to_string()
}

/// Opens a file of the folder to read it. The other side writes there too: what is no plain file (a pipe that
/// nobody writes to, a link that leads elsewhere) is refused at once and never waited for.
fn open_file(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(std::io::Error::other("no plain file"))
    }
}

impl Spool {
    #[must_use]
    pub fn new(dir: &Path) -> Spool {
        Spool {
            dir: dir.to_path_buf(),
        }
    }

    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Makes the folder if it is not there. The install step makes it for the two sides (owner the
    /// deliver user, group `azlin`, mode 2770); a folder that is there is left as it is. One that
    /// this program makes (a test, a first start without the install step) is private to its owner
    /// and the group.
    ///
    /// # Errors
    ///
    /// The reason it cannot be made.
    pub fn ensure(&self) -> Result<(), String> {
        let existed = self.dir.is_dir();
        fs::create_dir_all(&self.dir).map_err(|e| text(&e))?;
        #[cfg(unix)]
        if !existed {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o770));
        }
        #[cfg(not(unix))]
        let _ = existed;
        Ok(())
    }

    /// Writes the sealed file `name` whole: temp file, flush to disk, rename.
    ///
    /// # Errors
    ///
    /// The reason it cannot be written; no half file is left under the final name.
    pub fn write_sealed(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let temp = self.dir.join(format!("{TEMP_PREFIX}{name}"));
        let final_path = self.dir.join(sealed_file(name));
        let result = (|| -> Result<(), std::io::Error> {
            let mut options = OpenOptions::new();
            options.create(true).write(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                // The sync side (another user in the group `azlin`) reads it; nobody else.
                options.mode(0o640);
                options.custom_flags(libc::O_NOFOLLOW);
            }
            let mut file = options.open(&temp)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, &final_path)?;
            if let Ok(dir) = File::open(&self.dir) {
                let _ = dir.sync_all();
            }
            Ok(())
        })();
        if let Err(e) = result {
            let _ = fs::remove_file(&temp);
            return Err(text(&e));
        }
        Ok(())
    }

    /// Whether the sealed file `name` is in the spool.
    #[must_use]
    pub fn has_sealed(&self, name: &str) -> bool {
        self.dir.join(sealed_file(name)).is_file()
    }

    /// The sealed file `name`, at most `max` bytes.
    ///
    /// # Errors
    ///
    /// The reason it cannot be read, or that it is bigger than `max`.
    pub fn read_sealed(&self, name: &str, max: u64) -> Result<Vec<u8>, String> {
        let file = open_file(&self.dir.join(sealed_file(name))).map_err(|e| text(&e))?;
        let mut bytes = Vec::new();
        file.take(max.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|e| text(&e))?;
        if bytes.len() as u64 > max {
            return Err("too-large".to_string());
        }
        Ok(bytes)
    }

    /// The bytes of the ack of `name`, `None` when there is none.
    ///
    /// # Errors
    ///
    /// The reason it cannot be read.
    pub fn read_ack(&self, name: &str) -> Result<Option<Vec<u8>>, String> {
        let file = match open_file(&self.dir.join(ack_file(name))) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(text(&e)),
        };
        let mut bytes = Vec::new();
        file.take(MAX_RECORD_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| text(&e))?;
        Ok(Some(bytes))
    }

    /// Removes the sealed file, the ack and the note of `name`; what is not there is fine.
    pub fn remove_all(&self, name: &str) {
        for file in [sealed_file(name), ack_file(name), err_file(name)] {
            let _ = fs::remove_file(self.dir.join(file));
        }
    }

    /// Removes the ack of `name` (so the sync side uploads and checks it again).
    pub fn remove_ack(&self, name: &str) {
        let _ = fs::remove_file(self.dir.join(ack_file(name)));
    }

    /// Writes a note next to a file that is not done.
    ///
    /// # Errors
    ///
    /// The reason it cannot be written.
    pub fn write_note(&self, name: &str, json: &str) -> Result<(), String> {
        fs::write(self.dir.join(err_file(name)), json).map_err(|e| text(&e))
    }

    /// The code of the note next to `name`, when there is one.
    #[must_use]
    pub fn note_code(&self, name: &str) -> Option<String> {
        let file = open_file(&self.dir.join(err_file(name))).ok()?;
        let mut bytes = Vec::new();
        file.take(MAX_RECORD_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        ErrNote::parse(&bytes).ok().map(|note| note.code)
    }

    /// The names that have an ack, oldest listing order not promised.
    #[must_use]
    pub fn acked_names(&self) -> Vec<String> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut names = Vec::new();
        for entry in entries.flatten().take(MAX_ENTRIES) {
            let file_name = entry.file_name();
            let Some(file_name) = file_name.to_str() else {
                continue;
            };
            if let Some(stem) = file_name.strip_suffix(".ack") {
                if azlin_drop::handover::valid_name(stem) {
                    names.push(stem.to_string());
                }
            }
        }
        names.sort();
        names
    }

    /// How many seconds ago the ack of `name` was written; `None` when there is none.
    #[must_use]
    pub fn ack_age(&self, name: &str, now: u64) -> Option<u64> {
        let modified = fs::metadata(self.dir.join(ack_file(name)))
            .ok()?
            .modified()
            .ok()?;
        let at = modified
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs();
        Some(now.saturating_sub(at))
    }

    /// How much the spool holds.
    #[must_use]
    pub fn usage(&self) -> Usage {
        let mut usage = Usage::default();
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return usage;
        };
        for (seen, entry) in entries.flatten().enumerate() {
            if seen >= MAX_ENTRIES {
                usage.capped = true;
                break;
            }
            let file_name = entry.file_name();
            let Some(file_name) = file_name.to_str() else {
                continue;
            };
            if name_of_sealed(file_name).is_some() {
                usage.files += 1;
                usage.bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
            } else if file_name.ends_with(".ack") {
                usage.acks += 1;
            }
        }
        usage
    }

    /// Removes the temp files that a crash left, when they are older than `older_than` seconds.
    pub fn sweep_temp(&self, now: u64, older_than: u64) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        for entry in entries.flatten().take(MAX_ENTRIES) {
            let file_name = entry.file_name();
            let Some(file_name) = file_name.to_str() else {
                continue;
            };
            if !file_name.starts_with(TEMP_PREFIX) {
                continue;
            }
            let modified = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs());
            if modified.is_some_and(|m| now.saturating_sub(m) > older_than) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}
