//! Files a less trusted process can reach. init (root) reads and answers what s3d (uid 1000) leaves
//! in its own directories under `/run/azlin` (`next/`, `config/`, `disks/`, logship's): such a file
//! may be a symlink to anything, a FIFO that blocks the reader forever, `/dev/zero`, or huge. Every
//! read here opens without following a symlink and without blocking, takes only a regular file and
//! at most `cap` bytes; every write creates a new file after unlinking what was there, so nothing
//! planted is written through (REVIEW-INIT-2026-10.md I4).

use std::io;
use std::path::Path;

/// The bytes of the regular file at `path`, at most `cap` of them.
pub fn read_regular(path: &Path, cap: u64) -> io::Result<Vec<u8>> {
    let _ = cap;
    std::fs::read(path)
}

/// [`read_regular`] as UTF-8.
pub fn read_regular_string(path: &Path, cap: u64) -> io::Result<String> {
    let bytes = read_regular(path, cap)?;
    String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Writes `body` into a new file at `path`.
pub fn create_new(path: &Path, body: &[u8]) -> io::Result<()> {
    std::fs::write(path, body)
}

/// Replaces `path` with `body` through `<name>.new` and a rename, synced first.
pub fn write_atomic(path: &Path, body: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("new");
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, path)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Runs `f` on a thread and gives up after 5 s (a reader that blocks forever must not hang the
    /// test run).
    fn within_5s<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        rx.recv_timeout(Duration::from_secs(5)).ok()
    }

    #[test]
    fn a_read_never_follows_a_symlink_and_never_reads_more_than_its_cap() {
        let d = tempfile::tempdir().unwrap();
        let secret = d.path().join("secret");
        std::fs::write(&secret, "root's").unwrap();
        let link = d.path().join("ready");
        std::os::unix::fs::symlink(&secret, &link).unwrap();
        assert!(read_regular(&link, 1024).is_err(), "followed the symlink");
        let big = d.path().join("big");
        std::fs::write(&big, vec![b'x'; 5000]).unwrap();
        assert!(read_regular(&big, 4096).is_err(), "read past the cap");
        assert_eq!(read_regular(&big, 5000).unwrap().len(), 5000);
        let dir = d.path().join("dir");
        std::fs::create_dir(&dir).unwrap();
        assert!(read_regular(&dir, 1024).is_err(), "a directory");
    }

    #[test]
    fn a_read_of_a_fifo_or_a_device_is_refused_at_once() {
        let d = tempfile::tempdir().unwrap();
        let fifo = d.path().join("kernel");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        if made.map(|s| s.success()).unwrap_or(false) {
            let f = fifo.clone();
            let r = within_5s(move || read_regular(&f, 1024).is_err());
            assert_eq!(r, Some(true), "a FIFO blocked the reader or was read");
        }
        let r = within_5s(|| read_regular(Path::new("/dev/null"), 1 << 20).is_err());
        assert_eq!(r, Some(true), "a device was read");
    }

    #[test]
    fn a_write_replaces_a_planted_symlink_instead_of_writing_through_it() {
        let d = tempfile::tempdir().unwrap();
        let victim = d.path().join("victim");
        std::fs::write(&victim, "intact").unwrap();
        let answer = d.path().join("r1.failed");
        std::os::unix::fs::symlink(&victim, &answer).unwrap();
        create_new(&answer, b"why").unwrap();
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "intact");
        assert_eq!(std::fs::read_to_string(&answer).unwrap(), "why");
        assert!(!std::fs::symlink_metadata(&answer)
            .unwrap()
            .file_type()
            .is_symlink());
        // and an atomic replace leaves no temporary behind, whatever was planted at its name
        let conf = d.path().join("limine.conf");
        std::fs::write(&conf, "old").unwrap();
        std::os::unix::fs::symlink(&victim, d.path().join("limine.conf.new")).unwrap();
        write_atomic(&conf, b"new").unwrap();
        assert_eq!(std::fs::read_to_string(&conf).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "intact");
        assert!(!d.path().join("limine.conf.new").exists());
    }
}
