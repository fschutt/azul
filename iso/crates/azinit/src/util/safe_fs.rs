//! Safe file access in directories a less trusted process can write. init runs as root and reads
//! and answers what s3d (uid 1000) leaves in its own directories under `/run/azlin` (`next/`,
//! `config/`, `disks/`, logship's). Such a file may be a symlink to anything, a FIFO that blocks
//! the reader forever, `/dev/zero`, or huge.
//!
//! So every read here opens without following a symlink and without blocking, takes only a regular
//! file, and reads at most `cap` bytes. Where the folders on the way are not to be trusted either, as
//! in a git repository that others push to, [`open_beneath`] follows no link in any of them. Every write creates a new file after unlinking whatever was
//! there, so nothing planted is written through (a whole replace goes through
//! [`super::durable::DurableFile`], which builds on [`create_new_file_mode`]).

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::path::{Component, Path};

use azlin_proto::units::ByteSize;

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
    all_of(open_regular(path)?, path, ByteSize::new(cap))
}

/// All bytes of the open file `f`, at most `cap`; `path` names it in the error.
fn all_of(f: std::fs::File, path: &Path, cap: ByteSize) -> io::Result<Vec<u8>> {
    let cap = cap.get();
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

/// The folders and the file name of `rel`, a path that goes only down: `trial/a.age` is `trial` and
/// `a.age`. `../a.age`, `/etc/passwd` and an empty path are refused.
pub fn names_beneath(rel: &Path) -> io::Result<Vec<&OsStr>> {
    let mut names = Vec::new();
    for part in rel.components() {
        match part {
            Component::Normal(name) => names.push(name),
            Component::Prefix(_)
            | Component::RootDir
            | Component::CurDir
            | Component::ParentDir => return Err(refused(rel, "leaves its folder")),
        }
    }
    if names.is_empty() {
        return Err(refused(rel, "names no file"));
    }
    Ok(names)
}

/// Opens the regular file `rel` below the folder `root` for reading and follows no link on the way
/// down. Example: in a repository that others push to, `live` can be a link to the folder
/// `/home/op/old`, or `live/a.age` one to the file `/home/op/key`. Both are refused;
/// [`open_regular`] refuses the second alone. `root` itself may be a link: the caller chose it.
///
/// Each folder is opened from the one above it, so a folder that is replaced by a link in between
/// changes nothing. A name that is not there keeps the kind `NotFound`.
#[cfg(unix)]
pub fn open_beneath(root: &Path, rel: &Path) -> io::Result<std::fs::File> {
    use rustix::fs::{Mode, OFlags};
    use rustix::io::Errno;
    let named = |e: Errno| match e {
        Errno::LOOP | Errno::NOTDIR => refused(rel, "a link or no folder on the way to the file"),
        e => e.into(),
    };
    let folder = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let mut names = names_beneath(rel)?;
    let file = names.pop().ok_or_else(|| refused(rel, "names no file"))?;
    let mut at = rustix::fs::open(root, folder, Mode::empty())?;
    for name in names {
        at = rustix::fs::openat(&at, name, folder | OFlags::NOFOLLOW, Mode::empty())
            .map_err(named)?;
    }
    // NONBLOCK: a FIFO opens at once, and is refused below
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let f =
        std::fs::File::from(rustix::fs::openat(&at, file, flags, Mode::empty()).map_err(named)?);
    if !f.metadata()?.file_type().is_file() {
        return Err(refused(rel, "not a regular file"));
    }
    Ok(f)
}

/// Opens the regular file `rel` below the folder `root` for reading and follows no link on the way
/// down. Without a call that opens from an open folder, each folder is looked at before the file
/// is opened: this holds against links that are there, as a `git pull` leaves them, not against a
/// program that puts one there in between.
#[cfg(not(unix))]
pub fn open_beneath(root: &Path, rel: &Path) -> io::Result<std::fs::File> {
    let mut at = root.to_path_buf();
    for name in names_beneath(rel)? {
        at.push(name);
        if std::fs::symlink_metadata(&at)?.file_type().is_symlink() {
            return Err(refused(rel, "a link or no folder on the way to the file"));
        }
    }
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT: a link is opened itself, and is then no regular file
        o.custom_flags(0x0020_0000);
    }
    let f = o.open(&at)?;
    if !f.metadata()?.file_type().is_file() {
        return Err(refused(rel, "not a regular file"));
    }
    Ok(f)
}

/// The bytes of the regular file `rel` below `root` ([`open_beneath`]), at most `cap` of them.
pub fn read_beneath(root: &Path, rel: &Path, cap: ByteSize) -> io::Result<Vec<u8>> {
    all_of(open_beneath(root, rel)?, rel, cap)
}

/// [`read_regular`] as UTF-8.
pub fn read_regular_string(path: &Path, cap: u64) -> io::Result<String> {
    let bytes = read_regular(path, cap)?;
    String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// The first line of a text attribute of the kernel (a sysfs or procfs file: a partition's
/// `partition`, `start` and `size`, an interface's `ifindex`), without its newline. At most `cap`
/// bytes of the file are read, and a first line that does not end within them is an error.
///
/// These are regular files, but what `stat` says of their length is not their length: sysfs reports
/// every text attribute as one page (4096 bytes) whatever it holds - a two-byte `ifindex` is 4096
/// to `stat` - and procfs reports 0. [`read_regular`] refuses a file whose `st_size` is over its
/// cap, so over any cap under 4096 it refuses every sysfs file there is (X-DELTA-NODE-INIT-1: the
/// booted ESP was never found). This reader never asks for the size: it reads from the start, stops
/// at the first newline or at `cap` bytes, and so reads the same whether the length `stat` gives is
/// 0, the real one or a page. The open is [`open_regular`]'s: no symlink at the last component,
/// no waiting for a writer, regular files only.
pub fn read_attr_line(path: &Path, cap: ByteSize) -> io::Result<String> {
    first_line_of(open_regular(path)?, path, cap)
}

/// [`read_attr_line`] of the already opened `file`.
fn first_line_of(file: impl Read, path: &Path, cap: ByteSize) -> io::Result<String> {
    let mut bytes = Vec::new();
    file.take(cap.get()).read_to_end(&mut bytes)?;
    match bytes.iter().position(|b| *b == b'\n') {
        Some(end) => bytes.truncate(end),
        // the whole file is shorter than the cap and ends without a newline: that is the line
        None if ByteSize::of_len(bytes.len()) < cap => {}
        None => {
            return Err(refused(
                path,
                &format!("the first line does not end within {} bytes", cap.get()),
            ))
        }
    }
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

    /// A link anywhere below the root is refused, also one whose target lies in the root; the root
    /// itself may be one. What is not there stays `NotFound`, so a caller can tell the two apart.
    #[test]
    fn a_read_beneath_a_folder_follows_no_link_on_the_way_and_never_leaves_it() {
        use std::os::unix::fs::symlink;
        let d = tempfile::tempdir().unwrap();
        let outside = d.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("a.age"), "somebody's").unwrap();
        let root = d.path().join("repo");
        std::fs::create_dir_all(root.join("trial/deep")).unwrap();
        std::fs::write(root.join("trial/a.age"), "ours").unwrap();
        std::fs::write(root.join("trial/deep/b.age"), "deep").unwrap();
        symlink(outside.join("a.age"), root.join("trial/link.age")).unwrap();
        symlink("a.age", root.join("trial/inside.age")).unwrap();
        symlink(&outside, root.join("live")).unwrap();
        symlink("gone", root.join("trial/dangling.age")).unwrap();
        let cap = ByteSize::new(16);
        let read = |rel: &str| read_beneath(&root, Path::new(rel), cap);

        assert_eq!(read("trial/a.age").unwrap(), b"ours");
        assert_eq!(read("trial/deep/b.age").unwrap(), b"deep");
        let linked_root = d.path().join("linked");
        symlink(&root, &linked_root).unwrap();
        assert_eq!(
            read_beneath(&linked_root, Path::new("trial/a.age"), cap).unwrap(),
            b"ours"
        );

        let absolute = outside.join("a.age");
        for bad in [
            "trial/link.age",
            "trial/inside.age",
            "trial/dangling.age",
            "live/a.age",
            "live/none.age",
            "trial/a.age/x",
            "trial/deep",
            "../outside/a.age",
            "trial/../../outside/a.age",
            "",
            absolute.to_str().unwrap(),
        ] {
            let e = read(bad).expect_err(bad);
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput, "{bad}: {e}");
        }
        for missing in ["trial/none.age", "none/a.age"] {
            let e = read(missing).expect_err(missing);
            assert_eq!(e.kind(), io::ErrorKind::NotFound, "{missing}: {e}");
        }
        assert!(
            read_beneath(&root, Path::new("trial/a.age"), ByteSize::new(3)).is_err(),
            "read past the cap"
        );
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

    /// A file as the kernel gives a text attribute: `stat` says one page (4096 bytes), the text is
    /// `text`, and the rest of the page is a hole that reads as NULs.
    fn page_long(dir: &Path, name: &str, text: &str) -> std::path::PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&p)
            .unwrap()
            .set_len(4096)
            .unwrap();
        p
    }

    /// X-DELTA-NODE-INIT-1: sysfs gives every text attribute 4096 bytes to `stat`, and the reader
    /// that refused a file over its cap before it read a byte refused `partition`, `start` and
    /// `size` of every volume for ever, so the booted ESP was never found. The file here `stat`s as
    /// 4096 and holds 37 bytes (36 digits and the newline); its line is read whole, and the old
    /// reader's refusal of it is the old behaviour.
    #[test]
    fn x_delta_node_init_1_a_text_attribute_that_stats_4096_is_read_by_its_line() {
        let d = tempfile::tempdir().unwrap();
        let digits = "7".repeat(36);
        let p = page_long(d.path(), "size", &format!("{digits}\n"));
        assert_eq!(std::fs::metadata(&p).unwrap().len(), 4096, "the premise");
        let old = read_regular_string(&p, 64);
        assert!(old.is_err(), "the old reader read it: {old:?}");
        assert_eq!(read_attr_line(&p, ByteSize::new(64)).unwrap(), digits);
        // the same text in a file whose length is the real one reads the same
        let plain = d.path().join("plain");
        std::fs::write(&plain, format!("{digits}\n")).unwrap();
        assert_eq!(read_attr_line(&plain, ByteSize::new(64)).unwrap(), digits);
    }

    /// X-DELTA-NODE-INIT-1: what a line is - up to the first newline; a short file without one is
    /// its own line; a line that does not end within the cap, a link, a directory, a missing file
    /// and bytes that are no text are errors, and a missing file stays `NotFound` (a whole-disk
    /// image has no `partition` file, and the caller tells that from a file that does not read).
    #[test]
    fn x_delta_node_init_1_the_line_of_an_attribute_is_bounded_and_a_miss_stays_a_miss() {
        let d = tempfile::tempdir().unwrap();
        let cap = ByteSize::new(64);
        let line = |name: &str, bytes: &[u8]| {
            let p = d.path().join(name);
            std::fs::write(&p, bytes).unwrap();
            read_attr_line(&p, cap)
        };
        assert_eq!(line("a", b"2\n").unwrap(), "2");
        assert_eq!(line("b", b"2\nand a second line\n").unwrap(), "2");
        assert_eq!(
            line("c", b"42").unwrap(),
            "42",
            "no newline, shorter than the cap"
        );
        assert_eq!(line("d", b"").unwrap(), "", "an empty file");
        assert_eq!(line("e", b"\nx").unwrap(), "", "an empty first line");
        assert_eq!(
            line("f", &[b'9'; 100]).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(
            line("g", &[b'9'; 64]).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(
            line("h", &[0xff, 0xfe, b'\n']).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        let missing = read_attr_line(&d.path().join("nothing"), cap).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        std::os::unix::fs::symlink(d.path().join("a"), d.path().join("link")).unwrap();
        assert!(
            read_attr_line(&d.path().join("link"), cap).is_err(),
            "followed a link"
        );
        std::fs::create_dir(d.path().join("dir")).unwrap();
        assert!(
            read_attr_line(&d.path().join("dir"), cap).is_err(),
            "a directory"
        );
    }

    /// X-DELTA-NODE-INIT-1 on the kernel that makes the premise true: a real sysfs attribute is
    /// read. Without a sysfs the test says so and passes (nothing to read).
    #[cfg(target_os = "linux")]
    #[test]
    fn x_delta_node_init_1_a_real_sysfs_attribute_is_read() {
        let p = Path::new("/sys/class/net/lo/ifindex");
        let Ok(meta) = std::fs::metadata(p) else {
            eprintln!("SKIPPED: no sysfs here ({})", p.display());
            return;
        };
        assert_eq!(read_attr_line(p, ByteSize::new(32)).unwrap(), "1");
        if meta.len() > 32 {
            assert!(
                read_regular_string(p, 32).is_err(),
                "stat says {} bytes: the size-checked reader refuses it",
                meta.len()
            );
        }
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
        // and an atomic replace of a planted link replaces the link, leaving no temporary behind
        let conf = d.path().join("limine.conf");
        std::os::unix::fs::symlink(&victim, &conf).unwrap();
        crate::util::durable::DurableFile::new(&conf)
            .replace(b"new")
            .unwrap();
        assert_eq!(std::fs::read_to_string(&conf).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "intact");
        let staged = std::fs::read_dir(d.path())
            .unwrap()
            .flatten()
            .any(|e| crate::util::durable::is_staging(&e.file_name().to_string_lossy()));
        assert!(!staged, "a staging file stayed");
    }
}
