//! How the bytes of a model arrive: a seam, so the rules of the store are tested without a network.

use std::path::Path;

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

/// The real transport: azul-layout's resumable download (windows of 1 MiB, a `Range` request each, a size limit).
#[cfg(feature = "http")]
#[derive(Debug, Clone, Copy)]
pub struct HttpFetch;

#[cfg(feature = "http")]
impl Fetch for HttpFetch {
    fn fetch(&self, file: &FileSpec, partial: &Path, progress: &dyn Fn(u64), cancel: &dyn Fn() -> bool) -> Result<(), FetchError> {
        use azul_layout::ranged_download::{download, Error, Request};
        download(&Request {
            url: file.url,
            headers: &[],
            partial_path: partial,
            // Not a byte more than the file: a server that sends more is refused.
            max_bytes: file.bytes,
            what: "an on-device AI model",
            progress: &|done, _total| progress(done),
            cancel,
        })
        .map(|_| ())
        .map_err(|error| match error {
            Error::Cancelled => FetchError::Cancelled,
            Error::Refused(why) => FetchError::Refused(why),
            Error::Failed(why) => FetchError::Failed(why),
        })
    }
}
