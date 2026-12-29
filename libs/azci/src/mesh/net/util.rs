//! Small things every part of the mesh uses: the folder of its files and hex. The folder is a value that the commands pass down.

use std::{path::PathBuf, sync::Arc};

use azul_storage::{key_file::NoKeyring, keyring::KeyringStore};

use super::custody;
use crate::keychain::Dialogs;

/// An error of any library as the text the commands of AzCI pass on.
pub fn s<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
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
#[derive(Clone)]
pub struct Home {
    pub dir: PathBuf,
    /// Where the keys of this machine are ([`super::custody`]).
    keys: Arc<dyn KeyringStore>,
    /// A key file moves into the keyring when it is read: a command of the person, where the rule says so.
    moves: bool,
    /// A new key goes into the keyring: where the rule says so.
    stores: bool,
    /// A key that is not there is made: azci, and the approval in AzWorkspace.
    makes: bool,
}

impl std::fmt::Debug for Home {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Home").field("dir", &self.dir).finish_non_exhaustive()
    }
}

impl Home {
    /// The home of a command the person typed: the keyring may ask them.
    pub fn open() -> Result<Home, String> {
        Home::open_for(Dialogs::Allowed)
    }

    /// The home of the listener and of the follower of a job: the keyring never asks, and no key moves.
    pub fn open_quietly() -> Result<Home, String> {
        Home::open_for(Dialogs::Never)
    }

    fn open_for(dialogs: Dialogs) -> Result<Home, String> {
        let get = |name: &str| std::env::var(name).ok();
        let dir = Home::dir_in(&get)?;
        let home = Home::by_rule(dir, crate::keychain::machine_keys(dialogs), custody::rule_here(&get));
        Ok(if dialogs == Dialogs::Allowed { home } else { home.quiet() })
    }

    /// The home in `dir` with the keyring `system`. `files`: why no key goes into it (`custody::file_rule`). The keys that are there already are
    /// read there all the same.
    pub fn by_rule(dir: PathBuf, system: Arc<dyn KeyringStore>, files: Option<&'static str>) -> Home {
        let keys = if files.is_none() || custody::has_reference(&dir) { system } else { Arc::new(NoKeyring) };
        Home { moves: files.is_none(), stores: files.is_none(), ..Home::with_keys(dir, keys) }
    }

    /// This home for work that no person watches: no key moves.
    pub fn quiet(self) -> Home {
        Home { moves: false, ..self }
    }

    /// The folder of the mesh's files as the environment `get` names it.
    pub fn dir_in(get: &dyn Fn(&str) -> Option<String>) -> Result<PathBuf, String> {
        match get("AZCI_MESH_HOME").filter(|v| !v.is_empty()) {
            Some(dir) => std::path::absolute(dir).map_err(s),
            None => crate::nodehome::node_dir_in(get),
        }
    }

    /// The home in `dir` with its keys in the keyring `keys`. An entry is asked of the system once per home.
    pub fn with_keys(dir: PathBuf, keys: Arc<dyn KeyringStore>) -> Home {
        Home { dir, keys: Arc::new(custody::Once::new(keys)), moves: true, stores: true, makes: true }
    }

    /// The home in `dir` for another program than azci (AzWorkspace): it reads the keys in the keyring `keys` and in the files,
    /// and moves none, because the azci of this computer may have no keyring.
    pub fn for_reading(dir: PathBuf, keys: Arc<dyn KeyringStore>) -> Home {
        Home { moves: false, makes: false, ..Home::with_keys(dir, crate::keychain::keys_for_another_program(keys)) }
    }

    /// [`Home::for_reading`] for the button that approves: a computer that has no key yet gets one, in a file for this user alone, where the azci of the
    /// computer finds it.
    pub fn for_signing(dir: PathBuf, keys: Arc<dyn KeyringStore>) -> Home {
        Home { makes: true, stores: false, ..Home::for_reading(dir, keys) }
    }

    pub(super) fn moves_keys(&self) -> bool {
        self.moves
    }

    pub(super) fn stores_keys(&self) -> bool {
        self.stores
    }

    pub(super) fn makes_keys(&self) -> bool {
        self.makes
    }

    /// The home in `dir` on a machine without a keyring.
    pub fn without_keyring(dir: PathBuf) -> Home {
        Home::with_keys(dir, Arc::new(NoKeyring))
    }

    #[cfg(test)]
    pub fn at(dir: PathBuf) -> Home {
        Home::without_keyring(dir)
    }

    /// The keyring of the keys of this machine.
    pub(super) fn keyring(&self) -> &dyn KeyringStore {
        self.keys.as_ref()
    }

    /// The device key: the id on the network and the key that signs.
    pub fn key_file(&self) -> PathBuf {
        self.dir.join("node.key")
    }

    /// The signed list of the members of the network, as the owner signed it (`members.rs`).
    pub fn members_file(&self) -> PathBuf {
        self.dir.join("members.list")
    }

    /// The name of the network and the public keys of its owner: whose signature counts. A machine is in a network when this file is there.
    pub fn network_file(&self) -> PathBuf {
        self.dir.join("network.json")
    }

    /// The public keys of the members that this machine has talked to.
    pub fn member_keys_file(&self) -> PathBuf {
        self.dir.join("member-keys.json")
    }

    /// What each machine of the network may do as a runner, as the owner signed it (`rights.rs`).
    /// What the person at this machine says to native jobs of other machines.
    pub fn native_file(&self) -> PathBuf {
        self.dir.join("native-from-members")
    }

    pub fn rights_file(&self) -> PathBuf {
        self.dir.join("rights.json")
    }

    /// The highest number of the settings this machine has seen, since when, and the last ones it refused.
    pub fn rights_state_file(&self) -> PathBuf {
        self.dir.join("rights.state.json")
    }

    /// What was approved on this machine alone, for a machine in no network and for repositories without an address (`approved.rs`).
    pub fn approvals_file(&self) -> PathBuf {
        self.dir.join("approvals.json")
    }

    /// The highest number of these approvals that this machine has signed.
    pub fn approvals_floor_file(&self) -> PathBuf {
        self.dir.join("approvals.floor")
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
        crate::private::make_folder(&self.dir).map_err(|e| format!("{}: {e}", self.dir.display()))?;
        #[cfg(unix)]
        {
            use std::{fs, os::unix::fs::PermissionsExt};
            fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700)).map_err(|e| format!("{}: {e} (the folder of the keys of this machine has to be closed to other users)", self.dir.display()))?;
        }
        Ok(())
    }
}

/// Whether a path of a tree is a plain relative path: no root, no `..`, no empty part, no NUL, not too long.
pub fn plain_relative(path: &str) -> bool {
    // on Windows a backslash is a separator too, and a colon names a drive or a stream
    if cfg!(windows) && path.contains(['\\', ':']) {
        return false;
    }
    if path.is_empty() || path.len() > super::limits::MAX_PATH_BYTES || path.contains('\0') || path.starts_with('/') {
        return false;
    }
    path.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

#[cfg(test)]
#[path = "util_test.rs"]
mod tests;
