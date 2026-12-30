//! Files that more than one process reads and writes: a lock that processes take turns on, and a write that a reader sees whole.

use std::{fs, io::{Read, Write}, path::{Path, PathBuf}, time::{Duration, Instant}};

/// The most seconds a process waits for a lock.
const MOST_LOCK_WAIT_S: u64 = 10;
/// The pause between two tries on a lock that another holder has.
const LOCK_POLL: Duration = Duration::from_millis(10);
/// How long a process that takes one lock to learn whether another holder runs waits for it: more than the moment in which a child
/// that a killed holder was starting keeps the open file.
pub const LOCK_GRACE: Duration = Duration::from_millis(100);

fn name_of(file: &Path, fallback: &str) -> String {
    file.file_name().map_or_else(|| fallback.to_string(), |n| n.to_string_lossy().into_owned())
}

/// The value of the first line of `text` that reads `key=value`, as it stands after the `=`.
pub fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
}

/// The text of an error of a file call, with the path in front: `/a/b: No such file or directory (os error 2)`.
pub fn io_error(path: &Path, error: &std::io::Error) -> String {
    format!("{}: {error}", path.display())
}

/// The text of a file that holds at most `most` bytes. Only a regular file is read (a pipe or a device that reports a size of zero is
/// refused up front), and the read stops one byte past the limit, so a file that grows while it is read is stopped too.
pub fn read_text_capped(path: &Path, most: u64) -> Result<String, String> {
    read_text_capped_as(path, &path.display().to_string(), most)
}

/// [`read_text_capped`] with the name that its errors carry given: a path shown relative to a folder, for example.
pub fn read_text_capped_as(path: &Path, name: &str, most: u64) -> Result<String, String> {
    text_of(open_to_read(path).map_err(|e| format!("{name}: {e}"))?, name, most)
}

/// Opens a file for a reader who then looks at the open file, and not at the name again: a pipe does not hold the opening until somebody writes.
pub fn open_to_read(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK | libc::O_NOCTTY);
    options.open(path)
}

/// The text of an open file, as [`read_text_capped_as`] gives it.
pub fn text_of(file: fs::File, name: &str, most: u64) -> Result<String, String> {
    let meta = file.metadata().map_err(|e| format!("{name}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("{name}: not a regular file"));
    }
    let too_large = || format!("{name}: larger than {} MiB", most >> 20);
    if meta.len() > most {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    file.take(most + 1).read_to_end(&mut bytes).map_err(|e| format!("{name}: {e}"))?;
    if bytes.len() as u64 > most {
        return Err(too_large());
    }
    String::from_utf8(bytes).map_err(|_| format!("{name}: not text (UTF-8)"))
}

/// The text of the file `name` of the checkout `root`, of at most `most` bytes; `None` when it has none. Whoever wrote the checkout chooses its
/// links, so none is followed that could lead to another file of this machine. The error does not repeat the name.
pub fn read_inside(root: &Path, name: &str, most: u64) -> Result<Option<String>, String> {
    let path = root.join(name);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Err("it is a link or a folder, and not a file".to_string()),
        Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => return Ok(None),
        Err(e) => return Err(e.to_string()),
    }
    // a folder on the way may be a link that leads out of the checkout
    let real = |path: &Path| path.canonicalize().map_err(|e| e.to_string());
    if !real(&path)?.starts_with(real(root)?) {
        return Err("it lies outside of the checkout".to_string());
    }
    read_text_capped_as(&path, name, most).map(Some).map_err(|why| why.strip_prefix(&format!("{name}: ")).unwrap_or(&why).to_string())
}

/// The bytes of a file of at most `most` bytes.
pub fn read_capped(path: &Path, most: usize) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path).map_err(|e| io_error(path, &e))?;
    let mut bytes = Vec::new();
    file.take(most as u64 + 1).read_to_end(&mut bytes).map_err(|e| io_error(path, &e))?;
    if bytes.len() > most {
        return Err(format!("{} is larger than {most} bytes", path.display()));
    }
    Ok(bytes)
}

/// Whether two files hold the same bytes. Each is read up to the first difference.
pub fn same_bytes(one: &Path, other: &Path) -> std::io::Result<bool> {
    let (mut a, mut b) = (fs::File::open(one)?, fs::File::open(other)?);
    let (mut left, mut right) = (vec![0u8; 64 << 10], vec![0u8; 64 << 10]);
    loop {
        let read = a.read(&mut left)?;
        if read == 0 {
            return Ok(b.read(&mut right[..1])? == 0);
        }
        // the second one may have become shorter meanwhile: that is another file
        match b.read_exact(&mut right[..read]) {
            Ok(()) if left[..read] == right[..read] => {}
            Ok(()) => return Ok(false),
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
            Err(e) => return Err(e),
        }
    }
}

/// The lock on a file, held until this is dropped. The system drops it with the process, however it ends.
#[derive(Debug)]
pub struct Lock(fs::File);

impl Lock {
    /// A second handle on the locked file, for a program that keeps the lock when this process ends without dropping it. Example: the guard of a job on a
    /// Mac ends the programs of the job after azci was killed, and the next job waits for that. When this is dropped the lock is free for both.
    pub fn handle(&self) -> std::io::Result<fs::File> {
        self.0.try_clone()
    }
}

impl Drop for Lock {
    /// Unlocks the file, and does not leave that to its closing: a program that another thread starts at this moment has a copy of every open file from
    /// the fork until its exec, and a lock stays with the last copy. Whoever asks for the lock again at once would hear that another holder has it.
    fn drop(&mut self) {
        // drop: without it the lock ends when the file is closed, which is next
        let _ = self.0.unlock();
    }
}

/// Takes the lock on the file at `path`, which is made with mode 0600 when it is missing: `None` when another holder has it.
pub fn lock_file(path: &Path) -> Result<Option<Lock>, String> {
    let file = crate::private::options_for_lock(path).map_err(|e| io_error(path, &e))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(Lock(file))),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(io_error(path, &e)),
    }
}

/// Takes the lock on the file at `path` like `lock_file`, and tries again every few milliseconds while another holder has it: `None`
/// when `wait` is over. A holder that was killed can still be seen for a moment: a child that it was starting keeps the open file, and
/// the lock with it, until the exec closes the file.
pub fn lock_file_for(path: &Path, wait: Duration) -> Result<Option<Lock>, String> {
    let began = Instant::now();
    loop {
        if let Some(file) = lock_file(path)? {
            return Ok(Some(file));
        }
        if began.elapsed() >= wait {
            return Ok(None);
        }
        std::thread::sleep(LOCK_POLL);
    }
}

/// Runs `work` while this process holds the lock `<file>.lock`. Processes of one node that read a counter, change it and write it
/// take turns, so a change is counted once. The system drops the lock with the process, however it ends.
pub fn locked<T>(file: &Path, work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let lock_path = file.with_file_name(format!("{}.lock", name_of(file, "counter")));
    if let Some(parent) = lock_path.parent() {
        crate::private::make_folder(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let wait = Duration::from_secs(MOST_LOCK_WAIT_S);
    let _held = lock_file_for(&lock_path, wait)?.ok_or_else(|| format!("{}: held by another process for {MOST_LOCK_WAIT_S} s", lock_path.display()))?;
    work()
}

/// Appends `line` (with its line break) to the log at `path`, in one write, so that processes that log together keep each other's lines
/// whole. A log over `most` bytes is moved to `<name>.1` first. Processes that find the log over the limit at the same time take turns on
/// the lock `<name>.lock`, and the second one finds the new small log and leaves it: the log is moved once. A new log has mode 0600 and a
/// new folder for it mode 0700, whatever the umask is.
pub fn append_rotating(path: &Path, line: &str, most: u64) {
    if let Some(parent) = path.parent() {
        let _ = crate::private::make_folder(parent);
    }
    let over = || fs::metadata(path).is_ok_and(|m| m.len() > most);
    if over() {
        let moved = path.with_file_name(format!("{}.1", name_of(path, "log")));
        let _ = locked(path, || {
            if over() {
                fs::rename(path, &moved).map_err(|e| io_error(path, &e))?;
            }
            Ok(())
        });
    }
    if let Ok(mut file) = crate::private::append(path) {
        let _ = file.write_all(line.as_bytes());
    }
}

/// The part file of `file`: a name of this thread alone, so that each of two threads that write one file keeps its own part.
fn part_of(file: &Path) -> PathBuf {
    let thread: String = format!("{:?}", std::thread::current().id()).chars().filter(char::is_ascii_digit).collect();
    file.with_file_name(format!(".{}.{}.{thread}.part", name_of(file, "file"), std::process::id()))
}

/// The part file with the bytes in it (mode 0600 from the first byte), renamed over `file`. A part that fails to be whole is removed.
fn put(file: &Path, bytes: &[u8], sync: bool) -> Result<(), String> {
    let part = part_of(file);
    let _ = fs::remove_file(&part);
    let done = (|| {
        let mut part_file = crate::private::create_new(&part)?;
        part_file.write_all(bytes)?;
        if sync {
            part_file.sync_all()?;
        }
        drop(part_file);
        fs::rename(&part, file)
    })();
    done.map_err(|e| {
        let _ = fs::remove_file(&part);
        io_error(file, &e)
    })
}

/// Writes `bytes` to `file` whole: a part file with mode 0600, renamed over it, so a reader sees the old bytes or the new ones. The
/// folder of `file` is there. An error names `file`.
pub fn write_whole(file: &Path, bytes: impl AsRef<[u8]>) -> Result<(), String> {
    put(file, bytes.as_ref(), false)
}

/// [`write_whole`] for a file that must survive a crash of the machine (a key, a serial, a hand-over record): the folder is made when
/// it is missing (mode 0700, whatever the umask is) and the bytes are on the disk when the rename happens.
pub fn write_private(file: &Path, bytes: impl AsRef<[u8]>) -> Result<(), String> {
    let parent = file.parent().ok_or_else(|| format!("{}: no folder", file.display()))?;
    crate::private::make_folder(parent).map_err(|e| io_error(parent, &e))?;
    put(file, bytes.as_ref(), true)
}

#[cfg(test)]
#[path = "fsio_test.rs"]
mod tests;
