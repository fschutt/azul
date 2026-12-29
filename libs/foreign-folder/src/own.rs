//! A folder of ours in the folder for temporary files. It is new, only this user can read it, and it goes with its value.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Counts the folders of this process.
static NUMBER: AtomicU64 = AtomicU64::new(0);
/// How often a name is looked for that nobody has.
const TRIES: usize = 100;
/// A folder of this age was left by a program that was ended.
const LEFT: Duration = Duration::from_secs(2 * 24 * 60 * 60);

/// A new folder. Its content goes with this value.
#[derive(Debug)]
pub struct OwnFolder(PathBuf);

/// The end of a name that is most likely free: the same process number comes again after a while, in a container soon.
fn unused() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |at| at.as_nanos());
    format!("{}-{nanos}-{}", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed))
}

/// Takes away the folders that a program left which was ended.
fn sweep(place: &Path, start: &str) {
    for entry in fs::read_dir(place).into_iter().flatten().flatten().filter(|entry| entry.file_name().to_string_lossy().starts_with(start)) {
        let is_old = entry.metadata().is_ok_and(|meta| meta.is_dir() && meta.modified().is_ok_and(|at| at.elapsed().is_ok_and(|age| age > LEFT)));
        if is_old {
            // drop: it can be the folder of another user, and nothing waits for the room
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

impl OwnFolder {
    /// Makes one whose name begins with `start`.
    pub fn new(start: &'static str) -> io::Result<OwnFolder> {
        let place = std::path::absolute(std::env::temp_dir())?;
        for _ in 0..TRIES {
            let folder = place.join(format!("{start}{}", unused()));
            let mut maker = fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut maker, 0o700);
            // one that is there is not taken: it can be the work of somebody else
            match maker.create(&folder) {
                Ok(()) => {
                    // the first one of this process
                    if NUMBER.load(Ordering::Relaxed) == 1 {
                        sweep(&place, start);
                    }
                    return Ok(OwnFolder(folder));
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::from(io::ErrorKind::AlreadyExists))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Writes a file in it.
    pub fn write(&self, name: &str, text: impl AsRef<[u8]>) -> io::Result<()> {
        fs::write(self.0.join(name), text)
    }
}

impl Drop for OwnFolder {
    fn drop(&mut self) {
        // drop: links in it are taken away and not followed, and what stays is a few lines in the folder for temporary files
        let _ = fs::remove_dir_all(&self.0);
    }
}
