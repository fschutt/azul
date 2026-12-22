use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use azul_storage::{
    keyring::{KeyringError, KeyringStore},
    testing::TempDir,
};

use super::{accounts_dir, password_key, Account, AccountError, Accounts};
use crate::{
    client::Kind,
    discover::{discover, Names, Question},
    fake::{Fake, Ways},
    http::Http,
};

/// A keyring in memory.
#[derive(Default)]
pub(crate) struct MemoryRing(pub Mutex<BTreeMap<String, String>>, pub bool);

impl KeyringStore for MemoryRing {
    fn get(&self, key: &str) -> Result<Option<String>, KeyringError> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }

    fn set(&self, key: &str, secret: &str) -> Result<(), KeyringError> {
        if self.1 {
            return Err(KeyringError::Denied);
        }
        self.0.lock().unwrap().insert(key.into(), secret.into());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), KeyringError> {
        self.0.lock().unwrap().remove(key);
        Ok(())
    }
}

struct NoNames;

impl Names for NoNames {
    fn srv(&self, _: &str) -> Vec<(String, u16)> {
        Vec::new()
    }

    fn txt(&self, _: &str) -> Vec<String> {
        Vec::new()
    }
}

fn try_add(accounts: &Accounts, server: &Arc<Fake>, ring: &MemoryRing) -> Result<Account, AccountError> {
    let http: Arc<dyn Http> = server.clone();
    let question = Question { address: server.user.clone(), password: server.password.clone(), ..Question::default() };
    let found = discover(&question, &http, &NoNames).unwrap();
    accounts.add("ann@example.org", &found, &[], &server.password, ring, |_, about| !about.shared)
}

/// The account of `server`, found and kept.
pub(crate) fn added(accounts: &Accounts, server: &Arc<Fake>, ring: &MemoryRing) -> Account {
    try_add(accounts, server, ring).unwrap()
}

fn server() -> Arc<Fake> {
    let server = Arc::new(Fake::new("example.org", "ann@example.org", "s3cret-word", Ways::default()));
    let _ = server.collection(Kind::Contacts, "book");
    let _ = server.collection(Kind::Events, "home");
    server
}

/// Every file below `dir`.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(files(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[test]
fn an_account_is_kept_without_its_password() {
    let dir = TempDir::new("dav-accounts");
    let (accounts, ring) = (Accounts::new(dir.path()), MemoryRing::default());
    let account = added(&accounts, &server(), &ring);
    assert_eq!(accounts.load().0, vec![account.clone()]);
    assert_eq!(ring.get(&password_key(&account.id)).unwrap().as_deref(), Some("s3cret-word"));
    for file in files(dir.path()) {
        assert!(!String::from_utf8_lossy(&std::fs::read(&file).unwrap()).contains("s3cret-word"), "{}", file.display());
    }
    assert!(account.collections.iter().all(|c| c.chosen && azul_storage::ids::is_uuid(&c.id)));
    assert!(matches!(try_add(&accounts, &server(), &ring), Err(AccountError::Twice)));
}

#[test]
fn a_keyring_that_refuses_leaves_no_account() {
    let dir = TempDir::new("dav-accounts");
    let accounts = Accounts::new(dir.path());
    let ring = MemoryRing(Mutex::default(), true);
    assert!(matches!(try_add(&accounts, &server(), &ring), Err(AccountError::Keyring(_))));
    assert!(accounts.load().0.is_empty());
}

#[test]
fn an_account_goes_when_neither_app_uses_it() {
    let dir = TempDir::new("dav-accounts");
    let (accounts, ring) = (Accounts::new(dir.path()), MemoryRing::default());
    let account = added(&accounts, &server(), &ring);
    let book = account.of(Kind::Contacts).next().unwrap().clone();
    let shelf = accounts.shelf(&account.id, &book).unwrap();
    shelf.add(&book.at().unwrap(), "x").unwrap();
    accounts.remove(&account.id, Kind::Contacts, &ring).unwrap();
    assert!(shelf.load().unwrap().items.is_empty());
    let left = accounts.load().0.remove(0);
    assert_eq!((left.chosen(Kind::Contacts).count(), left.chosen(Kind::Events).count()), (0, 1));
    assert!(ring.get(&password_key(&account.id)).unwrap().is_some(), "the calendar still needs it");
    accounts.remove(&account.id, Kind::Events, &ring).unwrap();
    assert!(accounts.load().0.is_empty());
    assert_eq!(ring.get(&password_key(&account.id)).unwrap(), None);
}

#[test]
fn a_book_not_chosen_any_more_leaves_the_device() {
    let dir = TempDir::new("dav-accounts");
    let (accounts, ring) = (Accounts::new(dir.path()), MemoryRing::default());
    let account = added(&accounts, &server(), &ring);
    let book = account.of(Kind::Contacts).next().unwrap().clone();
    let shelf = accounts.shelf(&account.id, &book).unwrap();
    shelf.add(&book.at().unwrap(), "x").unwrap();
    let account = accounts.choose(&account.id, &book.id, false).unwrap();
    assert!(!account.of(Kind::Contacts).next().unwrap().chosen);
    assert!(shelf.load().unwrap().items.is_empty());
}

#[test]
fn a_file_of_a_newer_version_is_said_and_left() {
    let dir = TempDir::new("dav-accounts");
    let (accounts, ring) = (Accounts::new(dir.path()), MemoryRing::default());
    let account = added(&accounts, &server(), &ring);
    let path = dir.path().join(&account.id).join("account.json");
    let newer = std::fs::read_to_string(&path).unwrap().replace("\"version\": 1", "\"version\": 2");
    std::fs::write(&path, &newer).unwrap();
    let (all, problems) = accounts.load();
    assert!(all.is_empty() && problems.len() == 1, "{problems:?}");
    assert!(accounts.update(&account.id, |a| a.name = "x".into()).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), newer);
}

#[test]
fn the_accounts_are_beside_the_data_folder_and_a_second_profile_has_its_own() {
    let data = PathBuf::from("/home/ann/.local/share");
    let usual = accounts_dir(Some(data.clone()), &data.join("Azlin"));
    assert_eq!(usual, data.join("AzlinAccounts"));
    let other = accounts_dir(Some(data.clone()), Path::new("/tmp/try"));
    assert!(other.starts_with(&usual) && other != usual);
    assert!(!usual.starts_with(data.join("Azlin")));
}
