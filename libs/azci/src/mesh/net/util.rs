//! Small things every part of the mesh uses: the folder of its files, hex, the clock, files that are written whole or
//! not at all. No global state: the folder is a value that the commands pass down.

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// An error of any library as the text the commands of AzCI pass on.
pub fn s<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// Seconds since 1970 by this machine's clock.
pub fn now_s() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Lower case hex.
pub fn hex(bytes: &[u8]) -> String {
    azul_crypto::vectors::encode_hex(bytes)
}

/// Bytes of a hex text of at most `max_bytes` bytes.
pub fn unhex(text: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    if text.len() > max_bytes.saturating_mul(2) {
        return Err(format!("a hex text of {} characters is over the cap of {} bytes", text.len(), max_bytes));
    }
    azul_crypto::vectors::decode_hex(text).ok_or_else(|| "not hex".to_string())
}

/// Exactly 32 bytes of hex.
pub fn unhex32(text: &str) -> Result<[u8; 32], String> {
    let bytes = unhex(text, 32)?;
    <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| "not 32 bytes".to_string())
}

/// The folder of the mesh's files: `$AZCI_MESH_HOME`, else the node folder.
#[derive(Clone, Debug)]
pub struct Home {
    pub dir: PathBuf,
}

impl Home {
    pub fn open() -> Result<Home, String> {
        Home::open_in(&|name| std::env::var(name).ok())
    }

    pub fn open_in(get: &dyn Fn(&str) -> Option<String>) -> Result<Home, String> {
        if let Some(dir) = get("AZCI_MESH_HOME").filter(|v| !v.is_empty()) {
            return Ok(Home { dir: std::path::absolute(dir).map_err(s)? });
        }
        Ok(Home { dir: crate::nodehome::node_dir_in(get)? })
    }

    #[cfg(test)]
    pub fn at(dir: PathBuf) -> Home {
        Home { dir }
    }

    /// The device key: the id on the network and the key that signs.
    pub fn key_file(&self) -> PathBuf {
        self.dir.join("node.key")
    }

    /// The signed list of the members of the mesh, as the owner signed it.
    pub fn members_file(&self) -> PathBuf {
        self.dir.join("members.json")
    }

    /// The name and the short id of the network, as the last list that this machine kept names them.
    pub fn network_file(&self) -> PathBuf {
        self.dir.join("network.json")
    }

    /// The key of the owner: only the founder has it.
    pub fn owner_key_file(&self) -> PathBuf {
        self.dir.join("owner.key")
    }

    /// The requests to join that a serving machine holds open: one file each, and the decisions of the commands.
    pub fn requests_dir(&self) -> PathBuf {
        self.dir.join("requests")
    }

    /// Where machines were last seen on the network, by id.
    pub fn hints_file(&self) -> PathBuf {
        self.dir.join("hints.json")
    }

    /// The files by hash that came over the network.
    pub fn blobs_dir(&self) -> PathBuf {
        self.dir.join("blobs")
    }

    /// The releases of azci this machine holds for the others: one signed record for each target and the file by hash.
    pub fn releases_dir(&self) -> PathBuf {
        self.dir.join("releases")
    }

    /// What the listener service renews while it serves: its UDP port, its process and the time.
    pub fn listening_file(&self) -> PathBuf {
        self.dir.join("listening")
    }

    /// The firewall rule azci made for the port of the listener (`firewall.rs`).
    pub fn firewall_file(&self) -> PathBuf {
        self.dir.join("firewall")
    }

    /// The nonces of the jobs a box has seen.
    pub fn nonces_file(&self) -> PathBuf {
        self.dir.join("nonces.log")
    }

    /// Which machine sent each job that runs on this box.
    pub fn senders_file(&self) -> PathBuf {
        self.dir.join("senders.log")
    }

    /// Makes the folder and closes it to other users (mode 0700 on Unix, at every call). An error names the reason the folder stays
    /// open: the keys in it would be open to the other accounts of the machine.
    pub fn ensure(&self) -> Result<(), String> {
        fs::create_dir_all(&self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700)).map_err(|e| format!("{}: {e} (the folder of the keys of this machine has to be closed to other users)", self.dir.display()))?;
        }
        Ok(())
    }
}

/// A file that holds a key is for this user alone: on Unix an error names the file and its mode when a bit of the group or of
/// the others is set.
pub fn check_private(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err(format!("{} has the mode {mode:04o}: a key file is for this user alone (`chmod 600 {}` closes it)", path.display(), path.display()));
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn create_private(part: &Path) -> std::io::Result<fs::File> {
    let _ = fs::remove_file(part);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(part)
}

/// Writes a file whole or not at all, readable by this user only (mode 0600 from the first byte).
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or_else(|| format!("{}: no folder", path.display()))?;
    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    // the part is this thread's own: two threads that write one file would otherwise take each other's part away
    let thread: String = format!("{:?}", std::thread::current().id()).chars().filter(|c| c.is_ascii_digit()).collect();
    let part = parent.join(format!(".{name}.{}.{thread}.part", std::process::id()));
    let failed = |e: std::io::Error| format!("{}: {e}", part.display());
    let mut file = create_private(&part).map_err(failed)?;
    file.write_all(bytes).map_err(failed)?;
    file.sync_all().map_err(failed)?;
    drop(file);
    fs::rename(&part, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The bytes of a file of at most `max` bytes.
pub fn read_capped(path: &Path, max: usize) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(max as u64 + 1).read_to_end(&mut bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() > max {
        return Err(format!("{} is larger than {max} bytes", path.display()));
    }
    Ok(bytes)
}

/// Whether a path of a tree is a plain relative path: no root, no `..`, no empty part, no NUL, not too long.
pub fn plain_relative(path: &str) -> bool {
    if path.is_empty() || path.len() > super::limits::MAX_PATH_BYTES || path.contains('\0') || path.starts_with('/') {
        return false;
    }
    path.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

#[cfg(test)]
#[path = "util_test.rs"]
mod tests;
