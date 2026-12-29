//! Root's operations in a tree s3d owns (REVIEW28 B7-10, X-AR4-29; ARCH28 RF33 stage 5).
//!
//! Some of init's directories belong to s3d: the request directories under `/run/azlin` (`config`,
//! `disks`, `next`, ...). The log ring on a data disk (`<mount>/.azlin-log`) is init's, in a folder where
//! s3d makes files of its own ([`super::data_disk`]); on a disk of an earlier release that folder was
//! s3d's. s3d can rename its own directories, replace what is in them and plant a symlink there at any
//! moment - while init, root, creates and removes files in them by PATH. A check before the call
//! (`real_dir`, `is_dir && !is_symlink`) and the call are two steps, and a path is resolved again at
//! every one: the ring's segment was opened with `create + append` and followed a symlink s3d had
//! planted for the next sequence number (a file of root's - node.toml, a sysfs control file - got a
//! line of JSON appended); a directory was removed after it was seen to be one.
//!
//! [`Beneath`] closes the gap: a handle on the tree's root, opened once with
//! `O_DIRECTORY|O_NOFOLLOW`, and every operation on a name inside it a system call the kernel
//! resolves relative to that handle with `RESOLVE_BENEATH|RESOLVE_NO_SYMLINKS|RESOLVE_NO_MAGICLINKS`
//! (`openat2`, Linux 5.6): `..` and absolute paths are refused, and so is any symlink on the way,
//! however it got there and whenever. The handle keeps referring to the directory it was opened on
//! if s3d renames it or puts a symlink in its place.
//!
//! Names are relative, made of normal components only. A file the tree is to hold is always a NEW
//! one (`create_new`: what was there is unlinked, a symlink is unlinked and never written through).

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};

use azlin_proto::units::ByteSize;
use rustix::fs::{self, AtFlags, Dir, FileType, Mode, OFlags, ResolveFlags};
use rustix::io::Errno;

/// How a name inside the tree resolves: beneath the handle, through no symlink.
const RESOLVE: ResolveFlags = ResolveFlags::BENEATH
    .union(ResolveFlags::NO_SYMLINKS)
    .union(ResolveFlags::NO_MAGICLINKS);

/// How deep [`Beneath::remove_all`] goes: a tree s3d made deeper than this is refused whole (a
/// recursion on PID 1's stack must not be s3d's to deepen).
const MAX_DEPTH: usize = 64;
/// The most entries [`Beneath::remove_all`] removes in one call.
const MAX_REMOVED: usize = 100_000;

/// What an entry of the tree is, by `lstat`: a symlink is a symlink, never what it points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    File,
    Dir,
    Symlink,
    /// A FIFO, a socket, a device.
    Other,
}

impl Kind {
    fn of(t: FileType) -> Kind {
        match t {
            FileType::RegularFile => Kind::File,
            FileType::Directory => Kind::Dir,
            FileType::Symlink => Kind::Symlink,
            _ => Kind::Other,
        }
    }
}

/// One entry of a directory of the tree.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Entry {
    pub name: OsString,
    pub kind: Kind,
    /// Its size in bytes.
    pub len: u64,
}

/// A handle on the root of a tree s3d owns.
#[derive(Debug)]
pub struct Beneath {
    dir: OwnedFd,
    /// Where it is, for messages only: no operation resolves it.
    base: PathBuf,
}

/// `rel` as the directory it is in and the name in it. Relative, normal components only.
fn split(rel: &Path) -> io::Result<(Option<&Path>, &OsStr)> {
    let bad = |why: &str| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{}: {why}", rel.display()),
        )
    };
    let mut name = None;
    for c in rel.components() {
        match c {
            Component::Normal(n) => name = Some(n),
            _ => return Err(bad("not a relative name inside the tree")),
        }
    }
    let name = name.ok_or_else(|| bad("empty"))?;
    Ok((rel.parent().filter(|p| !p.as_os_str().is_empty()), name))
}

fn errno(e: Errno) -> io::Error {
    io::Error::from(e)
}

impl Beneath {
    /// The tree rooted at the directory `base`. `base` itself must not be a symlink (its last
    /// component is opened with `O_NOFOLLOW`); the components above it are the caller's own.
    pub fn open(base: &Path) -> io::Result<Beneath> {
        let dir = fs::open(
            base,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(errno)?;
        Ok(Beneath {
            dir,
            base: base.to_path_buf(),
        })
    }

    /// Where the tree is (for messages).
    pub fn path(&self) -> &Path {
        &self.base
    }

    /// The user the tree's root belongs to.
    pub fn owner(&self) -> io::Result<u32> {
        Ok(fs::fstat(&self.dir).map_err(errno)?.st_uid)
    }

    /// The directory `rel` inside the tree, as a tree of its own. A symlink anywhere on the way is
    /// an error.
    pub fn sub(&self, rel: &Path) -> io::Result<Beneath> {
        split(rel)?;
        let dir = fs::openat2(
            &self.dir,
            rel,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            RESOLVE,
        )
        .map_err(errno)?;
        Ok(Beneath {
            dir,
            base: self.base.join(rel),
        })
    }

    /// Runs `f` on the directory that holds `rel` and the name in it.
    fn in_parent<R>(
        &self,
        rel: &Path,
        f: impl FnOnce(BorrowedFd<'_>, &OsStr) -> io::Result<R>,
    ) -> io::Result<R> {
        let (parent, name) = split(rel)?;
        match parent {
            None => f(self.dir.as_fd(), name),
            Some(p) => {
                let up = fs::openat2(
                    &self.dir,
                    p,
                    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
                    Mode::empty(),
                    RESOLVE,
                )
                .map_err(errno)?;
                f(up.as_fd(), name)
            }
        }
    }

    /// Makes the directory `rel` (mode `mode`); `AlreadyExists` when something is there.
    pub fn mkdir(&self, rel: &Path, mode: u32) -> io::Result<()> {
        self.in_parent(rel, |dir, name| {
            fs::mkdirat(dir, name, Mode::from_raw_mode(mode)).map_err(errno)
        })
    }

    /// A NEW file `rel` for writing (appending with `append`): whatever was there is unlinked first
    /// (a symlink is unlinked, never written through; a directory is removed), then the file is
    /// created with `O_EXCL|O_NOFOLLOW`.
    pub fn create_new(&self, rel: &Path, append: bool, mode: u32) -> io::Result<File> {
        self.in_parent(rel, |dir, name| {
            remove_in(dir, name, 0, &mut 0)?;
            let mut flags =
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            if append {
                flags |= OFlags::APPEND;
            }
            let fd = fs::openat(dir, name, flags, Mode::from_raw_mode(mode)).map_err(errno)?;
            Ok(File::from(fd))
        })
    }

    /// The file `rel` as it is now - a regular file, no symlink on the way or at its end - at most
    /// `cap` bytes (a longer one is an error).
    pub fn read(&self, rel: &Path, cap: ByteSize) -> io::Result<Vec<u8>> {
        use std::io::Read;
        let cap = cap.get();
        let f = self.in_parent(rel, |dir, name| {
            let fd = fs::openat(
                dir,
                name,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .map_err(errno)?;
            Ok(File::from(fd))
        })?;
        let meta = f.metadata()?;
        if !meta.file_type().is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{}: not a regular file", self.base.join(rel).display()),
            ));
        }
        if meta.len() > cap {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{}: {} bytes, more than {cap}", rel.display(), meta.len()),
            ));
        }
        let mut out = Vec::new();
        f.take(cap.saturating_add(1)).read_to_end(&mut out)?;
        if out.len() as u64 > cap {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{}: more than {cap} bytes", rel.display()),
            ));
        }
        Ok(out)
    }

    /// The entries of the tree's root directory with what each is and how long (`lstat`), sorted by
    /// name.
    pub fn entries(&self) -> io::Result<Vec<Entry>> {
        let mut out = Vec::new();
        for e in Dir::read_from(&self.dir).map_err(errno)? {
            let e = e.map_err(errno)?;
            let name = OsStr::from_bytes(e.file_name().to_bytes());
            if name == "." || name == ".." {
                continue;
            }
            // lstat, whatever the file system said of the type: the size is wanted too
            match fs::statat(self.dir.as_fd(), name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(st) => out.push(Entry {
                    name: name.to_os_string(),
                    kind: Kind::of(FileType::from_raw_mode(st.st_mode)),
                    len: u64::try_from(st.st_size).unwrap_or(0),
                }),
                // gone since it was listed
                Err(Errno::NOENT) => {}
                Err(e) => return Err(errno(e)),
            }
        }
        out.sort();
        Ok(out)
    }

    /// Syncs the directory the handle is on (a file made or renamed in it stays after a power cut).
    pub fn sync(&self) -> io::Result<()> {
        fs::fsync(&self.dir).map_err(errno)
    }

    /// What `rel` is, by `lstat`.
    pub fn kind(&self, rel: &Path) -> io::Result<Kind> {
        self.in_parent(rel, |dir, name| Ok(Kind::of(file_type_of(dir, name)?)))
    }

    /// Removes the file or symlink `rel` (never what a symlink points at; a directory is an
    /// error: [`Beneath::remove_all`] is for those).
    pub fn remove_file(&self, rel: &Path) -> io::Result<()> {
        self.in_parent(rel, |dir, name| {
            fs::unlinkat(dir, name, AtFlags::empty()).map_err(errno)
        })
    }

    /// Removes `rel` whatever it is - a file, a symlink (itself), a directory with everything in
    /// it - without following a symlink and without leaving the tree. A tree deeper than
    /// [`MAX_DEPTH`] or with more than [`MAX_REMOVED`] entries is refused part way (an error).
    pub fn remove_all(&self, rel: &Path) -> io::Result<()> {
        self.in_parent(rel, |dir, name| remove_in(dir, name, 0, &mut 0))
    }

    /// Renames `from` to `to`, both inside the tree, and syncs the directory that holds `to`.
    pub fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.in_parent(from, |from_dir, from_name| {
            self.in_parent(to, |to_dir, to_name| {
                fs::renameat(from_dir, from_name, to_dir, to_name).map_err(errno)?;
                fs::fsync(to_dir).map_err(errno)
            })
        })
    }

    /// Replaces the file `rel` with `body` the way `DurableFile::replace` does: a new file beside
    /// it (`<name>.new`), synced, renamed over it, the directory synced; a reader sees the old file
    /// or the new one whole.
    pub fn replace(&self, rel: &Path, body: &[u8], mode: u32) -> io::Result<()> {
        let (parent, name) = split(rel)?;
        let mut staging = name.to_os_string();
        staging.push(".new");
        let tmp = match parent {
            Some(p) => p.join(&staging),
            None => PathBuf::from(&staging),
        };
        let mut f = self.create_new(&tmp, false, mode)?;
        let written = f.write_all(body).and_then(|()| f.sync_all());
        if let Err(e) = written {
            let _ = self.remove_file(&tmp);
            return Err(e);
        }
        drop(f);
        self.rename(&tmp, rel).inspect_err(|_| {
            let _ = self.remove_file(&tmp);
        })
    }
}

/// What `name` in `dir` is, by `lstat`.
fn file_type_of(dir: BorrowedFd<'_>, name: &OsStr) -> io::Result<FileType> {
    let st = fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW).map_err(errno)?;
    Ok(FileType::from_raw_mode(st.st_mode))
}

/// Removes `name` in `dir`: unlinked, or when it is a directory emptied and removed - through
/// descriptors, so a symlink swapped in meanwhile is removed itself and never followed. `depth` and
/// `removed` bound the walk.
fn remove_in(
    dir: BorrowedFd<'_>,
    name: &OsStr,
    depth: usize,
    removed: &mut usize,
) -> io::Result<()> {
    match fs::unlinkat(dir, name, AtFlags::empty()) {
        Ok(()) => {
            *removed += 1;
            return Ok(());
        }
        Err(Errno::NOENT) => return Ok(()),
        // Linux says EISDIR for a directory; some file systems say EPERM
        Err(Errno::ISDIR | Errno::PERM) => {}
        Err(e) => return Err(errno(e)),
    }
    if depth >= MAX_DEPTH {
        return Err(io::Error::other(format!(
            "{}: a tree more than {MAX_DEPTH} deep; left alone",
            name.to_string_lossy()
        )));
    }
    // a directory (or one that was swapped for a symlink since: NOFOLLOW refuses it and the
    // second unlink below takes the link itself)
    let sub = match fs::openat(
        dir,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(Errno::LOOP | Errno::NOTDIR) => {
            return fs::unlinkat(dir, name, AtFlags::empty()).map_err(errno)
        }
        Err(Errno::NOENT) => return Ok(()),
        Err(e) => return Err(errno(e)),
    };
    let mut names: Vec<OsString> = Vec::new();
    for e in Dir::read_from(&sub).map_err(errno)? {
        let e = e.map_err(errno)?;
        let n = OsStr::from_bytes(e.file_name().to_bytes());
        if n != "." && n != ".." {
            names.push(OsString::from_vec(n.as_bytes().to_vec()));
        }
    }
    for n in names {
        if *removed >= MAX_REMOVED {
            return Err(io::Error::other(format!(
                "{}: more than {MAX_REMOVED} entries; left alone",
                name.to_string_lossy()
            )));
        }
        remove_in(sub.as_fd(), &n, depth + 1, removed)?;
    }
    fs::unlinkat(dir, name, AtFlags::REMOVEDIR).map_err(errno)?;
    *removed += 1;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{symlink, PermissionsExt};

    fn tree() -> (tempfile::TempDir, Beneath) {
        let d = tempfile::tempdir().unwrap();
        let b = Beneath::open(d.path()).unwrap();
        (d, b)
    }

    /// B7-10: the handle itself is no symlink and no file: a symlink planted where the tree's
    /// root should be, or a file, is refused when the handle is opened.
    #[test]
    fn b7_10_the_root_of_a_tree_is_no_symlink_and_no_file() {
        let d = tempfile::tempdir().unwrap();
        let real = d.path().join("real");
        std::fs::create_dir(&real).unwrap();
        symlink(&real, d.path().join("link")).unwrap();
        std::fs::write(d.path().join("file"), b"x").unwrap();
        assert!(Beneath::open(&real).is_ok());
        assert!(Beneath::open(&d.path().join("link")).is_err(), "a symlink");
        assert!(Beneath::open(&d.path().join("file")).is_err(), "a file");
        assert!(Beneath::open(&d.path().join("missing")).is_err());
    }

    /// B7-10, the exploit of the finding: s3d plants a symlink at the segment's name, pointing at a
    /// file of root's; the old `create + append` open wrote the line through it. `create_new`
    /// unlinks the link and makes a file of its own: the target is untouched.
    #[test]
    fn b7_10_a_symlink_planted_at_the_segments_name_is_replaced_never_written_through() {
        let (d, b) = tree();
        let outside = tempfile::tempdir().unwrap();
        let target = outside.path().join("node.toml");
        std::fs::write(&target, b"seed = \"secret\"\n").unwrap();
        symlink(&target, d.path().join("000000000042.ndjson")).unwrap();
        let mut f = b
            .create_new(Path::new("000000000042.ndjson"), true, 0o644)
            .unwrap();
        f.write_all(b"{\"seq\":42}\n").unwrap();
        drop(f);
        assert_eq!(
            std::fs::read(&target).unwrap(),
            b"seed = \"secret\"\n",
            "the file the link pointed at was written through"
        );
        let made = d.path().join("000000000042.ndjson");
        assert!(!std::fs::symlink_metadata(&made)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read(&made).unwrap(), b"{\"seq\":42}\n");
        assert_eq!(
            std::fs::metadata(&made).unwrap().permissions().mode() & 0o111,
            0,
            "not executable"
        );
        // appended to, as a segment is
        let mut f = b
            .create_new(Path::new("other.ndjson"), true, 0o644)
            .unwrap();
        f.write_all(b"a\n").unwrap();
        f.write_all(b"b\n").unwrap();
        drop(f);
        assert_eq!(
            std::fs::read(d.path().join("other.ndjson")).unwrap(),
            b"a\nb\n"
        );
    }

    /// A symlink on the way - a directory of the tree swapped for a link - stops every operation,
    /// and nothing is made in the directory it points to.
    #[test]
    fn b7_10_a_symlink_on_the_way_stops_every_operation() {
        let (d, b) = tree();
        let outside = tempfile::tempdir().unwrap();
        symlink(outside.path(), d.path().join("boot")).unwrap();
        let rel = Path::new("boot/0001.ndjson");
        assert!(b.create_new(rel, true, 0o644).is_err());
        assert!(b.sub(Path::new("boot")).is_err());
        assert!(b.mkdir(Path::new("boot/x"), 0o755).is_err());
        assert!(b.remove_file(rel).is_err());
        assert!(b.remove_all(Path::new("boot/x")).is_err());
        assert!(b.read(rel, ByteSize::new(100)).is_err());
        assert!(b.rename(Path::new("boot/a"), Path::new("b")).is_err());
        assert_eq!(
            std::fs::read_dir(outside.path()).unwrap().count(),
            0,
            "nothing was made where the link points"
        );
    }

    /// Names that leave the tree are refused: `..`, an absolute path, an empty name, a lone `.`.
    /// (`a/./b` is not among them: `Path::components` drops a `.` in the middle, as std documents,
    /// so it is the name `a/b` inside the tree and no escape - X-DELTA-NODE-INIT-17 had it in the
    /// list, and `create_new` of it failed with NotFound, not InvalidInput.)
    #[test]
    fn b7_10_a_name_that_leaves_the_tree_is_refused() {
        let (d, b) = tree();
        for bad in ["../x", "a/../../x", "/etc/passwd", "", ".", "a/./../x"] {
            let rel = Path::new(bad);
            assert_eq!(
                b.create_new(rel, false, 0o644).unwrap_err().kind(),
                io::ErrorKind::InvalidInput,
                "{bad:?}"
            );
            assert!(b.remove_all(rel).is_err(), "{bad:?}");
            assert!(b.sub(rel).is_err(), "{bad:?}");
        }
        // a `.` in the middle is dropped: the name is inside the tree, and made there
        std::fs::create_dir(d.path().join("a")).unwrap();
        b.create_new(Path::new("a/./b"), false, 0o644).unwrap();
        assert!(d.path().join("a/b").is_file());
        assert_eq!(
            std::fs::read_dir(d.path()).unwrap().count(),
            1,
            "nothing else made"
        );
    }

    /// The handle is bound to the directory it was opened on: s3d renames it and puts a symlink to
    /// another directory in its place, and the next file still goes into the first one.
    #[test]
    fn b7_10_the_handle_follows_the_directory_it_was_opened_on_not_its_name() {
        let d = tempfile::tempdir().unwrap();
        let ring = d.path().join(".azlin-log");
        std::fs::create_dir(&ring).unwrap();
        let b = Beneath::open(&ring).unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::rename(&ring, d.path().join("moved")).unwrap();
        symlink(elsewhere.path(), &ring).unwrap();
        b.create_new(Path::new("seg.ndjson"), true, 0o644)
            .unwrap()
            .write_all(b"x\n")
            .unwrap();
        assert!(
            d.path().join("moved/seg.ndjson").exists(),
            "in the directory it was opened on"
        );
        assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 0);
    }

    /// X-AR4-29: what the sweep of a request directory needs. Entries are classified by `lstat`; a
    /// symlink to a directory is a symlink; removing a tree takes a link inside it as a link and
    /// leaves what it pointed at; a symlink to a directory is removed as the link.
    #[test]
    fn x_ar4_29_entries_are_what_lstat_says_and_removal_never_follows_a_link() {
        let (d, b) = tree();
        let keep = tempfile::tempdir().unwrap();
        std::fs::write(keep.path().join("precious"), b"keep").unwrap();
        std::fs::write(d.path().join("req.json"), b"{}").unwrap();
        std::fs::create_dir_all(d.path().join("planted/deeper")).unwrap();
        std::fs::write(d.path().join("planted/deeper/f"), b"x").unwrap();
        symlink(keep.path(), d.path().join("planted/link")).unwrap();
        symlink(keep.path(), d.path().join("dirlink")).unwrap();
        let kinds: Vec<(String, Kind)> = b
            .entries()
            .unwrap()
            .into_iter()
            .map(|e| (e.name.to_string_lossy().to_string(), e.kind))
            .collect();
        assert_eq!(
            kinds,
            [
                ("dirlink".to_string(), Kind::Symlink),
                ("planted".to_string(), Kind::Dir),
                ("req.json".to_string(), Kind::File),
            ]
        );
        b.remove_all(Path::new("planted")).unwrap();
        b.remove_all(Path::new("dirlink")).unwrap();
        assert!(!d.path().join("planted").exists() && !d.path().join("dirlink").exists());
        assert_eq!(
            std::fs::read(keep.path().join("precious")).unwrap(),
            b"keep",
            "what the links pointed at is untouched"
        );
        assert!(d.path().join("req.json").exists());
        // a file that is not there is nothing to remove
        b.remove_all(Path::new("missing")).unwrap();
        // a plain remove refuses a directory
        std::fs::create_dir(d.path().join("dir")).unwrap();
        assert!(b.remove_file(Path::new("dir")).is_err());
        assert_eq!(b.kind(Path::new("dir")).unwrap(), Kind::Dir);
    }

    /// A tree deeper than the bound is refused part way, not walked until the stack is gone.
    #[test]
    fn x_ar4_29_a_tree_deeper_than_the_bound_is_refused() {
        let (d, b) = tree();
        let mut p = d.path().join("deep");
        for _ in 0..(MAX_DEPTH + 8) {
            std::fs::create_dir_all(&p).unwrap();
            p = p.join("d");
        }
        let err = b.remove_all(Path::new("deep")).unwrap_err();
        assert!(err.to_string().contains("deep"), "{err}");
        assert!(d.path().join("deep").exists(), "left alone");
    }

    /// `rename`, `read` and `replace` do what the ring's `import`, `report_panics` and
    /// `write_status` need: a file read whole and capped, a replace that leaves the old file or the
    /// new, never half, and no staging file behind.
    #[test]
    fn b7_10_replace_rename_and_read_work_inside_a_subdirectory() {
        let (d, b) = tree();
        b.mkdir(Path::new("boot-1"), 0o755).unwrap();
        assert_eq!(
            b.mkdir(Path::new("boot-1"), 0o755).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        let rel = Path::new("boot-1/boot.json");
        b.replace(rel, b"{\"phase\":\"net\"}", 0o644).unwrap();
        b.replace(rel, b"{\"phase\":\"serving\"}", 0o644).unwrap();
        assert_eq!(
            b.read(rel, ByteSize::new(1024)).unwrap(),
            b"{\"phase\":\"serving\"}"
        );
        assert!(
            b.read(rel, ByteSize::new(4)).is_err(),
            "longer than the cap"
        );
        let names: Vec<_> = std::fs::read_dir(d.path().join("boot-1"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(names, ["boot.json"], "no staging file left");
        b.rename(rel, Path::new("boot-1/boot.reported")).unwrap();
        assert!(b.read(rel, ByteSize::new(10)).is_err());
        assert!(b
            .read(Path::new("boot-1/boot.reported"), ByteSize::new(100))
            .is_ok());
        let sub = b.sub(Path::new("boot-1")).unwrap();
        assert_eq!(
            sub.entries()
                .unwrap()
                .into_iter()
                .map(|e| (e.name, e.len))
                .collect::<Vec<_>>(),
            [(OsString::from("boot.reported"), 19)]
        );
        // a directory is no regular file to read
        assert!(b.read(Path::new("boot-1"), ByteSize::new(10)).is_err());
    }
}
