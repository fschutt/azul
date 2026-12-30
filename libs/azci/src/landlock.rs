//! What the locks of azci ask about this machine: the Landlock version of its kernel, the key files of the mesh, whose job it is; and the switch that
//! keeps the memory of a process to itself. The locks are in `engine_lock.rs` (the engine of a WASM job), `file_worker.rs` (the files of a job) and
//! `own_box.rs` (a native job).

use std::path::{Path, PathBuf};

/// The Landlock ABI of the kernel; `None` when there is none.
#[cfg(target_os = "linux")]
pub fn abi_version() -> Option<u32> {
    const CREATE_RULESET: libc::c_long = 444;
    const VERSION_FLAG: libc::c_ulong = 1;
    // SAFETY: a call of the version query takes no memory.
    let v = unsafe { libc::syscall(CREATE_RULESET, std::ptr::null::<u8>(), 0usize, VERSION_FLAG) };
    u32::try_from(v).ok().filter(|v| *v >= 1)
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
/// earlier ones (`owner.key`, `owner-NAME-ID.key`). A folder that is not there has none. One that cannot be listed is an error: it can have keys.
pub fn machine_keys_beside(node_key: &Path) -> std::io::Result<Vec<PathBuf>> {
    let Some(folder) = node_key.parent() else { return Ok(Vec::new()) };
    machine_keys_in(folder)
}

/// [`machine_keys_beside`] for the folder itself.
pub fn machine_keys_in(folder: &Path) -> std::io::Result<Vec<PathBuf>> {
    let entries = match std::fs::read_dir(folder) {
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut keys = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_name().to_str().is_some_and(|name| name == "node.key" || (name.starts_with("owner") && name.ends_with(".key"))) {
            keys.push(entry.path());
        }
    }
    keys.sort();
    Ok(keys)
}

#[cfg(test)]
#[path = "landlock_test.rs"]
mod tests;
