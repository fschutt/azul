//! A document of this device that others join: a space of its own, in a folder beside the document, which this
//! device serves to whoever has a link (`azlin_space_kit::desk`). When it is moved to a shared drive one day, it is a
//! space like any other.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use azlin_space_kit::{Host, Service, ServiceFolder, Space};
use azlin_together::{Document, Setup};
use azul_storage::{keyring::KeyringStore, meta::RestoreSource, DriveError};

/// The space, and the document in it.
const SPACE: &str = "document";
const DOCUMENT: &str = "text";
/// What the keyring keeps for this device in this document, beside the keys of the space.
const DEVICE: &str = "azlin-together device ";

/// Where a document that others join lies on this device.
#[derive(Clone)]
pub struct Home {
    /// The folder of the document's space.
    pub folder: PathBuf,
    /// A folder of this device alone, for what is no secret.
    pub state: PathBuf,
    pub keyring: Arc<dyn KeyringStore>,
    /// What this person is called.
    pub name: String,
}

impl Home {
    fn service(&self) -> String {
        format!("folder:{}", self.folder.display())
    }

    fn space(&self) -> Result<Space, DriveError> {
        std::fs::create_dir_all(&self.folder)?;
        let host = Host {
            drive: Arc::new(ServiceFolder::new(&self.folder)),
            keyring: Arc::clone(&self.keyring),
            state: self.state.clone(),
            service: self.service(),
            device: self.name.clone(),
            cache: None,
            // gate:restore-none allow: a folder of this device has no token server that announces a restore [X-DELTA-AZDRIVE-SYNC-3]
            restore: RestoreSource::none("a folder of this device has no token server to ask"),
            link_base: self.service(),
            recheck: Duration::from_secs(5),
        };
        Service::connect(host, &self.name)?.space(SPACE, true)
    }

    /// Whether the document was opened to others before.
    #[must_use]
    pub fn is_there(folder: &Path) -> bool {
        folder.join("people").is_dir()
    }

    /// Opens it.
    #[must_use]
    pub fn setup(&self) -> Setup {
        let home = self.clone();
        Setup::Drive(Box::new(move || -> Result<Document, DriveError> { home.space()?.document(DOCUMENT) }))
    }
}

/// What this device is in one document: the secret key of its endpoint, and the number of its person as a guest. Made
/// once and kept in the keyring, so that its place stays the same and nobody matches it with another document.
/// Not to be called from a callback: the keyring may ask the person.
///
/// # Errors
///
/// The keyring gives and takes nothing.
pub fn device(keyring: &dyn KeyringStore, document: &str) -> Result<([u8; 32], [u8; 16]), String> {
    let entry = format!("{DEVICE}{document}");
    let kept = keyring.get(&entry).map_err(|e| e.to_string())?;
    let kept = kept.as_deref().and_then(azul_room_core::crypto::unhex).and_then(|b| <[u8; 48]>::try_from(b).ok());
    let all = match kept {
        Some(all) => all,
        None => {
            let mut all = [0u8; 48];
            azul_room_core::crypto::random_bytes(&mut all).map_err(|e| e.to_string())?;
            keyring.set(&entry, &azul_room_core::crypto::hex(&all)).map_err(|e| e.to_string())?;
            all
        }
    };
    let (mut key, mut guest) = ([0u8; 32], [0u8; 16]);
    key.copy_from_slice(&all[..32]);
    guest.copy_from_slice(&all[32..]);
    Ok((key, guest))
}

#[cfg(test)]
mod tests {
    use azul_storage::{keyring::MemoryKeyring, testing::TempDir};

    use super::*;

    #[test]
    fn a_device_is_the_same_the_next_time_and_another_one_in_another_document() {
        let keyring = MemoryKeyring::new();
        let first = device(&keyring, "a").unwrap();
        assert_eq!(device(&keyring, "a").unwrap(), first);
        assert_ne!(device(&keyring, "b").unwrap().0, first.0);
    }

    #[test]
    fn a_document_at_home_opens_again_and_makes_links() {
        let (folder, state) = (TempDir::new("together-home"), TempDir::new("together-state"));
        let home = Home {
            folder: folder.path().join("space"),
            state: state.path().to_path_buf(),
            keyring: Arc::new(MemoryKeyring::new()),
            name: String::from("Anna"),
        };
        assert!(!Home::is_there(&home.folder));
        let open = |home: &Home| match home.setup() {
            Setup::Drive(mut open) => open().unwrap(),
            Setup::Invited { .. } => panic!(),
        };
        let link = open(&home).make_link(azlin_together::Right::Edit, 0).unwrap();
        assert!(Home::is_there(&home.folder));
        assert_eq!(open(&home).links().len(), 1);
        assert_eq!(open(&home).links()[0].id, link.id);
    }
}
