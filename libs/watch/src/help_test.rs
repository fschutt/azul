//! What the tests of this crate share.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

use azlin_mesh::{Id, SUITE};
use azul_crypto::{
    rng::OsRng,
    sig::{sig_keygen, SigningKeys, VerifyKeys},
};

use crate::{
    alert::{Alert, What},
    desk::{Desk, Members},
};

pub const NOW: u64 = 1_800_000_000_000;
pub const NET: &str = "main";

/// A folder of its own for a test. It is taken away at the end.
pub struct Folder(pub PathBuf);

impl Folder {
    pub fn new() -> Folder {
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!("azlin-watch-test-{}-{}", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    pub fn write(&self, name: &str, text: impl AsRef<[u8]>) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // drop: the folder of the computer for such files is emptied by itself
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn keys() -> (VerifyKeys, SigningKeys) {
    sig_keygen(SUITE, &mut OsRng).unwrap()
}

/// Two servers of one network and their owner.
pub struct Net {
    pub owner: Arc<SigningKeys>,
    pub one: Arc<SigningKeys>,
    pub two: Arc<SigningKeys>,
    pub folder: Folder,
}

pub fn id(keys: &SigningKeys) -> Id {
    Id::of(&keys.verify_keys())
}

impl Net {
    pub fn new() -> Net {
        Net { owner: Arc::new(keys().1), one: Arc::new(keys().1), two: Arc::new(keys().1), folder: Folder::new() }
    }

    pub fn members(&self) -> Members {
        let list: BTreeMap<String, String> = [(id(&self.one).to_string(), "one".to_string()), (id(&self.two).to_string(), "two".to_string())].into();
        Arc::new(move || Ok(list.clone()))
    }

    fn desk(&self, name: &str, keys: &SigningKeys) -> Desk {
        Desk::new(&self.folder.0.join(name), NET, &id(keys), self.owner.verify_keys().clone(), self.members())
    }

    pub fn desk_one(&self) -> Desk {
        self.desk("one", &self.one)
    }

    pub fn desk_two(&self) -> Desk {
        self.desk("two", &self.two)
    }
}

pub fn alert(keys: &SigningKeys, number: u64, what: What) -> Alert {
    Alert { server: id(keys).to_string(), network: NET.to_string(), boot: 0xabc, number, at_ms: NOW, version: "0.2.0+g1a2b3c".to_string(), what, times: 1, evidence: Vec::new() }
}

/// A file with the rights of a program.
#[cfg(unix)]
pub fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// The number of the account whose folder this is.
#[cfg(unix)]
pub fn owner_of(path: &Path) -> u32 {
    std::os::unix::fs::MetadataExt::uid(&fs::metadata(path).unwrap())
}

/// Windows has no such number, and the watch reads no owner there.
#[cfg(not(unix))]
pub fn owner_of(_: &Path) -> u32 {
    0
}
