//! Safe file access in directories a less trusted process can write. init runs as root and reads
//! and answers what s3d (uid 1000) leaves in its own directories under `/run/azlin` (`next/`,
//! `config/`, `disks/`, logship's). Such a file may be a symlink to anything, a FIFO that blocks
//! the reader forever, `/dev/zero`, or huge.
//!
//! So every read here opens without following a symlink and without blocking, takes only a regular
//! file, and reads at most `cap` bytes. Every write creates a new file after unlinking whatever was
//! there, so nothing planted is written through.

use std::io::{self, Read, Write};
use std::path::Path;

/// `flags` as the `i32` that `OpenOptionsExt::custom_flags` takes. The open flags are bit masks
/// below bit 31, so the cast keeps every bit.
#[cfg(unix)]
pub fn open_flags(flags: rustix::fs::OFlags) -> i32 {
    flags.bits() as i32
}

fn refused(path: &Path, why: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("{}: {why}", path.display()),
    )
}

/// Opens `path` for reading if it is a regular file: a symlink at the last component is refused
/// (`O_NOFOLLOW`), and a FIFO opens without waiting for a writer (`O_NONBLOCK`) and is then refused
/// with every other kind of file.
pub fn open_regular(path: &Path) -> io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(open_flags(OFlags::NOFOLLOW | OFlags::NONBLOCK));
    }
    let f = o.open(path)?;
    if !f.metadata()?.file_type().is_file() {
        return Err(refused(path, "not a regular file"));
    }
    Ok(f)
}

/// The bytes of the regular file at `path`, at most `cap` of them (a longer file is an error).
pub fn read_regular(path: &Path, cap: u64) -> io::Result<Vec<u8>> {
    let f = open_regular(path)?;
    let len = f.metadata()?.len();
    if len > cap {
        return Err(refused(path, &format!("{len} bytes, more than {cap}")));
    }
    let mut out = Vec::new();
    // the file may grow after the check: read one byte past the cap to notice
    f.take(cap.saturating_add(1)).read_to_end(&mut out)?;
    if out.len() as u64 > cap {
        return Err(refused(path, &format!("more than {cap} bytes")));
    }
    Ok(out)
}

/// [`read_regular`] as UTF-8.
pub fn read_regular_string(path: &Path, cap: u64) -> io::Result<String> {
    let bytes = read_regular(path, cap)?;
    String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// A new file at `path` (mode 0644): whatever entry was there is unlinked first (a symlink is
/// unlinked, not followed), and the create fails rather than follow an entry that appeared in
/// between (`O_CREAT|O_EXCL|O_NOFOLLOW`).
pub fn create_new_file(path: &Path) -> io::Result<std::fs::File> {
    create_new_file_mode(path, 0o644)
}

/// [`create_new_file`] with the permission bits `mode` (Unix; ignored elsewhere).
pub fn create_new_file_mode(path: &Path, mode: u32) -> io::Result<std::fs::File> {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(mode)
            .custom_flags(open_flags(rustix::fs::OFlags::NOFOLLOW));
    }
    #[cfg(not(unix))]
    let _ = mode;
    o.open(path)
}

/// Writes `body` into a new file at `path` ([`create_new_file`]).
pub fn create_new(path: &Path, body: &[u8]) -> io::Result<()> {
    let mut f = create_new_file(path)?;
    f.write_all(body)
}

/// `path` with `.new` after its file name (`limine.conf` -> `limine.conf.new`).
pub fn temp_beside(path: &Path) -> io::Result<std::path::PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| refused(path, "no file name"))?;
    let mut tmp = name.to_os_string();
    tmp.push(".new");
    Ok(path.with_file_name(tmp))
}

/// Replaces `path` with `body`: written to `<name>.new` ([`create_new_file`]), synced, and renamed
/// over `path`, so a reader sees the old file or the new one, never half of one.
pub fn write_atomic(path: &Path, body: &[u8]) -> io::Result<()> {
    write_atomic_mode(path, body, 0o644)
}

/// [`write_atomic`] with the permission bits `mode` from the start (a secret is never readable by
/// others, not even between the write and a chmod).
pub fn write_atomic_mode(path: &Path, body: &[u8], mode: u32) -> io::Result<()> {
    let tmp = temp_beside(path)?;
    let mut f = create_new_file_mode(&tmp, mode)?;
    f.write_all(body)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(&tmp, path)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn every_file_s3d_replaces_is_on_disk_before_its_rename() {
        // A rename over a file whose new bytes are still in the page cache leaves an empty file
        // after a power cut (XFS): the control cache, the remembered generations, the pins, the
        // release floor. A node then boots without what it trusted.
        let sources = [
            ("s3d/control.rs", include_str!("../s3d/control.rs")),
            (
                "s3d/release_floor.rs",
                include_str!("../s3d/release_floor.rs"),
            ),
            ("s3d/repair.rs", include_str!("../s3d/repair.rs")),
            ("util/dns.rs", include_str!("dns.rs")),
        ];
        for (name, src) in sources {
            let code = src.split("#[cfg(test)]").next().unwrap_or(src);
            let flat: String = code.split_whitespace().collect();
            assert!(
                !flat.contains("std::fs::rename(&tmp"),
                "{name} renames a temporary file it did not sync: use safe_fs::write_atomic"
            );
        }
    }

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
