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

    /// Makes an empty folder for one test below `target` of this checkout: `Scratch::for_test("wrapper")` in the process 4711 is
    /// `target/azci-tests/wrapper-4711`. What a failed test left under that name is removed first.
    pub fn for_test(name: &str) -> Scratch {
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
        let path = checkout.join("target/azci-tests").join(format!("{name}-{}", std::process::id()));
        if let Err(why) = fs::remove_dir_all(&path) {
            assert_eq!(why.kind(), std::io::ErrorKind::NotFound, "{}: {why}", path.display());
        }
        fs::create_dir_all(&path).unwrap();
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

/// A lock that a child keeps after its holder was killed: a thread starts a child while another thread holds the lock, and the child
/// holds the open file from the fork until its exec. The child waits ahead of its exec until `release`.
#[cfg(unix)]
pub struct Kept {
    release: std::io::PipeWriter,
    starter: std::thread::JoinHandle<bool>,
}

#[cfg(unix)]
impl Kept {
    /// Takes the lock on `path`, starts the child with the open file, and closes the file when the child waits ahead of its exec. It does not
    /// unlock it, as a killed holder does not either.
    pub fn lock(path: &Path) -> Kept {
        use std::{
            io::{Read, Write},
            os::unix::process::CommandExt,
        };
        let held = crate::private::options_for_lock(path).unwrap();
        held.try_lock().unwrap();
        let (mut told, mut tell) = std::io::pipe().unwrap();
        let (mut waits, release) = std::io::pipe().unwrap();
        let starter = std::thread::spawn(move || {
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            command.arg("--list").stdout(std::process::Stdio::null());
            // SAFETY: the closure runs in the child ahead of the program and calls write and read only.
            unsafe {
                command.pre_exec(move || {
                    tell.write_all(b"x")?;
                    waits.read_exact(&mut [0u8])
                });
            }
            command.status().unwrap().success()
        });
        told.read_exact(&mut [0u8]).unwrap();
        drop(held);
        Kept { release, starter }
    }

    /// Lets the child go on to its exec, which closes the open file and frees the lock: whether the child ended well.
    pub fn release(mut self) -> bool {
        use std::io::Write;
        self.release.write_all(b"x").unwrap();
        self.starter.join().unwrap()
    }

    /// Lets the child go on after `pause`, in a thread of its own: whether the child ended well.
    pub fn release_after(self, pause: std::time::Duration) -> std::thread::JoinHandle<bool> {
        std::thread::spawn(move || {
            std::thread::sleep(pause);
            self.release()
        })
    }
}

/// Writes the program `text` to `path` and makes it executable. A thread that starts a child holds every open file of the process in
/// the child from the fork until the exec, and an exec of a file that a child still holds open for writing fails with "Text file
/// busy". The writing happens in a process of its own, so the program is open for writing only in that process, which has ended when the
/// function returns, and the program runs at once whatever the other threads of the test start.
#[cfg(unix)]
pub fn write_exe(path: &Path, text: &str) -> Result<(), String> {
    use std::{io::Write, os::unix::fs::PermissionsExt, process::{Command, Stdio}};
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut writer = Command::new("sh").arg("-c").arg("cat > \"$1\"").arg("sh").arg(path).stdin(Stdio::piped()).spawn().map_err(failed)?;
    let sent = writer.stdin.take().ok_or_else(|| format!("{}: the writer lacks a pipe", path.display()))?.write_all(text.as_bytes());
    let status = writer.wait().map_err(failed)?;
    sent.map_err(failed)?;
    if !status.success() {
        return Err(format!("{}: the writer ended with {status}", path.display()));
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).map_err(failed)
}
