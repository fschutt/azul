use std::{cell::RefCell, collections::BTreeMap};

use azul_crypto::rng::testing::SeqRng;
use azul_storage::keyring::{KeyringError, MemoryKeyring};

use super::*;
use crate::fake::FakeEngine;

#[derive(Default)]
struct Folder(RefCell<BTreeMap<String, Vec<u8>>>);

impl KeyFiles for Folder {
    fn read(&self, name: &str) -> std::io::Result<Option<Vec<u8>>> {
        Ok(self.0.borrow().get(name).cloned())
    }
    fn write(&self, name: &str, bytes: &[u8]) -> std::io::Result<()> {
        self.0.borrow_mut().insert(name.into(), bytes.to_vec());
        Ok(())
    }
    fn remove(&self, name: &str) -> std::io::Result<()> {
        self.0.borrow_mut().remove(name);
        Ok(())
    }
}

/// A keyring that takes an entry and does not keep it.
struct Forgetful;

impl KeyringStore for Forgetful {
    fn get(&self, _: &str) -> Result<Option<String>, KeyringError> {
        Ok(None)
    }
    fn set(&self, _: &str, _: &str) -> Result<(), KeyringError> {
        Ok(())
    }
    fn delete(&self, _: &str) -> Result<(), KeyringError> {
        Ok(())
    }
}

/// No keyring on this system.
struct Absent;

impl KeyringStore for Absent {
    fn get(&self, _: &str) -> Result<Option<String>, KeyringError> {
        Err(KeyringError::Unavailable)
    }
    fn set(&self, _: &str, _: &str) -> Result<(), KeyringError> {
        Err(KeyringError::Unavailable)
    }
    fn delete(&self, _: &str) -> Result<(), KeyringError> {
        Err(KeyringError::Unavailable)
    }
}

const ADA: &str = "ada@example.org";

fn key(seed: u8) -> SecretKey {
    FakeEngine::key(seed, "Ada <ada@example.org>")
}

fn rng() -> SeqRng {
    SeqRng::counting(7, 4096)
}

fn custody<'a>(files: &'a Folder, ring: &'a dyn KeyringStore, limits: &'a Limits) -> Custody<'a> {
    Custody { files, ring, engine: &FakeEngine, scope: "azmail/1".into(), limits }
}

#[test]
fn a_key_is_kept_sealed_and_opened_with_the_keyring() {
    let (files, ring, limits) = (Folder::default(), MemoryKeyring::new(), Limits::default());
    let own = custody(&files, &ring, &limits);
    own.keep(&key(1), "Ada@Example.org", &mut rng()).unwrap();
    assert_eq!(own.open(&key(1).cert.fingerprint).unwrap().secret.expose(), key(1).secret.expose());
    assert_eq!(ring.names(), [format!("azmail/1/pgp/{}", "01".repeat(20))]);
    // No file holds the secret, and no file holds what is in the keyring.
    let secret = key(1).secret.expose().to_vec();
    let entry = ring.get(&ring.names()[0]).unwrap().unwrap();
    for (name, bytes) in files.0.borrow().iter() {
        assert!(!bytes.windows(20).any(|w| secret.windows(20).any(|s| s == w) && name.ends_with(".key")), "{name}");
        assert!(!String::from_utf8_lossy(bytes).contains(&entry), "{name}");
        assert!(!String::from_utf8_lossy(bytes).contains("\"secret\":\""), "{name}");
    }
}

#[test]
fn an_altered_or_swapped_file_does_not_open() {
    let (files, ring, limits) = (Folder::default(), MemoryKeyring::new(), Limits::default());
    let own = custody(&files, &ring, &limits);
    own.keep(&key(1), ADA, &mut rng()).unwrap();
    own.keep(&key(2), ADA, &mut rng()).unwrap();
    let (one, two) = (key(1).cert.fingerprint, key(2).cert.fingerprint);
    let good = files.0.borrow()[&file_name(&one)].clone();
    for at in [0, 5, 12, HEADER_BYTES, good.len() - 1] {
        let mut bad = good.clone();
        bad[at] ^= 1;
        files.write(&file_name(&one), &bad).unwrap();
        assert!(own.open(&one).is_err(), "byte {at}");
    }
    let other = files.0.borrow()[&file_name(&two)].clone();
    files.write(&file_name(&one), &other).unwrap();
    assert!(matches!(own.open(&one), Err(Error::Damaged)));
    files.write(&file_name(&one), &good[..10]).unwrap();
    assert!(matches!(own.open(&one), Err(Error::Damaged)));
    files.write(&file_name(&one), &good).unwrap();
    assert!(own.open(&one).is_ok());
    ring.delete(&ring.names()[0]).unwrap();
    assert!(matches!(own.open(&one), Err(Error::KeyMissing)));
}

#[test]
fn without_a_keyring_nothing_is_kept() {
    let limits = Limits::default();
    for (ring, why) in
        [(&Absent as &dyn KeyringStore, Error::Keyring(KeyringError::Unavailable)), (&Forgetful, Error::Refused("keyring-lost-the-entry"))]
    {
        let files = Folder::default();
        assert_eq!(custody(&files, ring, &limits).keep(&key(1), ADA, &mut rng()), Err(why));
        assert!(files.0.borrow().is_empty(), "no file is left: {:?}", files.0.borrow().keys());
    }
}

#[test]
fn the_newest_key_is_in_use_and_an_expired_one_is_not() {
    let (files, ring, limits) = (Folder::default(), MemoryKeyring::new(), Limits::default());
    let own = custody(&files, &ring, &limits);
    assert_eq!(own.in_use(ADA, 5000), Ok(None));
    own.keep(&key(1), ADA, &mut rng()).unwrap();
    own.mark_saved(&key(1).cert.fingerprint).unwrap();
    own.keep(&key(2), ADA, &mut rng()).unwrap();
    let used = |now| own.in_use(ADA, now).unwrap().map(|k| k.cert.fingerprint.bytes()[0]);
    assert_eq!(used(5000), Some(2));
    let short = FakeEngine.set_expiry(&key(2), Some(6000), 5000, &mut rng()).unwrap();
    own.keep(&short, ADA, &mut rng()).unwrap();
    assert_eq!((used(5999), used(6000)), (Some(2), Some(1)));
    assert_eq!(own.list().unwrap().iter().map(|k| k.saved).collect::<Vec<_>>(), [false, true]);
    assert_eq!(own.in_use("ben@example.org", 1), Ok(None));
    assert_eq!(own.keep(&key(3), "ben@example.org", &mut rng()), Err(Error::Refused("user-id")));
}

#[test]
fn a_deleted_key_leaves_nothing() {
    let (files, ring, limits) = (Folder::default(), MemoryKeyring::new(), Limits::default());
    let own = custody(&files, &ring, &limits);
    own.keep(&key(1), ADA, &mut rng()).unwrap();
    own.delete(&key(1).cert.fingerprint).unwrap();
    assert!(ring.names().is_empty());
    assert_eq!(files.0.borrow().keys().collect::<Vec<_>>(), [LIST]);
    assert!(own.list().unwrap().is_empty());
}

#[test]
fn the_list_is_read_without_the_keyring_and_a_newer_one_is_refused() {
    let (files, ring, limits) = (Folder::default(), MemoryKeyring::new(), Limits::default());
    custody(&files, &ring, &limits).keep(&key(1), ADA, &mut rng()).unwrap();
    let own = custody(&files, &Absent, &limits);
    assert_eq!(own.with_ids(&key(1).cert.encryption_ids).unwrap(), [key(1).cert.fingerprint]);
    assert!(own.with_ids(&key(2).cert.encryption_ids).unwrap().is_empty());
    assert_eq!(own.all().unwrap().len(), 1);
    files.write(LIST, br#"{"format":"azmail.own-keys","version":2,"keys":[]}"#).unwrap();
    assert_eq!(own.list(), Err(Error::Refused("own-keys-version")));
}

#[test]
fn an_older_copy_does_not_take_a_revocation_back() {
    let (files, ring, limits) = (Folder::default(), MemoryKeyring::new(), Limits::default());
    let own = custody(&files, &ring, &limits);
    own.keep(&key(1), ADA, &mut rng()).unwrap();
    let gone = FakeEngine.revoke(&key(1), crate::engine::RevocationReason::Compromised, 2000, &mut rng()).unwrap();
    own.keep(&gone, ADA, &mut rng()).unwrap();
    own.keep(&key(1), ADA, &mut rng()).unwrap();
    let list = own.list().unwrap();
    assert_eq!((list.len(), list[0].cert.revoked), (1, true));
    assert_eq!(own.in_use(ADA, 3000).unwrap(), None);
}

/// A disk that does not read the key file this time.
struct Unread<'a>(&'a Folder);

impl KeyFiles for Unread<'_> {
    fn read(&self, name: &str) -> std::io::Result<Option<Vec<u8>>> {
        if name.ends_with(".key") {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        self.0.read(name)
    }
    fn write(&self, name: &str, bytes: &[u8]) -> std::io::Result<()> {
        self.0.write(name, bytes)
    }
    fn remove(&self, name: &str) -> std::io::Result<()> {
        self.0.remove(name)
    }
}

/// What does not open now may open later, so no copy takes its place.
#[test]
fn a_key_file_that_may_open_another_time_is_not_written_over() {
    let (files, ring, limits) = (Folder::default(), MemoryKeyring::new(), Limits::default());
    custody(&files, &ring, &limits).keep(&key(1), ADA, &mut rng()).unwrap();
    let before = files.0.borrow().clone();
    let own = Custody { files: &Unread(&files), ring: &ring, engine: &FakeEngine, scope: "azmail/1".into(), limits: &limits };
    assert!(matches!(own.keep(&key(1), ADA, &mut rng()), Err(Error::Io(_))));
    assert_eq!(*files.0.borrow(), before);
    // A newer AzMail wrote it.
    let name = file_name(&key(1).cert.fingerprint);
    let mut newer = before[&name].clone();
    let header = Header { kind: Kind::KeyRecord, fmt_ver: RECORD_VERSION + 1, suite: SUITE_STRONG_1024, key_id: record_id(&key(1).cert.fingerprint), flags: 0 };
    newer[..HEADER_BYTES].copy_from_slice(&header.to_bytes());
    files.write(&name, &newer).unwrap();
    let before = files.0.borrow().clone();
    assert_eq!(custody(&files, &ring, &limits).keep(&key(1), ADA, &mut rng()), Err(Error::Refused("own-key-version")));
    assert_eq!(*files.0.borrow(), before);
}
