//! The folder of the cache signing key is hidden from the processes of a job.
//!
//! A job of a third party runs as the user of the node. The key that signs the entries of the shared cache lives in a folder of its
//! own (`sign` below the mesh home, see `cache_trust::sign_key_path`). Two ways keep a job away from it:
//!
//! * Mode A (no root needed): Landlock, a ruleset of the kernel that an unprivileged process puts on itself. Landlock only allows, so
//!   the ruleset allows everything beside the hidden folder: each folder on the way to it is listed and every entry that is not on the
//!   way gets all rights. The key folder, and the folders on the way, are not allowed. A job cannot read the key, and with Yama
//!   (`ptrace_scope` 1 or more) it cannot read the memory of the process that holds it either; that process is not dumpable.
//! * Mode B: the key folder belongs to another user (`azci-sign`, made where `azci install` runs as root).
//!
//! A node that has neither mode refuses a third-party job with one line ([`require_isolation`], [`jail_for_job`]). The calls are direct system calls
//! through `libc`; no crate is added.

use std::path::{Path, PathBuf};

/// The line that says why jobs of third parties are refused, or `Ok` with the mode that keeps the key apart.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Isolation {
    /// Landlock of this kernel (the ABI number) and Yama keep the key from the job.
    Landlock(u32),
    /// The key folder belongs to another user.
    SeparateUser,
}

/// The mode that keeps the key at `key_file` from a job, or the sentence for the refusal: what is missing.
pub fn require_isolation(key_file: &Path) -> Result<Isolation, String> {
    require_isolation_with(key_file, abi_version(), yama_scope(), owner_of(key_file))
}

/// [`require_isolation`] with the facts given: the Landlock ABI (`None` when the kernel has none), the value of
/// `/proc/sys/kernel/yama/ptrace_scope` (`None` when Yama is missing), and the owner of the key file (`None` when it cannot be read).
pub fn require_isolation_with(key_file: &Path, abi: Option<u32>, yama: Option<u32>, owner: Option<u32>) -> Result<Isolation, String> {
    if let Some(owner) = owner {
        if owner != my_uid() {
            return Ok(Isolation::SeparateUser);
        }
    }
    let mut missing = Vec::new();
    if abi.is_none() {
        missing.push("Landlock in the kernel".to_string());
    }
    match yama {
        None => missing.push("Yama (ptrace_scope)".to_string()),
        Some(0) => missing.push("Yama ptrace_scope 1 or more (it is 0)".to_string()),
        Some(_) => {}
    }
    match (abi, missing.is_empty()) {
        (Some(abi), true) => Ok(Isolation::Landlock(abi)),
        _ => Err(format!(
            "AzCI: third-party jobs are refused: the key at {} is not kept apart from them (missing: {}; or a key folder of another user, azci-sign)",
            key_file.display(),
            missing.join(", ")
        )),
    }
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

/// The value of `/proc/sys/kernel/yama/ptrace_scope`.
pub fn yama_scope() -> Option<u32> {
    std::fs::read_to_string("/proc/sys/kernel/yama/ptrace_scope").ok()?.trim().parse().ok()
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
    /// The ruleset that hides the paths in `hidden` (each one exists). Refuses with a sentence when the kernel has no Landlock.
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

/// The key files of the mesh in the folder of `node_key`: the key of this machine, and the owner keys of its network and of
/// earlier ones (`owner.key`, `owner-NAME-ID.key`).
pub fn machine_keys_beside(node_key: &Path) -> Vec<PathBuf> {
    let Some(entries) = node_key.parent().and_then(|folder| std::fs::read_dir(folder).ok()) else { return Vec::new() };
    let mut keys: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| entry.file_name().to_str().is_some_and(|name| name == "node.key" || (name.starts_with("owner") && name.ends_with(".key"))))
        .map(|entry| entry.path())
        .collect();
    keys.sort();
    keys
}

/// The first bytes of a key file that only names an entry of the keyring (`azul_storage::key_file::REFERENCE_HEADER`, a crate that not every
/// build of azci has).
const REFERENCE: &[u8] = b"azlin-key-ref ";

/// Whether the key of `file` is an entry of the keyring, and the file only names it.
fn is_in_the_keyring(file: &Path) -> bool {
    use std::io::Read;
    let mut start = [0u8; REFERENCE.len()];
    std::fs::File::open(file).and_then(|mut file| file.read_exact(&mut start)).is_ok() && start == REFERENCE
}

/// The jail for the steps of one job. The jobs of the owner run as they did (`Ok(None)`). A third-party job needs a node whose `ci.toml`
/// takes such jobs (`accepts`, `[jobs] third_party = true`), else it is refused with one line; and it needs a mode that keeps the
/// cache signing key apart ([`require_isolation`]), else it is refused with the line that names the blocker. In mode A the job runs
/// under a jail that hides the folder of the key and the keys of the mesh; in mode B the key folder belongs to another user already.
///
/// A machine whose keys are in the keyring takes no third-party job: the keyring answers every program of the user, and Landlock hides files,
/// not the socket or the service it is asked through.
pub fn jail_for_job(owner: JobOwner, accepts: bool, get: &dyn Fn(&str) -> Option<String>) -> Result<Option<Jail>, String> {
    if owner == JobOwner::Own {
        return Ok(None);
    }
    if !accepts {
        return Err("AzCI: third-party job refused: this node takes third-party jobs when its ci.toml says [jobs] third_party = true".to_string());
    }
    let machine_keys = crate::cache_trust::node_key_path(get).map(|p| machine_keys_beside(&p)).unwrap_or_default();
    if let Some(file) = machine_keys.iter().find(|file| is_in_the_keyring(file)) {
        return Err(format!(
            "AzCI: third-party job refused: the key of {} is in the keyring, and a job of this user can ask the keyring (azci set keys file)",
            file.display()
        ));
    }
    let key = crate::cache_trust::sign_key_path(get).ok_or("AzCI: third-party job refused: no folder for the cache signing key (set AZCI_HOME)")?;
    match require_isolation(&key).map_err(|line| line.replacen("third-party jobs are refused", "third-party job refused", 1))? {
        Isolation::SeparateUser => Ok(None),
        Isolation::Landlock(_) => {
            let mut hidden: Vec<PathBuf> = Vec::new();
            hidden.extend(key.parent().map(Path::to_path_buf).filter(|p| p.exists()));
            hidden.extend(machine_keys);
            if hidden.is_empty() {
                return Ok(None);
            }
            Jail::new(&hidden).map(Some).map_err(|why| format!("AzCI: third-party job refused: the jail of the key folder failed ({why})"))
        }
    }
}

#[cfg(test)]
#[path = "landlock_test.rs"]
mod tests;
