//! [`DocumentTree`] over azul's `Documents`, for the apps.
//!
//! `Documents` is what `CallbackInfo::documents()` hands out: the files and folders the person owns, by locator (a path on a desktop, a
//! `content://` document of a folder Android granted, a folder iOS granted). Take the handle in a callback, make an
//! [`AzulDocuments`] of it, and give a [`azul_storage::saf::SafDrive`] the locator of a granted folder (a `Place` of `Documents::places()`):
//! the folder is a [`azul_storage::Drive`] like any other.
//!
//! Every call blocks until the platform answers (a cloud provider takes seconds): call the drive from an azul `Thread`, never from a
//! UI callback.

use azul::{
    error::DocumentError,
    file::{DocumentEntry, Documents},
};

use azul_storage::saf::{DocumentTree, TreeEntry, TreeError};

/// The documents of the platform as a [`DocumentTree`].
pub struct AzulDocuments {
    documents: Documents,
}

// SAFETY: a `Documents` handle is one pointer to a backend that is `Send + Sync` behind an `Arc` (every clone shares it), and every
// call through it goes to that backend, which guards its own state; the handle is made to be moved to a worker thread.
unsafe impl Send for AzulDocuments {}
// SAFETY: see `Send` above: the calls of two threads reach the same shared backend.
unsafe impl Sync for AzulDocuments {}

impl AzulDocuments {
    /// The tree of `documents` (a clone of the handle the callback gave: every clone shares the backend).
    #[must_use]
    pub fn new(documents: Documents) -> Self {
        Self { documents }
    }
}

fn entry_of(entry: &DocumentEntry) -> TreeEntry {
    TreeEntry {
        locator: entry.uri.as_str().to_string(),
        name: entry.name.as_str().to_string(),
        is_dir: entry.is_dir,
        size: entry.size.into_option(),
        modified_ms: entry.modified_ms.into_option(),
        mime: entry.mime.as_str().to_string(),
    }
}

fn error_of(error: DocumentError) -> TreeError {
    match error {
        DocumentError::NotFound(what) => TreeError::NotFound(what.as_str().to_string()),
        DocumentError::Denied(what) => TreeError::Denied(what.as_str().to_string()),
        DocumentError::TimedOut(what) => TreeError::TimedOut(what.as_str().to_string()),
        DocumentError::Unsupported(what) => TreeError::Unsupported(what.as_str().to_string()),
        DocumentError::Exists(what) => TreeError::Exists(what.as_str().to_string()),
        DocumentError::NotADirectory(what) => TreeError::NotADirectory(what.as_str().to_string()),
        DocumentError::Cancelled => TreeError::Cancelled,
        DocumentError::Failed(what) => TreeError::Failed(what.as_str().to_string()),
    }
}

impl DocumentTree for AzulDocuments {
    fn children(&self, folder: &str) -> Result<Vec<TreeEntry>, TreeError> {
        self.documents
            .children(folder)
            .into_result()
            .map(|entries| entries.as_ref().iter().map(entry_of).collect())
            .map_err(error_of)
    }

    fn stat(&self, locator: &str) -> Result<TreeEntry, TreeError> {
        self.documents.stat(locator).into_result().map(|entry| entry_of(&entry)).map_err(error_of)
    }

    fn read(&self, locator: &str, offset: u64, len: u64) -> Result<Vec<u8>, TreeError> {
        self.documents
            .read(locator, offset, len)
            .into_result()
            .map(|bytes| bytes.as_ref().to_vec())
            .map_err(error_of)
    }

    fn write(&self, locator: &str, bytes: &[u8]) -> Result<TreeEntry, TreeError> {
        self.documents.write(locator, bytes.to_vec()).into_result().map(|entry| entry_of(&entry)).map_err(error_of)
    }

    fn create_file(&self, parent: &str, name: &str, mime: &str) -> Result<TreeEntry, TreeError> {
        self.documents.create_file(parent, name, mime).into_result().map(|entry| entry_of(&entry)).map_err(error_of)
    }

    fn create_dir(&self, parent: &str, name: &str) -> Result<TreeEntry, TreeError> {
        self.documents.create_dir(parent, name).into_result().map(|entry| entry_of(&entry)).map_err(error_of)
    }

    fn rename(&self, locator: &str, new_name: &str) -> Result<TreeEntry, TreeError> {
        self.documents.rename(locator, new_name).into_result().map(|entry| entry_of(&entry)).map_err(error_of)
    }

    fn remove(&self, locator: &str) -> Result<(), TreeError> {
        self.documents.remove(locator).into_result().map(|_| ()).map_err(error_of)
    }
}
