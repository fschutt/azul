//! The file a `.sdt` is written into before it gets its name (finding S10 of the scan of 2026-12-17).
//!
//! The bytes go to a new file next to the target, `.NAME.part-RANDOM`, created so that it fails when anything is there already (a link
//! or a file that somebody put at that name is never written through). When the whole file is written and checked, [`PartFile::commit`]
//! makes it durable and renames it to the target. A part file that is dropped without a commit is removed.

use std::{
    fs::{self, File, OpenOptions},
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use azul_crypto::rng::Rng;

use crate::{
    error::{Result, SdtError},
    text::hex,
};

/// How many random names are tried before the folder is called not writable.
const TRIES: usize = 8;

/// Who may read the file, on a system that has modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Readers {
    /// Whom the mask of the process lets in.
    AsUsual,
    /// The person alone (mode 0600).
    TheOwner,
}

/// A file that is written under a part name and becomes the target at [`PartFile::commit`].
#[derive(Debug)]
pub struct PartFile {
    file: Option<File>,
    part: PathBuf,
    target: PathBuf,
    done: bool,
}

impl PartFile {
    /// Creates the part file next to `target`.
    ///
    /// # Errors
    ///
    /// `sdt-out-folder` when the folder of `target` does not exist or cannot be written, `sdt-out-kind` when `target` is a folder, `sdt-rng`
    /// when the random source fails, `sdt-io` for the disk.
    pub fn create(target: &Path, rng: &mut dyn Rng) -> Result<PartFile> {
        PartFile::create_for(target, Readers::AsUsual, rng)
    }

    /// [`PartFile::create`] for a file that only its owner reads (mode 0600 where the system has modes).
    ///
    /// # Errors
    ///
    /// As [`PartFile::create`].
    pub fn create_private(target: &Path, rng: &mut dyn Rng) -> Result<PartFile> {
        PartFile::create_for(target, Readers::TheOwner, rng)
    }

    fn create_for(target: &Path, readers: Readers, rng: &mut dyn Rng) -> Result<PartFile> {
        let name = target.file_name().map(|name| name.to_string_lossy().to_string()).ok_or_else(|| SdtError::input("sdt-out-kind", format!("{} is no file name", target.display())))?;
        if let Ok(meta) = fs::symlink_metadata(target) {
            if meta.is_dir() {
                return Err(SdtError::input("sdt-out-kind", format!("{} is a folder: name the file to write, for example {}/page.sdt", target.display(), target.display())));
            }
        }
        let folder = target.parent().filter(|folder| !folder.as_os_str().is_empty()).map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        if !folder.is_dir() {
            return Err(SdtError::input("sdt-out-folder", format!("the folder {} does not exist: make it first, then package again", folder.display())));
        }
        for _ in 0..TRIES {
            let mut random = [0u8; 8];
            rng.fill(&mut random).map_err(|_| SdtError::input("sdt-rng", "the random source failed"))?;
            let part = folder.join(format!(".{name}.part-{}", hex(&random)));
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            match readers {
                Readers::AsUsual => {}
                Readers::TheOwner => {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
            }
            #[cfg(not(unix))]
            let _ = readers;
            match options.open(&part) {
                Ok(file) => return Ok(PartFile { file: Some(file), part, target: target.to_path_buf(), done: false }),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(SdtError::input("sdt-out-folder", format!("{} cannot be written: {error}", folder.display()))),
            }
        }
        Err(SdtError::input("sdt-out-folder", format!("{} holds part files of the names that were tried; remove the files that start with .{name}.part-", folder.display())))
    }

    /// The path of the part file (to read it back before it is committed).
    #[must_use]
    pub fn part_path(&self) -> &Path {
        &self.part
    }

    /// Makes the written bytes durable and renames the part file to the target. The target is replaced when it is a file.
    ///
    /// # Errors
    ///
    /// `sdt-io` when the disk or the rename fails.
    pub fn commit(mut self) -> Result<()> {
        let io = |path: &Path, error: &std::io::Error| SdtError::io(format!("{}: {error}", path.display()));
        if let Some(file) = self.file.take() {
            file.sync_all().map_err(|error| io(&self.part, &error))?;
        }
        fs::rename(&self.part, &self.target).map_err(|error| io(&self.target, &error))?;
        self.done = true;
        Ok(())
    }
}

impl PartFile {
    /// [`PartFile::commit`] for a name that must be free: a file that somebody put there in the meantime stays, and the part file goes.
    ///
    /// # Errors
    ///
    /// `sdt-out-kind` when something is at the name, `sdt-io` when the disk fails.
    pub fn commit_new(mut self) -> Result<()> {
        let taken = |target: &Path| SdtError::input("sdt-out-kind", format!("{} is there already", target.display()));
        if let Some(file) = self.file.take() {
            file.sync_all().map_err(|error| SdtError::io(format!("{}: {error}", self.part.display())))?;
        }
        // A second name for the finished file: the system makes it only when the name is free. The part file is removed when `self` is dropped.
        match fs::hard_link(&self.part, &self.target) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Err(taken(&self.target)),
            // A disk that has no second names (exFAT, some network drives): the look and the rename are as close as they can be.
            Err(_) if fs::symlink_metadata(&self.target).is_ok() => Err(taken(&self.target)),
            Err(_) => {
                fs::rename(&self.part, &self.target).map_err(|error| SdtError::io(format!("{}: {error}", self.target.display())))?;
                self.done = true;
                Ok(())
            }
        }
    }
}

impl Write for PartFile {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self.file.as_mut() {
            Some(file) => file.write(buf),
            None => Err(std::io::Error::other("the part file is closed")),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self.file.as_mut() {
            Some(file) => file.flush(),
            None => Ok(()),
        }
    }
}

impl Seek for PartFile {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        match self.file.as_mut() {
            Some(file) => file.seek(to),
            None => Err(std::io::Error::other("the part file is closed")),
        }
    }
}

impl Drop for PartFile {
    fn drop(&mut self) {
        if !self.done {
            self.file = None;
            let _ = fs::remove_file(&self.part);
        }
    }
}

#[cfg(test)]
#[path = "partfile_test.rs"]
mod tests;
