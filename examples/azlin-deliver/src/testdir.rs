//! A folder for one test, removed when the test ends. Tests only.

use std::path::{Path, PathBuf};

/// A fresh folder under the system's temporary folder, named after the test and this process.
pub struct TestDir {
    path: PathBuf,
}

impl TestDir {
    /// # Panics
    ///
    /// When the folder cannot be made: a test cannot go on.
    #[must_use]
    pub fn new(name: &str) -> TestDir {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let path = std::env::temp_dir().join(format!("azlin-deliver-{}-{stamp}-{name}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        TestDir { path }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// A path of this folder.
    #[must_use]
    pub fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}
