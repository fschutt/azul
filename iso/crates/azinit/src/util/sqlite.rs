//! How the node opens its SQLite databases (a disk's shard index, meta.db, the raft log).

use std::path::Path;

/// Opens the database at `path` for reading and writing (created when missing) through SQLite's
/// `unix-excl` VFS. That VFS holds one lock for the whole process and keeps a WAL database's
/// index of the log in this process's memory, where the default VFS maps a `-shm` file beside the
/// database. That file would lie on a data disk (on a server without an SSD), and once the disk
/// is gone a write to the mapping is SIGBUS for the whole node instead of an I/O error for one
/// disk. Every connection of the process shares the lock and the in-memory index, so a reader
/// still reads while a writer commits; another process cannot open the database meanwhile.
pub fn open(path: &Path) -> rusqlite::Result<rusqlite::Connection> {
    rusqlite::Connection::open_with_flags_and_vfs(path, rusqlite::OpenFlags::default(), VFS)
}

#[cfg(unix)]
const VFS: &str = "unix-excl";
#[cfg(not(unix))]
const VFS: &str = "win32";
