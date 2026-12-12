//! Uploads of a local file that must hold the bytes a scan named: a sync names a blob by the
//! BLAKE3 of its file, so an upload of a file that changed since - before it starts, while its
//! parts go up, or between a dropped connection and the resumed upload - must never complete
//! ([`crate::Drive::put_file_checked`]).

use std::{
    fs::{File, Metadata},
    io::{self, Read},
    path::Path,
    time::UNIX_EPOCH,
};

use azul_crypto::hash::{blake3_256, Blake3Hasher};

use crate::beneath::{BeneathError, FileId, Root};

/// The BLAKE3-256 of `bytes` as 64 lowercase hex digits. The hash of a file and the names of lock
/// files, scratch folders and upload records are written this way. What is on disk keeps its name.
/// The hash comes from the hash role of `azlin-crypto`.
#[must_use]
pub(crate) fn blake3_hex(bytes: &[u8]) -> String {
    crate::meta::hex(&blake3_256(bytes))
}

/// What a local file must still be when its upload completes: what a scan found of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileCheck {
    /// Its bytes.
    pub size: u64,
    /// Its modification time, in nanoseconds since 1970 (0 when the system does not say).
    pub modified_ns: u64,
    /// The BLAKE3 of its bytes, lowercase hex: what the upload is named by.
    pub blake3: String,
    /// The device the scan found it on (0 when not known): with `ino`, which file it is
    /// ([`FileCheck::id`]). A file at the same path with the same size and time is still another
    /// file when they differ - a copy put in its place, or a folder on its way swapped for a link
    /// ([`open_checked`]).
    pub dev: u64,
    /// Its inode on that device (0 when not known: then it is no identity, and the size and the
    /// time are compared and the upload's hash of the bytes decides).
    pub ino: u64,
}

impl FileCheck {
    /// Which file the scan found it was; unknown when the scan gave no inode (`ino` 0).
    #[must_use]
    pub fn id(&self) -> FileId {
        FileId::new(self.dev, self.ino)
    }

    /// Whether `meta` is still the file the scan found: its size and its time. (The bytes are
    /// hashed again where an upload completes.)
    #[must_use]
    pub fn matches(&self, meta: &Metadata) -> bool {
        meta.len() == self.size && modified_ns(meta) == self.modified_ns
    }

    /// Whether `bytes` are the named ones.
    #[must_use]
    pub fn names(&self, bytes: &[u8]) -> bool {
        blake3_hex(bytes) == self.blake3
    }
}

/// Opens the file at `path` for a checked upload, once: the upload reads only this handle, so
/// a name swapped while it runs changes nothing it sends. The file is opened from its folder
/// through [`crate::beneath`]: a link as its last name is never followed, and a FIFO never
/// blocks the open. `None` when what is there is no regular file, or not the file `check`
/// describes (its size and time, and its device and inode when the check knows them).
///
/// # Errors
///
/// When it cannot be opened (gone: not found).
pub fn open_checked(path: &Path, check: &FileCheck) -> io::Result<Option<File>> {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return Ok(None);
    };
    let folder = match path.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    let opened = Root::open(folder)?
        .top()
        .and_then(|dir| dir.open_read(name));
    let (file, st) = match opened {
        Ok(found) => found,
        Err(BeneathError::Io(e)) => return Err(e),
        // A link, a FIFO, a device or a folder: nothing this upload reads.
        Err(_) => return Ok(None),
    };
    // Another file for certain is not the file. A scan that gave no identity (a system that
    // has none) leaves the size and the time to tell by, and the upload makes up for it: it
    // hashes the file as it reads it and refuses to complete when the bytes are not the named
    // ones. That is the only place where an unknown identity goes on (it never counts as the
    // same file where something is replaced or deleted).
    let same = st.size == check.size
        && st.mtime_ns == check.modified_ns
        && !check.id().same(&st.id()).is_different();
    Ok(same.then_some(file))
}

/// How a checked upload ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckedUpload {
    /// The object holds the file's bytes: how many.
    Sent(u64),
    /// The file is not the one the check describes (it changed): nothing was completed, and an
    /// upload under way was aborted.
    Changed,
}

/// The modification time of `meta` in nanoseconds since 1970 (0 when the system does not say).
#[must_use]
pub fn modified_ns(meta: &Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX))
}

/// The BLAKE3 of `file`, read in pieces from where it stands (its start, freshly opened).
///
/// # Errors
///
/// When it cannot be read.
pub fn hash_file(mut file: File) -> io::Result<String> {
    let mut hasher = Blake3Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(crate::meta::hex(&hasher.snapshot()));
        }
        hasher.update(&buf[..n]);
    }
}

/// A file read for a streamed upload, hashed as it is read: at its end a content that is not
/// the named one fails the read, so the upload stops before it completes, and
/// [`HashCheck::changed`] says why.
pub struct HashCheck<R> {
    inner: R,
    hasher: Blake3Hasher,
    expected: String,
    read: u64,
    ended: bool,
    changed: bool,
}

impl<R: Read> HashCheck<R> {
    pub fn new(inner: R, expected: &str) -> HashCheck<R> {
        HashCheck {
            inner,
            hasher: Blake3Hasher::new(),
            expected: expected.to_string(),
            read: 0,
            ended: false,
            changed: false,
        }
    }

    /// The content was not the named one.
    #[must_use]
    pub fn changed(&self) -> bool {
        self.changed
    }

    /// How many bytes were read so far. (Not `bytes`: that name is
    /// `Read::bytes`, which a call on an owned reader resolves to first.)
    #[must_use]
    pub fn bytes_read(&self) -> u64 {
        self.read
    }
}

impl<R: Read> Read for HashCheck<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let changed = || {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "the file changed while it was sent",
            )
        };
        if self.changed {
            return Err(changed());
        }
        if self.ended {
            return Ok(0);
        }
        let n = self.inner.read(buf)?;
        if n > 0 {
            self.hasher.update(&buf[..n]);
            self.read += n as u64;
            return Ok(n);
        }
        self.ended = true;
        if crate::meta::hex(&self.hasher.snapshot()) != self.expected {
            self.changed = true;
            return Err(changed());
        }
        Ok(0)
    }
}

#[cfg(test)]
#[path = "checked_hash_test.rs"]
mod checked_hash_test;
