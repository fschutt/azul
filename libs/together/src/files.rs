//! The device's own copy of a document: a few small files, each replaced whole or not at all.

use std::{
    collections::BTreeMap,
    io::Write as _,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

/// Where a device keeps its own copy of a document. It holds what the person wrote and nobody else has yet, so it
/// is saved before anything is sent.
pub trait Files: Send {
    /// # Errors
    ///
    /// It cannot be read (a file that is not there is `None`).
    fn load(&mut self, name: &str) -> std::io::Result<Option<Vec<u8>>>;
    /// # Errors
    ///
    /// The old one is still there.
    fn save(&mut self, name: &str, bytes: &[u8]) -> std::io::Result<()>;
    /// The copy is damaged: it goes beside as it is, and this one is empty.
    ///
    /// # Errors
    ///
    /// It stays where it is.
    fn put_aside(&mut self) -> std::io::Result<()>;
}

/// How often a file goes to the disk itself, and not only to the system.
const TO_THE_DISK: Duration = Duration::from_secs(5);

/// A folder of the device.
#[derive(Debug)]
pub struct Folder {
    at: PathBuf,
    /// When each file went to the disk last.
    synced: BTreeMap<String, Instant>,
}

impl Folder {
    /// # Errors
    ///
    /// The folder cannot be made.
    pub fn new(at: &Path) -> std::io::Result<Folder> {
        azul_storage::durable::create_private_dirs(at)?;
        Ok(Folder { at: at.to_path_buf(), synced: BTreeMap::new() })
    }
}

impl Files for Folder {
    fn load(&mut self, name: &str) -> std::io::Result<Option<Vec<u8>>> {
        match std::fs::read(self.at.join(name)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn save(&mut self, name: &str, bytes: &[u8]) -> std::io::Result<()> {
        // It is written several times a second, and goes to the disk itself every few seconds. A program that is killed
        // loses nothing by that; a computer that loses its power loses the last seconds.
        let new = self.at.join(format!("{name}.new"));
        let mut file = std::fs::File::create(&new)?;
        file.write_all(bytes)?;
        if self.synced.get(name).is_none_or(|at| at.elapsed() >= TO_THE_DISK) {
            file.sync_all()?;
            self.synced.insert(name.to_string(), Instant::now());
        }
        drop(file);
        std::fs::rename(&new, self.at.join(name))
    }

    fn put_aside(&mut self) -> std::io::Result<()> {
        let name = self.at.file_name().unwrap_or_default().to_string_lossy();
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        std::fs::rename(&self.at, self.at.with_file_name(format!("{name}-damaged-{now}")))?;
        self.synced.clear();
        azul_storage::durable::create_private_dirs(&self.at)
    }
}
