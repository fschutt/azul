//! Files that more than one process reads and writes: a lock that processes take turns on, and a write that a reader sees whole.

use std::{fs, path::Path, time::{Duration, Instant}};

/// The most seconds a process waits for a lock.
const MOST_LOCK_WAIT_S: u64 = 10;

fn name_of(file: &Path, fallback: &str) -> String {
    file.file_name().map_or_else(|| fallback.to_string(), |n| n.to_string_lossy().into_owned())
}

/// The text of an error of a file call, with the path in front: `/a/b: No such file or directory (os error 2)`.
pub fn io_error(path: &Path, error: &std::io::Error) -> String {
    format!("{}: {error}", path.display())
}

/// Runs `work` while this process holds the lock `<file>.lock`. Processes of one node that read a counter, change it and write it
/// take turns, so a change is counted once. The system drops the lock with the process, however it ends.
pub fn locked<T>(file: &Path, work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let lock_path = file.with_file_name(format!("{}.lock", name_of(file, "counter")));
    if let Some(parent) = lock_path.parent() {
        crate::private::make_folder(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let lock = crate::private::options_for_lock(&lock_path).map_err(|e| format!("{}: {e}", lock_path.display()))?;
    let began = Instant::now();
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) if began.elapsed().as_secs() < MOST_LOCK_WAIT_S => std::thread::sleep(Duration::from_millis(10)),
            Err(fs::TryLockError::WouldBlock) => return Err(format!("{}: held by another process for {MOST_LOCK_WAIT_S} s", lock_path.display())),
            Err(fs::TryLockError::Error(e)) => return Err(format!("{}: {e}", lock_path.display())),
        }
    }
    work()
}

/// Writes `text` to `file` whole: a file of its own with mode 0600, renamed over it, so a reader sees the old text or the new one.
pub fn write_whole(file: &Path, text: &str) -> Result<(), String> {
    let part = file.with_file_name(format!("{}.{}.part", name_of(file, "file"), std::process::id()));
    crate::private::write(&part, text).and_then(|()| fs::rename(&part, file)).map_err(|e| format!("{}: {e}", file.display()))
}

#[cfg(test)]
#[path = "fsio_test.rs"]
mod tests;
