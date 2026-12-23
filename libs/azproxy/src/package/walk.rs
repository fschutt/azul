//! The walk over the files of a repository: the one of azlin-sdt, which AzDrive and the recognition of a framework use too.

pub use azlin_sdt::treewalk::*;

/// A folder for a test.
#[cfg(test)]
pub(crate) mod tests {
    use std::fs;

    use azul_storage::testing::TempDir;

    /// Writes `files` (path, text) under a new folder.
    pub(crate) fn fixture(what: &str, files: &[(&str, &str)]) -> TempDir {
        let dir = TempDir::new(what);
        for (path, text) in files {
            let at = dir.path().join(path);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            fs::write(at, text).unwrap();
        }
        dir
    }
}
