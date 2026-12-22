//! The folder of the cache signing key is hidden from the processes of a job.
//!
//! A job of a third party runs as the user of the node. The key that signs the entries of the shared cache lives in a folder of its
//! own (`sign` below the mesh home, see `cache_trust::sign_key_path`). What was tried to keep a job away from it, and why a native job of
//! somebody else is refused on every node all the same ([`jail_for_job`]):
//!
//! * Landlock, a ruleset of the kernel that an unprivileged process puts on itself ([`Jail`]). It only allows, so the ruleset allows
//!   everything beside the hidden folder. A job in it cannot open the key, and it can ask the service manager of the user
//!   (`systemd-run --user`) for a process without the ruleset, which can. The home of the user stays writable too.
//! * A key folder of another user (`azci-sign`, made where `azci install` runs as root). It keeps the signing key, and the keys of the
//!   mesh (`node.key`, `owner.key`) are still the user's.
//!
//! Such jobs come back when they run in the Linux guest or as a user who owns none of the keys. The calls are direct system calls
//! through `libc`; no crate is added.

use std::path::{Path, PathBuf};

/// What keeps the cache signing key of a node from the jobs of somebody else.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Isolation {
    /// The key folder belongs to another user.
    SeparateUser,
}

/// The mode that keeps the key at `key_file` from a job, or the sentence for the refusal.
pub fn require_isolation(key_file: &Path) -> Result<Isolation, String> {
    require_isolation_with(key_file, owner_of(key_file))
}

/// [`require_isolation`] with the owner of the key file given (`None` when it cannot be read). The jail of Landlock counts for nothing here:
/// a process in it asks the service manager of the user (`systemd-run --user`) to start another one, which has no jail and reads the key.
pub fn require_isolation_with(key_file: &Path, owner: Option<u32>) -> Result<Isolation, String> {
    match owner {
        Some(owner) if owner != my_uid() => Ok(Isolation::SeparateUser),
        _ => Err(format!("AzCI: third-party jobs are refused: a job that runs as this user can leave its jail and read the key at {}", key_file.display())),
    }
}

/// The refusal of a native step of somebody else, on every node.
pub const THIRD_PARTY_REFUSED: &str = "AzCI: third-party job refused: a native step of somebody else could read the keys of this machine; azci takes such jobs once they run in the Linux guest";

/// The line for a node whose `ci.toml` still says `[jobs] third_party = true`: at the start of its listener and in `azci check`.
pub fn third_party_notice(settings: &crate::mesh::settings::Settings) -> Option<&'static str> {
    (settings.jobs_third_party == Some(true)).then_some("[jobs] third_party = true of ci.toml has no effect: native jobs of somebody else are refused until they run in the Linux guest")
}

#[cfg(target_os = "linux")]
mod sys {
    pub const CREATE_RULESET: libc::c_long = 444;
    pub const ADD_RULE: libc::c_long = 445;
    pub const RESTRICT_SELF: libc::c_long = 446;
    pub const VERSION_FLAG: libc::c_ulong = 1;
    pub const RULE_PATH_BENEATH: libc::c_int = 1;
    /// The 13 file system rights of the first ABI: execute, write, read, list, remove, make (char, dir, regular, socket, fifo, block, symlink).
    pub const ALL_FS: u64 = (1 << 13) - 1;

    #[repr(C, packed)]
    pub struct PathBeneath {
        pub allowed: u64,
        pub parent_fd: i32,
    }
}

/// The Landlock ABI of the kernel; `None` when there is none.
pub fn abi_version() -> Option<u32> {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: a call of the version query takes no memory.
        let v = unsafe { libc::syscall(sys::CREATE_RULESET, std::ptr::null::<u8>(), 0usize, sys::VERSION_FLAG) };
        u32::try_from(v).ok().filter(|v| *v >= 1)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

fn my_uid() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: getuid has no arguments and cannot fail.
        unsafe { libc::getuid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

fn owner_of(path: &Path) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let folder = path.parent()?;
        std::fs::metadata(folder).ok().map(|m| m.uid())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// The process does not leave a core file and cannot be read through `/proc/PID/mem` or ptrace by a process of the same user (with Yama).
pub fn keep_memory_private() {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: prctl with PR_SET_DUMPABLE and 0 changes a flag of this process only.
        unsafe {
            libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
        }
    }
}

/// A Landlock ruleset that allows everything but the hidden paths. Made in the parent before the job starts ([`Jail::new`]), put on the
/// job in the child between fork and exec ([`Jail::apply`]).
#[derive(Debug)]
pub struct Jail {
    #[cfg(target_os = "linux")]
    ruleset: std::os::fd::OwnedFd,
}

/// The entries of the folders on the way to each hidden path that are not on the way and do not lead into a hidden path.
fn ways_around(hidden: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let hidden: Vec<PathBuf> = hidden.iter().map(|h| h.canonicalize().map_err(|e| format!("{}: {e}", h.display()))).collect::<Result<_, _>>()?;
    let mut allowed: Vec<PathBuf> = Vec::new();
    for one in &hidden {
        let mut folder = PathBuf::from("/");
        for part in one.components().skip(1) {
            let next = folder.join(part);
            let entries = std::fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
            for entry in entries.flatten() {
                let path = entry.path();
                if path == next {
                    continue;
                }
                // a link into a hidden path would give the way back in
                if path.canonicalize().is_ok_and(|real| hidden.iter().any(|h| real.starts_with(h))) {
                    continue;
                }
                allowed.push(path);
            }
            folder = next;
        }
    }
    // a folder on the way to one hidden path is allowed by the listing of another only when it holds no hidden path
    allowed.retain(|p| !hidden.iter().any(|h| h.starts_with(p)));
    allowed.sort();
    allowed.dedup();
    Ok(allowed)
}

impl Jail {
    /// The ruleset that hides the paths in `hidden` (each one exists). Refuses with a sentence when the kernel has no Landlock. It is one
    /// layer of a jail and none by itself, so no job runs in it now (see [`require_isolation_with`]).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn new(hidden: &[PathBuf]) -> Result<Jail, String> {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
            use std::os::unix::ffi::OsStrExt;
            if abi_version().is_none() {
                return Err("Landlock is missing in this kernel".to_string());
            }
            let attr = sys::ALL_FS;
            // SAFETY: the attribute is one u64 (the first ABI), and the size says so.
            let fd = unsafe { libc::syscall(sys::CREATE_RULESET, &attr as *const u64, std::mem::size_of::<u64>(), 0u64) };
            if fd < 0 {
                return Err(format!("landlock_create_ruleset: {}", std::io::Error::last_os_error()));
            }
            // SAFETY: the call returned a new descriptor that nothing else owns.
            let ruleset = unsafe { OwnedFd::from_raw_fd(fd as i32) };
            for path in ways_around(hidden)? {
                let Ok(c) = std::ffi::CString::new(path.as_os_str().as_bytes()) else { continue };
                // SAFETY: c is a NUL-terminated path; O_PATH needs no right on the file.
                let raw = unsafe { libc::open(c.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
                if raw < 0 {
                    continue;
                }
                // SAFETY: open returned a new descriptor that nothing else owns.
                let held = unsafe { OwnedFd::from_raw_fd(raw) };
                let rule = sys::PathBeneath { allowed: sys::ALL_FS, parent_fd: held.as_raw_fd() };
                // SAFETY: the rule struct is the one the kernel names for the type path-beneath.
                let rc = unsafe { libc::syscall(sys::ADD_RULE, ruleset.as_raw_fd(), sys::RULE_PATH_BENEATH, &rule as *const sys::PathBeneath, 0u32) };
                // an entry the kernel does not take as a base (a socket file, say) is left out; the rest of the rules stand
                let _ = rc;
            }
            Ok(Jail { ruleset })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = hidden;
            Err("Landlock is a feature of Linux".to_string())
        }
    }

    /// Puts the ruleset on the process the command starts.
    pub fn apply(&self, command: &mut std::process::Command) {
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            use std::os::unix::process::CommandExt;
            let fd = self.ruleset.as_raw_fd();
            // SAFETY: the closure runs in the child before the program starts and makes two system calls only; the descriptor is
            // open in the child, and the parent keeps the Jail alive until the command has started.
            unsafe {
                command.pre_exec(move || {
                    if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    if libc::syscall(sys::RESTRICT_SELF, fd, 0u32) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = command;
        }
    }
}

/// Whose job it is, decided by the caller from a verified source of the repository (a signed envelope or a forge record), never from
/// the variables of the job.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum JobOwner {
    /// A repository of the owner of this node.
    Own,
    /// Any other repository.
    ThirdParty,
}

/// How a job reached this node.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Arrival {
    /// The user of this node started it on this node, with the command line (`azci run`, `azci ci run`), in any folder, git or not.
    Local,
    /// It came from elsewhere: the mesh, ssh, a forge or a queue.
    Remote,
}

/// Whose job it is. A job that the user of the node starts here is the owner's. A job that arrives from elsewhere is the owner's when the
/// repository the node verified for it belongs to an owner of the node (see [`owner_of_repo`]), and a third party's when it has no
/// verified repository.
pub fn owner_of_job(arrival: Arrival, repo: Option<&str>, owners: &[String]) -> JobOwner {
    match arrival {
        Arrival::Local => JobOwner::Own,
        Arrival::Remote => owner_of_repo(repo, owners),
    }
}

/// Whose job a repository's job is: the owner's when the owner part of `repo` (`owner/name`, as the node read it from the `origin`
/// remote of the checkout it starts the job in, see `native_policy::repo_of_remote` and `repo_of_job`) is one of `owners`. A job
/// without a known repository is a third party's.
pub fn owner_of_repo(repo: Option<&str>, owners: &[String]) -> JobOwner {
    let owner = repo.and_then(|r| r.split_once('/')).map(|(owner, _)| owner.to_ascii_lowercase());
    match owner {
        Some(owner) if owners.iter().any(|o| *o == owner) => JobOwner::Own,
        _ => JobOwner::ThirdParty,
    }
}

/// The jail for the steps of one native job. The jobs of the owner run as they did (`Ok(None)`). A third-party job is refused on every node,
/// whatever `[jobs] third_party` says (`accepts`): the jail of Landlock can be left ([`require_isolation_with`]), and a key folder of
/// another user leaves the keys of the mesh (`node.key`, `owner.key`) open.
pub fn jail_for_job(owner: JobOwner, accepts: bool, get: &dyn Fn(&str) -> Option<String>) -> Result<Option<Jail>, String> {
    if owner == JobOwner::Own {
        return Ok(None);
    }
    if accepts {
        if let Some(key) = crate::cache_trust::sign_key_path(get) {
            require_isolation(&key)?;
        }
    }
    Err(THIRD_PARTY_REFUSED.to_string())
}

#[cfg(test)]
#[path = "landlock_test.rs"]
mod tests;
