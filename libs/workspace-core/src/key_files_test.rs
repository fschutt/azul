//! Key files that the tests make, each in a folder of its own.

use azul_storage::testing::TempDir;

use super::*;
use crate::{
    ssh_audit,
    ssh_keys::{generate, KeyPair},
    ssh_move::RealFs,
};

fn put(path: &Path, key: &KeyPair) {
    std::fs::write(path, &key.private_pem).unwrap();
    std::fs::write(public_of(path), format!("{}\n", key.public_line)).unwrap();
}

fn public_of(path: &Path) -> PathBuf {
    PathBuf::from(format!("{}.pub", path.display()))
}

fn delete(path: &Path, key: &KeyPair) -> Outcome<()> {
    delete_file(&ssh_audit::RealFs, &RealFs, path, Some(&key.fingerprint))
}

#[test]
fn a_key_goes_with_its_public_half_and_one_that_is_gone_is_fine() {
    let dir = TempDir::new("key-files-delete");
    let (path, key) = (dir.path().join("k"), generate("k").unwrap());
    put(&path, &key);
    delete(&path, &key).unwrap();
    assert!(!path.exists() && !public_of(&path).exists());
    delete(&path, &key).unwrap();
}

#[cfg(unix)]
#[test]
fn of_a_link_the_key_goes_that_it_leads_to() {
    let dir = TempDir::new("key-files-link");
    let (path, link, key) = (dir.path().join("dotfiles-key"), dir.path().join("id_ed25519"), generate("k").unwrap());
    put(&path, &key);
    std::os::unix::fs::symlink(&path, &link).unwrap();
    std::os::unix::fs::symlink(public_of(&path), public_of(&link)).unwrap();
    delete(&link, &key).unwrap();
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn another_key_in_the_file_is_not_deleted() {
    let dir = TempDir::new("key-files-another");
    let (path, seen, there) = (dir.path().join("k"), generate("seen").unwrap(), generate("there").unwrap());
    put(&path, &there);
    assert_eq!(delete(&path, &seen).unwrap_err().key, "azworkspace-key-delete-changed");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), there.private_pem);
    // no key at all by now
    std::fs::write(&path, "notes").unwrap();
    assert_eq!(delete(&path, &seen).unwrap_err().key, "azworkspace-key-delete-changed");
    assert!(path.exists() && public_of(&path).exists());
}

#[test]
fn a_public_half_of_another_key_stays() {
    let dir = TempDir::new("key-files-half");
    let (path, key, other) = (dir.path().join("k"), generate("k").unwrap(), generate("other").unwrap());
    put(&path, &key);
    std::fs::write(public_of(&path), &other.public_line).unwrap();
    delete(&path, &key).unwrap();
    assert!(!path.exists() && public_of(&path).exists());
}

#[cfg(unix)]
#[test]
fn a_file_and_the_folder_are_closed_to_the_others() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("key-files-protect");
    let path = dir.path().join("k");
    std::fs::write(&path, "k").unwrap();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    protect_file(&path).unwrap();
    protect_folder(dir.path()).unwrap();
    assert_eq!((mode(&path), mode(dir.path())), (0o600, 0o700));
    assert_eq!(protect_file(&dir.path().join("gone")).unwrap_err().key, "azworkspace-key-protect-failed");
}
