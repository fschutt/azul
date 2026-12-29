//! A folder for one test.

use std::path::{Path, PathBuf};

pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(what: &str) -> TempDir {
        let path = std::env::temp_dir().join(format!("azl-beneath-{what}-{}-{:x}", std::process::id(), crate::random_seed()));
        std::fs::create_dir_all(&path).expect("a temporary folder");
        TempDir(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // the test has said its result; what cannot be removed stays in the temporary folder of the system
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
