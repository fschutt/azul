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
        read_plain_file(&self.0, None, crate::limits::Limits::hard().entry_bytes)
    }
}

/// Opens one plain file that an earlier walk saw, and no other thing that now stands at its path (finding S10 of the scan of 2026-12-17).
///
/// The file is opened first and looked at second: the handle must be a plain file, the path must still be a plain file (not a link that
/// was put there after the walk), and on a system with inode numbers both must be the same file. `expected` is the length the walk saw; a
/// file that is another length now has changed.
///
/// # Errors
///
/// `sdt-folder-link` for a link, `sdt-folder-kind` for something that is not a plain file, `sdt-input-changed` for a file that is not the
/// one the walk saw, `sdt-io` when it cannot be opened.
pub fn open_plain_file(path: &std::path::Path, expected: Option<u64>) -> Result<(File, u64)> {
    let shown = path.display();
    let io = |error: &std::io::Error| SdtError::io(format!("{shown} cannot be read: {error}"));
    let file = File::open(path).map_err(|error| io(&error))?;
    let handle = file.metadata().map_err(|error| io(&error))?;
    let named = std::fs::symlink_metadata(path).map_err(|error| io(&error))?;
    if named.file_type().is_symlink() {
        return Err(SdtError::input("sdt-folder-link", format!("{shown} is a link now: a page holds files, not links")));
    }
    if !handle.is_file() || !named.is_file() {
        return Err(SdtError::input("sdt-folder-kind", format!("{shown} is neither a file nor a folder")));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (handle.dev(), handle.ino()) != (named.dev(), named.ino()) {
            return Err(SdtError::input("sdt-input-changed", format!("the file {shown} was replaced while it was packed: package again")));
        }
    }
    if expected.is_some_and(|length| length != handle.len()) {
        return Err(SdtError::input("sdt-input-changed", format!("the file {shown} changed while it was packed: package again")));
    }
    Ok((file, handle.len()))
}

/// Reads one plain file as [`open_plain_file`] opens it. At most `cap` bytes are read, and one byte more is how a file that grew is found.
///
/// # Errors
///
/// What [`open_plain_file`] returns, `sdt-too-large` (entry-bytes) over `cap`, `sdt-io` when it cannot be read.
pub fn read_plain_file(path: &std::path::Path, expected: Option<u64>, cap: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let shown = path.display();
    let (file, length) = open_plain_file(path, expected)?;
    let over = || {
        SdtError::cap(
            "entry-bytes",
            format!("{shown} unpacks to more than {}", crate::limits::bytes_text(cap)),
            crate::limits::raise_text(cap, cap.saturating_add(1), crate::limits::Limits::hard().entry_bytes, true),
            "",
        )
    };
    if length > cap {
        return Err(over());
    }
    let mut bytes = Vec::with_capacity(usize::try_from(length).unwrap_or(0));
    file.take(cap.saturating_add(1)).read_to_end(&mut bytes).map_err(|error| SdtError::io(format!("{shown} cannot be read: {error}")))?;
    if bytes.len() as u64 > cap {
        return Err(over());
    }
    Ok(bytes)
}

/// The first `n` bytes (fewer for a shorter file) of one plain file, opened as [`open_plain_file`] does.
///
/// # Errors
///
/// What [`open_plain_file`] returns, `sdt-io` when it cannot be read.
pub fn read_plain_prefix(path: &std::path::Path, expected: Option<u64>, n: usize) -> Result<Vec<u8>> {
    use std::io::Read;
    let (file, _) = open_plain_file(path, expected)?;
    let mut bytes = Vec::with_capacity(n);
    file.take(n as u64).read_to_end(&mut bytes).map_err(|error| SdtError::io(format!("{} cannot be read: {error}", path.display())))?;
    Ok(bytes)
}

#[cfg(test)]
#[path = "source_test.rs"]
mod tests;
