//! The device's own copy of a document: a few small files, each replaced whole or not at all.

use std::{
    io::Write as _,
    path::{Path, PathBuf},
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
}

/// A folder of the device.
#[derive(Debug)]
pub struct Folder(PathBuf);

impl Folder {
    /// # Errors
    ///
    /// The folder cannot be made.
    pub fn new(at: &Path) -> std::io::Result<Folder> {
        azul_storage::durable::create_private_dirs(at)?;
        Ok(Folder(at.to_path_buf()))
    }
}

impl Files for Folder {
    fn load(&mut self, name: &str) -> std::io::Result<Option<Vec<u8>>> {
        match std::fs::read(self.0.join(name)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn save(&mut self, name: &str, bytes: &[u8]) -> std::io::Result<()> {
        // Not synced to the disk each time: it is written several times a second. A program that is killed loses
        // nothing by that; a computer that loses its power loses the last seconds.
        let new = self.0.join(format!("{name}.new"));
        let mut file = std::fs::File::create(&new)?;
        file.write_all(bytes)?;
        drop(file);
        std::fs::rename(&new, self.0.join(name))
    }
}
