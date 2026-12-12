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
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let base = format!("azlin-deliver-{}-{stamp}-{name}", std::process::id());
        // `create_dir` is atomic: a test that starts in the same instant and has the same name gets
        // the next free name, never a folder another test is writing in.
        let mut n = 0u32;
        loop {
            let leaf = if n == 0 {
                base.clone()
            } else {
                format!("{base}-{n}")
            };
            let path = std::env::temp_dir().join(leaf);
            match std::fs::create_dir(&path) {
                Ok(()) => return TestDir { path },
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
                Err(e) => panic!("the test folder cannot be made: {e}"),
            }
        }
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
