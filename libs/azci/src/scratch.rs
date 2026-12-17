//! The scratch folder of a test: the folder is removed when the test ends green and stays when the test fails, so the folders
//! that stay on disk are the ones of the tests that failed.

use std::{ffi::OsStr, fs, ops::{Deref, DerefMut}, path::{Path, PathBuf}};

/// A folder that one test made under `target`; the value reads as the path of the folder.
#[derive(Debug)]
pub struct Scratch(PathBuf);

impl Scratch {
    /// Takes the path of the folder that the test made or is about to make.
    pub fn new(path: PathBuf) -> Scratch {
        Scratch(path)
    }
}

impl Deref for Scratch {
    type Target = PathBuf;

    fn deref(&self) -> &PathBuf {
        &self.0
    }
}

/// A value that lives on top of a scratch folder: the folder goes with the value.
#[derive(Debug)]
pub struct Held<T> {
    value: T,
    _folder: Scratch,
}

impl<T> Held<T> {
    /// Keeps `folder` for as long as `value` lives.
    pub fn new(value: T, folder: Scratch) -> Held<T> {
        Held { value, _folder: folder }
    }
}

impl<T> Deref for Held<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> DerefMut for Held<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.value
    }
}

impl AsRef<Path> for Held<PathBuf> {
    fn as_ref(&self) -> &Path {
        &self.value
    }
}

impl AsRef<Path> for Scratch {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<OsStr> for Scratch {
    fn as_ref(&self) -> &OsStr {
        self.0.as_os_str()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            if fs::remove_dir_all(&self.0).is_err() {
                let _ = fs::remove_file(&self.0);
            }
        }
    }
}

#[cfg(test)]
#[path = "scratch_test.rs"]
mod tests;
