//! How the bytes of a model arrive: a seam, so the rules of the store are tested without a network.

use std::{
    fs::{self, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

use crate::catalog::FileSpec;

/// Why a transport did not bring the whole file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    /// It was stopped; the partial file stays and the next call resumes it.
    Cancelled,
    /// The server or the size limit refused it; the partial file is gone.
    Refused(String),
    /// The transport or the disk failed; the partial file stays.
    Failed(String),
}

/// A way to bring one file. `partial` is resumed when it exists. `progress` gets the bytes of the file that are on disk.
/// `cancel` is asked between windows. No more than `file.bytes` bytes may arrive.
pub trait Fetch {
    /// # Errors
    ///
    /// [`FetchError`] when the file is not complete.
    fn fetch(&self, file: &FileSpec, partial: &Path, progress: &dyn Fn(u64), cancel: &dyn Fn() -> bool) -> Result<(), FetchError>;
}

/// A build with no way to the network: every fetch fails and says so.
#[derive(Debug, Clone, Copy)]
pub struct NoNetwork;

impl Fetch for NoNetwork {
    fn fetch(&self, _file: &FileSpec, _partial: &Path, _progress: &dyn Fn(u64), _cancel: &dyn Fn() -> bool) -> Result<(), FetchError> {
        Err(FetchError::Failed("this build has no HTTP client".to_string()))
    }
}

/// The bytes one read of [`CopyFetch`] takes.
const COPY_WINDOW: usize = 4 * 1024 * 1024;

/// Brings a file from a folder on this computer: an install without a network (a file made on this machine, a copy from another
/// computer). The store checks the size and the SHA-384 pin after the copy, as it does for a download: a file that is not the catalog's
/// is refused and removed. The folder holds the file under its catalog name.
#[derive(Debug, Clone, Copy)]
pub struct CopyFetch<'a> {
    pub dir: &'a Path,
}

fn failed(e: &std::io::Error) -> FetchError {
    FetchError::Failed(e.to_string())
}

impl Fetch for CopyFetch<'_> {
    fn fetch(&self, file: &FileSpec, partial: &Path, progress: &dyn Fn(u64), cancel: &dyn Fn() -> bool) -> Result<(), FetchError> {
        let source = self.dir.join(file.name);
        let size = fs::metadata(&source).map_err(|e| FetchError::Refused(format!("{}: {e}", source.display())))?.len();
        if size != file.bytes {
            return Err(FetchError::Refused(format!("{} has {size} bytes, the catalog says {}", source.display(), file.bytes)));
        }
        // A partial file longer than the file starts again; a shorter one is resumed.
        let have = fs::metadata(partial).map_or(0, |m| m.len());
        let have = if have > file.bytes { 0 } else { have };
        let mut from = fs::File::open(&source).map_err(|e| failed(&e))?;
        from.seek(SeekFrom::Start(have)).map_err(|e| failed(&e))?;
        let mut to = OpenOptions::new().create(true).write(true).truncate(have == 0).open(partial).map_err(|e| failed(&e))?;
        to.seek(SeekFrom::Start(have)).map_err(|e| failed(&e))?;
        let mut done = have;
        let mut window = vec![0u8; COPY_WINDOW];
        while done < file.bytes {
            if cancel() {
                return Err(FetchError::Cancelled);
            }
            let n = from.read(&mut window).map_err(|e| failed(&e))?;
            if n == 0 {
                return Err(FetchError::Failed(format!("{} ended after {done} bytes", source.display())));
            }
            // Not a byte more than the catalog's size is written.
            let n = n.min(usize::try_from(file.bytes - done).unwrap_or(usize::MAX));
            to.write_all(&window[..n]).map_err(|e| failed(&e))?;
            done += n as u64;
            progress(done);
        }
        to.flush().map_err(|e| failed(&e))
    }
}

#[cfg(test)]
#[path = "copy_fetch_test.rs"]
mod copy_fetch_test;
