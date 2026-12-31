//! What init does with a data disk between the mount and the store, and before it unmounts it (S0208,
//! S0210).
//!
//! A data disk holds three things: the objects of the store, `.azlin-log`, the ring of log lines that
//! init writes ([`super::ring`]), and `.azlin-keys-5`, what the program with the secret keys of server 5
//! writes down.
//! The store must not reach the last two, and the log shipper must not reach the objects:
//!
//! - The root of the disk belongs to root and to the group of the store, with the sticky bit
//!   ([`ROOT_MODE`]). The store makes files and folders of its own there. It cannot rename or remove what
//!   is another user's, so the other two stay where init put them.
//! - `.azlin-log` belongs to root and to the group of the log shipper, and nobody else enters it
//!   ([`RING_MODE`]). The whole disk stands in the store's list of files, so the rights of the folder keep
//!   the store from reading the log.
//! - The log shipper sees the ring at `/run/azlin/ring/<label>`, to be read only ([`show_ring`]). Its
//!   list of files names that folder and no data disk.
//! - `.azlin-keys-5` belongs to the program with the keys ([`keys_folders`]), and nobody else enters it
//!   ([`KEYS_MODE`]). An example: the store is taken over for a minute. It cannot put a copy of last week
//!   in the place of the file that says which keys were revoked.
//! - The number in that name is the one of the server. The operator puts a disk of server 3 into server 5:
//!   server 5 makes a folder of its own there, and the files of server 3 stay for the day the disk goes back.
//!
//! The metadata SSD holds no ring.
//!
//! The files of the program with the keys also say whether this server has joined a cluster before ([`joined`]). init asks that before it sets the clock.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use azlin_proto::units::ByteSize;
use rustix::io::Errno;
use rustix::mount::MountFlags;
use rustix::process::{getgid, getuid};

use super::beneath::Beneath;
use super::disks::DATA_ROOT;
use super::ring::DISK_DIR;
use super::supervisor::{LOGSHIP_UID, S3D_UID};
use super::sys::{self, Bounded};
use crate::contract::files::DISK_RINGS;
use crate::initwarn;
use crate::s3d::keyholder::pins::{self, Named};
use crate::s3d::keyholder::program::FOLDERS_MOST;
use crate::util::sys_raw::RunAs;

/// How the data disks and the metadata SSD are mounted: reading writes nothing (`noatime`), and what
/// somebody else put on a disk is no program, gives no rights and is no device.
pub const FLAGS: MountFlags = MountFlags::NOATIME
    .union(MountFlags::NOSUID)
    .union(MountFlags::NODEV)
    .union(MountFlags::NOEXEC);

/// The root of a disk: root and the group of the store make files there, and nobody removes or renames
/// those of another user. The others may only pass through it, to a folder of theirs whose name they know.
pub const ROOT_MODE: u32 = 0o1771;

/// The folder of the ring: root writes it, its group reads it.
pub const RING_MODE: u32 = 0o750;

/// The rights of the folder of the program with the keys ([`keys_dir`]): its user alone.
pub const KEYS_MODE: u32 = 0o700;
/// How long one disk may take for it.
const KEYS_LIMIT: Duration = Duration::from_secs(5);

/// The name of the folder in which the program with the keys of server `server` writes, on each disk.
#[must_use]
pub fn keys_dir(server: u64) -> String {
    format!(".azlin-keys-{server}")
}

/// Whether a disk was given to the store by this call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Given {
    Now,
    /// It was the store's before.
    Before,
}

/// Gives the data disk mounted at `target` to the store, whose group is `gid`, and shows its ring to the
/// log shipper. A ring that cannot be shown is said, and the disk serves all the same.
///
/// # Errors
/// The root of the disk cannot be read or changed.
pub fn give(target: &str, gid: u32) -> io::Result<Given> {
    let given = own_folder(Path::new(target), (0, gid), ROOT_MODE)?;
    let Some(ring) = ring_at(target) else {
        return Ok(given);
    };
    match super::disks::is_mounted(&ring) {
        Some(true) => return Ok(given),
        Some(false) => {}
        // shown twice it would have to be unmounted twice; the next look at the disks tries again
        None => return Ok(given),
    }
    match show_ring(target, &ring) {
        Ok(()) => Ok(Given::Now),
        Err(e) => {
            initwarn!("{target}: the log shipper cannot read the log ring on it: {e}");
            Ok(given)
        }
    }
}

/// Makes `folder` one of `owner` (user, group) with the rights `mode`, unless it is one already.
fn own_folder(folder: &Path, owner: (u32, u32), mode: u32) -> io::Result<Given> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let is = std::fs::metadata(folder)?;
    if (is.uid(), is.gid()) == owner && is.mode() & 0o7777 == mode {
        return Ok(Given::Before);
    }
    // the owner first: until the mode follows, the group can only read
    std::os::unix::fs::chown(folder, Some(owner.0), Some(owner.1))?;
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode))?;
    Ok(Given::Now)
}

/// Where the log shipper sees the ring of the data disk mounted at `target`:
/// `/run/azlin/ring/azlin-data1` for `/data/azlin-data1`.
fn ring_at(target: &str) -> Option<String> {
    let label = target.strip_prefix(DATA_ROOT)?.strip_prefix('/')?;
    Some(format!("{DISK_RINGS}/{label}"))
}

/// Binds the ring of the data disk at `target` to `at`, to be read only.
fn show_ring(target: &str, at: &str) -> io::Result<()> {
    let ring = ring_folder(Path::new(target), (0, LOGSHIP_UID))?;
    std::fs::create_dir_all(at)?;
    // the path cannot lead elsewhere now: the folder is root's, in a folder with the sticky bit
    sys::bind_read_only(&ring.path().to_string_lossy(), at)
}

/// The folder of the ring on the data disk at `disk`, made when there is none. It must belong to the user of
/// `owner`, and gets its group and [`RING_MODE`].
///
/// # Errors
/// Something else has the name: a link, a file, or a folder of another user.
fn ring_folder(disk: &Path, owner: (u32, u32)) -> io::Result<Beneath> {
    let top = Beneath::open(disk)?;
    let name = Path::new(DISK_DIR);
    match top.mkdir(name, RING_MODE) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let ring = top.sub(name)?;
    let is = ring.owner()?;
    if is != owner.0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{DISK_DIR} belongs to user {is}, not to {}", owner.0),
        ));
    }
    // it is root's, in a folder with the sticky bit: the path leads to what was looked at above
    own_folder(ring.path(), owner, RING_MODE)?;
    Ok(ring)
}

/// Whose the root of a disk is, and what lies in it.
#[derive(Debug, Clone, Copy)]
struct Users {
    /// User and group of the root.
    top: (u32, u32),
    /// The user of the store, which may make files in the root.
    store: u32,
    /// User and group of the program with the keys.
    keys: (u32, u32),
}

/// The folders in which the program with the secret keys of server `server`, which runs as `run_as`, writes: one on the metadata SSD when the
/// server has one, and one on each data disk, [`FOLDERS_MOST`] together. Each is made when there is none. A disk that does not take one is said,
/// and the next disk comes in its place.
///
/// The disks count in this order. A fifth disk that was among the first four before keeps the files that it had then. They are older than the
/// ones on the other four, so they count only when all four are lost.
pub fn keys_folders(data_dirs: &[String], run_as: RunAs, server: u64) -> Vec<PathBuf> {
    let users = match run_as {
        RunAs::User(uid) => Users {
            top: (0, S3D_UID),
            store: S3D_UID,
            keys: (uid, uid),
        },
        RunAs::WhoStartsIt => {
            let me = (getuid().as_raw(), getgid().as_raw());
            Users {
                top: me,
                store: me.0,
                keys: me,
            }
        }
    };
    let ssd = azlin_proto::node_toml::META_MOUNT;
    let ssd = (super::disks::is_mounted(ssd) == Some(true)).then_some(ssd);
    let disks = ssd.into_iter().chain(data_dirs.iter().map(String::as_str));
    let folders = disks.filter_map(|disk| {
        super::watchdog::alive();
        let (key, at) = (format!("keys:{disk}"), disk.to_string());
        // a disk that hangs must not stop init
        let made = sys::run_bounded(&key, "keys", KEYS_LIMIT, move || {
            keys_folder(Path::new(&at), users, server)
        });
        let why = match made {
            Bounded::Done(Ok(folder)) => return Some(folder),
            Bounded::Done(Err(e)) => e.to_string(),
            other => other.unanswered("the disk", KEYS_LIMIT)?,
        };
        initwarn!("{disk}: the program with the keys has no folder on it: {why}");
        None
    });
    folders.take(FOLDERS_MOST).collect()
}

/// The folder of the program with the keys of server `server` on the disk at `disk`.
///
/// The store has a new disk before this program does, and may make files there. An example: it was taken over, and makes a link with the name of
/// this folder. What the store made there is removed, or the program would have no place on this disk any more.
///
/// # Errors
/// Something of another user has the name.
fn keys_folder(disk: &Path, users: Users, server: u64) -> io::Result<PathBuf> {
    // The root first: from here on nobody but root puts another folder in the place of this one. The SSD was the store's own in an
    // earlier release
    own_folder(disk, users.top, ROOT_MODE)?;
    let top = Beneath::open(disk)?;
    let named = keys_dir(server);
    let name = Path::new(&named);
    let owner = users.keys;
    match std::fs::symlink_metadata(disk.join(name)) {
        Ok(is) => {
            use std::os::unix::fs::MetadataExt;
            let its_own = is.is_dir() && (is.uid() == owner.0 || is.uid() == 0);
            if !its_own && is.uid() == users.store {
                initwarn!(
                    "{}: the store made something with the name of the folder for the keys; it is removed",
                    disk.join(name).display()
                );
                top.remove_all(name)?;
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    match top.mkdir(name, KEYS_MODE) {
        // a file in it is written for good only when its folder is
        Ok(()) => top.sync()?,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let folder = top.sub(name)?;
    let is = folder.owner()?;
    // root's: init was ended before the last line of this function
    if is != 0 && is != owner.0 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{named} belongs to user {is}, not to {}", owner.0),
        ));
    }
    own_folder(folder.path(), owner, KEYS_MODE)?;
    Ok(folder.path().to_path_buf())
}

/// Whether this server has joined a cluster before, as far as its disks say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Joined {
    Yes,
    /// There are disks, and none of them has anything of a cluster on it for this server.
    NotYet,
    /// No disk is mounted, or one did not answer.
    NotKnown,
}

/// Whether server `server` has joined a cluster before. The disks that are mounted now say it: the program with the keys writes there whether a map has named
/// its server.
pub fn joined(server: u64) -> Joined {
    let ssd = azlin_proto::node_toml::META_MOUNT;
    let ssd = match super::disks::is_mounted(ssd) {
        Some(true) => Some(ssd.to_string()),
        Some(false) => None,
        None => return Joined::NotKnown,
    };
    let Some(disks) = super::disks::mounted_data_dirs() else {
        return Joined::NotKnown;
    };
    let said = ssd.into_iter().chain(disks).map(|disk| {
        let (key, at) = (format!("joined:{disk}"), disk.clone());
        let looked = sys::run_bounded(&key, "joined", KEYS_LIMIT, move || {
            named_on(Path::new(&at), server)
        });
        let why = match looked {
            Bounded::Done(Ok(Named::Yes)) => return Joined::Yes,
            Bounded::Done(Ok(Named::NotYet)) => return Joined::NotYet,
            Bounded::Done(Err(e)) => e.to_string(),
            other => other.unanswered("the disk", KEYS_LIMIT).unwrap_or_default(),
        };
        initwarn!("{disk}: whether this server has joined a cluster before is not known: {why}");
        Joined::NotKnown
    });
    together(said)
}

/// What several disks say together. One that has the numbers of a cluster is enough for a yes, and one that says nothing may have had them.
fn together(said: impl Iterator<Item = Joined>) -> Joined {
    let both = |one: Joined, other: Joined| match (one, other) {
        (Joined::Yes, _) | (_, Joined::Yes) => Joined::Yes,
        (Joined::NotKnown, _) | (_, Joined::NotKnown) => Joined::NotKnown,
        (Joined::NotYet, Joined::NotYet) => Joined::NotYet,
    };
    said.reduce(both).unwrap_or(Joined::NotKnown)
}

/// What the disk at `disk` says about server `server`. A disk without its folder is a new one, or one of another server.
///
/// # Errors
/// Something is there and does not read.
fn named_on(disk: &Path, server: u64) -> io::Result<Named> {
    let folder = match Beneath::open(disk)?.sub(Path::new(&keys_dir(server))) {
        Ok(folder) => folder,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Named::NotYet),
        Err(e) => return Err(e),
    };
    // a copy that newer numbers replaced elsewhere
    match folder.kind(Path::new(pins::OUTDATED)) {
        Ok(_) => return Ok(Named::Yes),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let most = ByteSize::new(pins::FILE_MAX);
    Ok(match folder.read(Path::new(pins::FILE), most) {
        Ok(copy) => pins::named_by(&copy),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Named::NotYet,
        // it is too long, or it is no file: whoever wrote it had numbers, or says that he had
        Err(e) if e.kind() == io::ErrorKind::InvalidInput => Named::Yes,
        Err(e) => return Err(e),
    })
}

/// Unmounts the disk at `target`, and before it the ring that the log shipper sees: with that one left,
/// the kernel would keep the disk in use.
///
/// # Errors
/// One of the two is not unmounted.
pub fn unmount(target: &str) -> io::Result<()> {
    if let Some(ring) = ring_at(target) {
        match sys::umount(&ring) {
            Ok(()) => {
                // an empty folder that stays is used again at the next mount
                let _ = std::fs::remove_dir(&ring);
            }
            // the ring was not shown
            Err(e) if matches!(Errno::from_io_error(&e), Some(Errno::INVAL | Errno::NOENT)) => {}
            Err(e) => return Err(io::Error::new(e.kind(), format!("{ring}: {e}"))),
        }
    }
    sys::umount(target)
}

#[cfg(test)]
#[path = "data_disk_test.rs"]
mod tests;
