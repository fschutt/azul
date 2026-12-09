//! Helpers of the tests: a temporary folder that removes itself and a way to write a tree of files.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub struct TempDir {
    pub path: PathBuf,
}

impl TempDir {
    /// A new empty folder below the system's temporary folder. `name` says which test it is for.
    pub fn new(name: &str) -> TempDir {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let path = std::env::temp_dir().join(format!("azul-codeindex-{}-{}-{}", name, std::process::id(), nanos));
        std::fs::create_dir_all(&path).expect("create the temporary folder");
        let path = std::fs::canonicalize(&path).unwrap_or(path);
        TempDir { path }
    }

    pub fn join(&self, rel: &str) -> PathBuf {
        self.path.join(rel)
    }

    /// Writes a file (and its folders) below the folder.
    pub fn write(&self, rel: &str, text: &str) -> PathBuf {
        let p = self.path.join(rel);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).expect("create folders");
        }
        std::fs::write(&p, text).expect("write the file");
        p
    }

    pub fn write_bytes(&self, rel: &str, bytes: &[u8]) -> PathBuf {
        let p = self.path.join(rel);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).expect("create folders");
        }
        std::fs::write(&p, bytes).expect("write the file");
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

pub fn exists(p: &Path) -> bool {
    p.exists()
}
