use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    account::{self, ACCOUNT_KEY_NAME},
    admin_model,
    key_store::{KeyStore, MemoryKeyStore},
    limits::Limits,
    runner_publish::keys_of_text,
};

const ACCOUNT: (&str, &str) = ("azlin", ACCOUNT_KEY_NAME);

/// The folder of a workspace with a code: the folder, the code, and what marks its copies.
fn lab() -> (TempDir, String, CopyKey) {
    let dir = TempDir::new("copy-from");
    let store = MemoryKeyStore::new();
    let made = account::create_now(&store, 1).unwrap();
    let text = store.get(ACCOUNT_KEY_NAME).unwrap().unwrap();
    account::save_file(dir.path(), &made.file, &Limits::default()).unwrap();
    admin_model::save(dir.path(), &admin_model::sample(), &Limits::default()).unwrap();
    std::fs::write(dir.path().join("signed-in.json"), "a sign-in").unwrap();
    std::fs::write(dir.path().join("known_hosts"), "a confirmed key").unwrap();
    std::fs::write(dir.path().join("recovery-until-3.json"), "an older code").unwrap();
    std::fs::write(dir.path().join("move-example.org.json"), "a domain that moves").unwrap();
    std::fs::create_dir(dir.path().join("ci")).unwrap();
    std::fs::write(dir.path().join("ci/stores.json"), format!("{{\"address\":\"{}/ci/local.db\"}}", dir.path().display())).unwrap();
    std::fs::write(dir.path().join("ci/local.db"), "sealed secrets").unwrap();
    let (code, copies) = (recovery::new_code(&mut OsRng).unwrap().to_string(), CopyKey::of(&text).unwrap());
    let mut file = RecoveryFile::new(&code, &made.key_id, &keys_of_text(&text).unwrap(), &mut OsRng, 7).unwrap();
    file.keep(ACCOUNT.0, ACCOUNT.1, text.expose(), &copies, &mut OsRng).unwrap();
    recovery::save(dir.path(), &file).unwrap();
    (dir, code, copies)
}

fn copy_of(dir: &TempDir, copies: &CopyKey) -> CopyFile {
    made_of(dir, copies).copy
}

fn made_of(dir: &TempDir, copies: &CopyKey) -> Made {
    CopyFile::make(dir.path(), recovery::load(dir.path()).unwrap().unwrap(), copies, &["local.db".to_string()], &mut OsRng, 9).unwrap()
}

#[test]
fn one_file_and_the_code_bring_the_whole_folder_back() {
    let (from, code, copies) = lab();
    let place = TempDir::new("copy-file");
    let path = place.path().join("Example.azworkspace");
    copy_of(&from, &copies).write(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("example.org") && !text.contains(&code) && !text.contains(ACCOUNT_KEY_NAME));
    let to = TempDir::new("copy-to");
    let copy = CopyFile::read(&path).unwrap();
    let other = recovery::new_code(&mut OsRng).unwrap();
    assert_eq!(copy.unpack(&other, ACCOUNT, to.path(), 11, &|| true).unwrap_err().key, "azworkspace-recovery-other-code");
    assert!(std::fs::read_dir(to.path()).unwrap().next().is_none(), "nothing is written for a wrong code");
    // Create Account, then a look around: there is an account and an empty workspace
    admin_model::save(to.path(), &admin_model::Workspace::made_by("another"), &Limits::default()).unwrap();
    assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true), Ok(Unpacked::There(Vec::new())));
    assert!(to.path().join("workspace-until-11.json").exists());
    assert_eq!(std::fs::read_to_string(to.path().join("ci/stores.json")).unwrap(), format!("{{\"address\":\"{}/ci/local.db\"}}", to.path().display()));
    for name in ["workspace.json", "account.json", "recovery.json", "known_hosts", "recovery-until-3.json", "move-example.org.json", "ci/local.db"] {
        assert_eq!(std::fs::read(to.path().join(name)).unwrap(), std::fs::read(from.path().join(name)).unwrap(), "{name}");
    }
    assert!(!to.path().join("signed-in.json").exists(), "the sign-in of the other computer stays there");
    // a workspace that is there is not written over
    assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true).unwrap_err().key, "azworkspace-copy-not-empty");
    assert_eq!(admin_model::load(to.path(), &Limits::default()).unwrap().workspace, admin_model::load(from.path(), &Limits::default()).unwrap().workspace);
}

/// Somebody who has the copy changes it, or makes one of his own with the public half that is in it.
#[test]
fn a_copy_that_was_changed_is_refused() {
    let (from, code, copies) = lab();
    let copy = copy_of(&from, &copies);
    let store = MemoryKeyStore::new();
    account::create_now(&store, 1).unwrap();
    let mallory = CopyKey::of(&store.get(ACCOUNT_KEY_NAME).unwrap().unwrap()).unwrap();
    let forged = copy_of(&from, &mallory);
    for (what, changed) in [("forged", forged), ("the day", CopyFile { made: 10, ..copy.clone() }), ("the mark", CopyFile { mark: String::new(), ..copy.clone() })] {
        let to = TempDir::new("copy-changed");
        assert!(changed.unpack(&code, ACCOUNT, to.path(), 11, &|| true).is_err(), "{what}");
        assert!(std::fs::read_dir(to.path()).unwrap().next().is_none(), "{what}");
    }
}

/// The program ended, or the disk was full, before the workspace was written: the same press goes on.
#[test]
fn what_stopped_in_the_middle_goes_on() {
    let (from, code, copies) = lab();
    let copy = copy_of(&from, &copies);
    let to = TempDir::new("copy-middle");
    assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true), Ok(Unpacked::There(Vec::new())));
    std::fs::remove_file(to.path().join("workspace.json")).unwrap();
    assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 12, &|| true), Ok(Unpacked::There(Vec::new())));
    assert!(to.path().join("workspace.json").exists());
    // the recovery file of another workspace is not written over
    let (other, _, _) = lab();
    std::fs::remove_file(to.path().join("workspace.json")).unwrap();
    std::fs::copy(other.path().join("recovery.json"), to.path().join("recovery.json")).unwrap();
    assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 12, &|| true).unwrap_err().key, "azworkspace-copy-not-empty");
}

/// The person pressed "Cancel", or his workspace is here in a folder of its own: nothing is written.
#[test]
fn a_copy_that_nobody_waits_for_and_one_of_an_account_that_is_here_change_nothing() {
    let (from, code, copies) = lab();
    let copy = copy_of(&from, &copies);
    let to = TempDir::new("copy-not");
    assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 11, &|| false), Ok(Unpacked::NotWanted));
    assert!(std::fs::read_dir(to.path()).unwrap().next().is_none());
    let file = account::load_file(from.path()).unwrap();
    let mut here = AccountsHere::default();
    here.know(&file, &account::own_entry(file.key_id()), false, true);
    here.save(to.path(), &Limits::default()).unwrap();
    let refused = copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true).unwrap_err();
    assert_eq!(refused.key, "azworkspace-copy-not-empty");
    assert!(!to.path().join("workspace.json").exists() && !to.path().join("recovery.json").exists());
}

/// AzCI ran on that computer before and has secrets of its own there.
#[test]
fn the_secrets_that_are_there_are_not_written_over() {
    let (from, code, copies) = lab();
    let copy = copy_of(&from, &copies);
    for there in ["stores.json", "local.db", "local.db-wal", "mine.db"] {
        let to = TempDir::new("copy-ci");
        std::fs::create_dir(to.path().join("ci")).unwrap();
        std::fs::write(to.path().join("ci").join(there), "of AzCI").unwrap();
        assert_eq!(copy.unpack(&code, ACCOUNT, to.path(), 11, &|| true), Ok(Unpacked::There(vec!["ci/local.db".to_string(), "ci/stores.json".to_string()])), "{there}");
        assert_eq!(std::fs::read_dir(to.path().join("ci")).unwrap().count(), 1);
        assert_eq!(std::fs::read_to_string(to.path().join("ci").join(there)).unwrap(), "of AzCI");
        assert!(to.path().join("workspace.json").exists());
    }
}

/// What does not go into a copy is named.
#[test]
fn what_is_left_out_is_named() {
    let (from, _, copies) = lab();
    std::fs::write(from.path().join("ci/my secrets.db"), "x").unwrap();
    let recovery = recovery::load(from.path()).unwrap().unwrap();
    let made = CopyFile::make(from.path(), recovery, &copies, &["my secrets.db".to_string(), "gone.db".to_string()], &mut OsRng, 9).unwrap();
    assert_eq!(made.without, ["ci/my secrets.db"]);
    assert!(made_of(&from, &copies).without.is_empty());
    // the path of a list that came from another kind of computer
    let list = br#"{"a":"C:\\Users\\anna\\.azlin\\ci\\x.db","b":"C:\\Users\\anna2"}"#;
    assert_eq!(moved(list, r"C:\Users\anna\.azlin", Path::new("/home/anna")), br#"{"a":"/home/anna\\ci\\x.db","b":"C:\\Users\\anna2"}"#);
}

#[test]
fn a_file_that_is_no_copy_and_an_empty_folder_are_said() {
    let dir = TempDir::new("copy-none");
    let path = dir.path().join("x.azworkspace");
    assert_eq!(CopyFile::read(&path).unwrap_err().key, "azworkspace-copy-not-one");
    std::fs::write(&path, "{}").unwrap();
    assert_eq!(CopyFile::read(&path).unwrap_err().key, "azworkspace-copy-not-one");
    let (from, _, copies) = lab();
    let recovery = recovery::load(from.path()).unwrap().unwrap();
    assert_eq!(CopyFile::make(dir.path(), recovery, &copies, &[], &mut OsRng, 9).map(|_| ()).unwrap_err().key, "azworkspace-copy-no-workspace");
    for (name, may) in [("workspace.json", true), ("ci/local.db", true), ("signed-in.json", false), ("ci/../x", false), ("ci/a/b", false), ("/etc/passwd", false), ("ci/.x", false), ("ci/", false), ("recovery-until-7-1.json", true), ("recovery-until-/x.json", false), ("known_hosts", true), ("move-example.org.json", true), ("move-a/b.json", false), ("move-.json", false)] {
        assert_eq!(is_name(name), may, "{name}");
    }
}
