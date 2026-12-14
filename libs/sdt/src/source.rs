//! Where the bytes of a container come from and go to. A reader asks a [`ReadAt`] for ranges, so a
//! container on a disk is never read whole; a writer takes the bytes of a file from a [`Content`] twice
//! (once to place and hash, once to seal), so it holds one file and one block at a time.

use std::{fs::File, path::PathBuf};

use crate::error::{Result, SdtError};

/// A source of bytes that can be read at any offset.
#[allow(clippy::len_without_is_empty)]
pub trait ReadAt {
    /// The size in bytes.
    ///
    /// # Errors
    ///
    /// `sdt-io` when the size cannot be read.
    fn len(&self) -> Result<u64>;

    /// Fills `buf` from `offset`; a range past the end is an error.
    ///
    /// # Errors
    ///
    /// `sdt-io` when the range cannot be read.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()>;
}

impl ReadAt for [u8] {
    fn len(&self) -> Result<u64> {
        Ok(<[u8]>::len(self) as u64)
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        let start = usize::try_from(offset).map_err(|_| SdtError::io("a read past the end of the container"))?;
        let end = start.checked_add(buf.len()).ok_or_else(|| SdtError::io("a read past the end of the container"))?;
        let slice = self.get(start..end).ok_or_else(|| SdtError::io(format!("a read of {} bytes at {offset} is past the end of the container", buf.len())))?;
        buf.copy_from_slice(slice);
        Ok(())
    }
}

impl ReadAt for Vec<u8> {
    fn len(&self) -> Result<u64> {
        Ok(Vec::len(self) as u64)
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        self.as_slice().read_at(offset, buf)
    }
}

/// A container in a file on a disk.
#[derive(Debug)]
pub struct FileSource {
    file: File,
}

impl FileSource {
    /// Opens `path` for reading.
    ///
    /// # Errors
    ///
    /// `sdt-io` when the file cannot be opened.
    pub fn open(path: &std::path::Path) -> Result<FileSource> {
        let file = File::open(path).map_err(|error| SdtError::io(format!("{} cannot be opened: {error}", path.display())))?;
        Ok(FileSource { file })
    }
}

impl ReadAt for FileSource {
    fn len(&self) -> Result<u64> {
        self.file.metadata().map(|meta| meta.len()).map_err(|error| SdtError::io(format!("the size of the container cannot be read: {error}")))
    }

    #[cfg(unix)]
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        use std::os::unix::fs::FileExt;
        self.file.read_exact_at(buf, offset).map_err(|error| SdtError::io(format!("a read of {} bytes at {offset} failed: {error}", buf.len())))
    }

    #[cfg(not(unix))]
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<()> {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = &self.file;
        file.seek(SeekFrom::Start(offset)).and_then(|_| file.read_exact(buf)).map_err(|error| SdtError::io(format!("a read of {} bytes at {offset} failed: {error}", buf.len())))
    }
}

/// The bytes of one file that goes into a container. The writer asks for them twice and refuses a file
/// that changed in between.
#[allow(clippy::len_without_is_empty)]
pub trait Content {
    /// The size, known without reading the file.
    ///
    /// # Errors
    ///
    /// `sdt-io` when the size cannot be read.
    fn len(&self) -> Result<u64>;

    /// The bytes.
    ///
    /// # Errors
    ///
    /// `sdt-io` when the file cannot be read.
    fn read(&self) -> Result<Vec<u8>>;
}

impl Content for Vec<u8> {
    fn len(&self) -> Result<u64> {
        Ok(Vec::len(self) as u64)
    }

    fn read(&self) -> Result<Vec<u8>> {
        Ok(self.clone())
    }
}

/// A file on a disk.
#[derive(Debug, Clone)]
pub struct DiskFile(pub PathBuf);

impl Content for DiskFile {
    fn len(&self) -> Result<u64> {
        std::fs::metadata(&self.0).map(|meta| meta.len()).map_err(|error| SdtError::io(format!("{} cannot be read: {error}", self.0.display())))
    }

    fn read(&self) -> Result<Vec<u8>> {
        std::fs::read(&self.0).map_err(|error| SdtError::io(format!("{} cannot be read: {error}", self.0.display())))
    }
}

#[cfg(test)]
#[path = "source_test.rs"]
mod tests;
