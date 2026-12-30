//! The names of the accounts on this computer: one each, kept here, never a reason to lose an account.

use azul_crypto::{policy::Policy, rng::OsRng};

use super::*;
use crate::{account, key_store::MemoryKeyStore};

fn made() -> AccountFile {
    account::create(&MemoryKeyStore::new(), &Policy::default(), &mut OsRng, 1_798_000_000).expect("an account").file
}

#[test]
fn a_name_is_kept_and_two_accounts_never_have_the_same() {
    let dir = azul_storage::testing::TempDir::new("accounts-here");
    let (anna, ben) = (made(), made());
    let mut list = AccountsHere::load(dir.path());
    assert!(list.all().next().is_none(), "no file is an empty list");
    list.know(&anna, ACCOUNT_KEY_NAME, true, false);
    list.know(&ben, &account::own_entry(ben.key_id()), false, true);
    list.call(anna.key_id(), "  Anna's \t work ").expect("a name");
    assert_eq!(list.get(anna.key_id()).and_then(|known| known.name.as_deref()), Some("Anna's work"));
    let taken = list.call(ben.key_id(), "ANNA'S work").expect_err("the name of another");
    assert_eq!(taken.key, "azworkspace-login-name-taken");
    assert_eq!(list.call(ben.key_id(), &"n".repeat(MOST_NAME + 1)).expect_err("too long").key, "azworkspace-login-name-long");
    list.call(anna.key_id(), "anna's work").expect("its own name in another spelling");
    list.save(dir.path(), &Limits::default()).expect("saved");
    assert_eq!(AccountsHere::load(dir.path()), list);
    list.call(anna.key_id(), " ").expect("no name any more");
    assert_eq!(list.get(anna.key_id()).and_then(|known| known.name.clone()), None);
}

#[test]
fn what_was_said_once_is_known_after_a_restart() {
    let dir = azul_storage::testing::TempDir::new("accounts-here-told");
    let mut list = AccountsHere::load(dir.path());
    assert!(list.tells(Told::LocksByItself) && !list.tells(Told::LocksByItself));
    list.save(dir.path(), &Limits::default()).expect("saved");
    let mut list = AccountsHere::load(dir.path());
    assert!(!list.tells(Told::LocksByItself));
}

/// Anna's account was the first one, and Ben's came later. Hers goes, and from then on he is the only one: her keys are not his because of that.
#[test]
fn a_computer_that_knew_two_accounts_asks_whose_the_old_keys_are_also_when_one_is_left() {
    let dir = azul_storage::testing::TempDir::new("accounts-here-old-keys");
    let (anna, ben) = (made(), made());
    let mut list = AccountsHere::load(dir.path());
    list.know(&anna, ACCOUNT_KEY_NAME, false, false);
    list.know(&anna, ACCOUNT_KEY_NAME, false, false);
    assert_eq!(list.old_keys(), OldKeys::OfTheOnlyAccount);
    list.save(dir.path(), &Limits::default()).expect("saved");
    let mut list = AccountsHere::load(dir.path());
    assert_eq!(list.old_keys(), OldKeys::OfTheOnlyAccount);
    list.know(&ben, &account::own_entry(ben.key_id()), false, true);
    list.forget(anna.key_id());
    list.save(dir.path(), &Limits::default()).expect("saved");
    assert_eq!(AccountsHere::load(dir.path()).old_keys(), OldKeys::NeedAnAnswer);

    // the list of an earlier version knows two and says nothing of it
    let mut list = AccountsHere::default();
    list.know(&anna, ACCOUNT_KEY_NAME, false, false);
    list.know(&ben, &account::own_entry(ben.key_id()), false, true);
    let mut old = serde_json::to_value(&list).expect("a value");
    old.as_object_mut().expect("a list").remove("old_keys").expect("what this version adds");
    std::fs::write(dir.path().join(FILE), old.to_string()).expect("written");
    let mut list = AccountsHere::load(dir.path());
    assert_eq!((list.old_keys(), list.all().count()), (OldKeys::NeedAnAnswer, 2));
    list.removes(anna.key_id());
    list.save(dir.path(), &Limits::default()).expect("saved");
    assert_eq!(AccountsHere::load(dir.path()).old_keys(), OldKeys::NeedAnAnswer);
}

#[test]
fn the_one_that_was_used_last_is_the_first() {
    let (anna, ben) = (made(), made());
    let mut list = AccountsHere::default();
    list.know(&anna, ACCOUNT_KEY_NAME, true, false);
    list.know(&ben, &account::own_entry(ben.key_id()), false, true);
    list.used(anna.key_id(), 2);
    // the clock of the computer was set back in between
    list.used(ben.key_id(), 1);
    assert_eq!(list.all().map(Known::id).collect::<Vec<_>>(), [ben.key_id(), anna.key_id()]);
}

#[test]
fn an_entry_holds_the_key_of_one_account() {
    let (anna, ben) = (made(), made());
    let mut list = AccountsHere::default();
    list.know(&anna, ACCOUNT_KEY_NAME, true, false);
    list.call(anna.key_id(), "Anna").expect("a name");
    // the key of Ben comes to the place of Anna's, which is put aside first
    list.put_aside(anna.key_id(), "azlin-workspace-account-anna");
    list.know(&ben, ACCOUNT_KEY_NAME, false, false);
    let home = std::path::Path::new("/home");
    assert_eq!(list.get(ben.key_id()).map(|known| known.dir_in(home)), Some(home.to_path_buf()));
    assert_eq!(list.get(anna.key_id()).map(|known| known.dir_in(home)), Some(folder_of(home, anna.key_id())), "the home folder is one account's");
    assert_eq!((list.entry_of(anna.key_id()), list.entry_of(ben.key_id())), ("azlin-workspace-account-anna", ACCOUNT_KEY_NAME));
    assert_eq!(list.get(anna.key_id()).and_then(|known| known.name.as_deref()), Some("Anna"), "its name stays");
    // an account nobody noted has the account's own entry
    assert_eq!(AccountsHere::default().entry_of(anna.key_id()), ACCOUNT_KEY_NAME);
    list.forget(anna.key_id());
    assert!(list.get(anna.key_id()).is_none());
}

#[test]
fn a_file_that_is_no_list_of_this_version_is_put_aside() {
    let dir = azul_storage::testing::TempDir::new("accounts-here-broken");
    let path = dir.path().join(FILE);
    let mut newer = serde_json::to_value(AccountsHere::default()).expect("json");
    newer["header"]["fmt_ver"] = (VERSION + 1).into();
    for bytes in [b"{not json".to_vec(), serde_json::to_vec(&newer).expect("json")] {
        std::fs::write(&path, &bytes).expect("written");
        assert!(AccountsHere::load(dir.path()).all().next().is_none());
        assert_eq!(std::fs::read(dir.path().join(format!("{FILE}.broken"))).expect("put aside"), bytes);
    }
}

#[test]
fn the_account_whose_file_is_there_is_in_the_list_also_without_one() {
    let dir = azul_storage::testing::TempDir::new("accounts-here-implicit");
    let anna = made();
    account::save_file(dir.path(), &anna, &Limits::default()).expect("saved");
    let list = AccountsHere::load(dir.path());
    let known = list.get(anna.key_id()).expect("known");
    assert!(list.has_home() && known.entry == ACCOUNT_KEY_NAME && known.dir_in(dir.path()) == dir.path());
}

#[test]
fn an_account_that_goes_is_not_listed_and_a_line_with_a_strange_folder_is_not_read() {
    let dir = azul_storage::testing::TempDir::new("accounts-here-going");
    let (anna, mut bad) = (made(), made());
    let mut list = AccountsHere::default();
    list.know(&anna, ACCOUNT_KEY_NAME, true, false);
    bad.public.key_id = "../../../somewhere".to_string();
    list.know(&bad, &account::own_entry("../../../somewhere"), false, true);
    // Mallory's own keys under the id of Ben, in the list and in a folder
    let mut forged = made();
    let ben = made();
    forged.public.key_id = ben.key_id().to_string();
    list.know(&forged, &account::own_entry(ben.key_id()), false, true);
    let folder = folder_of(dir.path(), ben.key_id());
    std::fs::create_dir_all(&folder).expect("a folder");
    account::save_file(&folder, &forged, &Limits::default()).expect("saved");
    list.removes(anna.key_id());
    list.save(dir.path(), &Limits::default()).expect("saved");
    let mut list = AccountsHere::load(dir.path());
    assert_eq!((list.all().count(), list.going().map(Known::id).collect::<Vec<_>>()), (0, vec![anna.key_id()]));
    list.keeps(anna.key_id());
    assert_eq!(list.all().count(), 1);
}

/// The keyring did not say whether the key went: the account is listed, the note outlasts a restart, and the next sign-in takes it away.
#[test]
fn an_account_whose_key_may_be_gone_is_listed_until_it_goes_or_signs_in() {
    let dir = azul_storage::testing::TempDir::new("accounts-here-key-may-be-gone");
    let anna = made();
    let mut list = AccountsHere::default();
    list.know(&anna, ACCOUNT_KEY_NAME, true, false);
    list.removes(anna.key_id());
    list.key_may_be_gone(anna.key_id());
    list.save(dir.path(), &Limits::default()).expect("saved");
    let mut list = AccountsHere::load(dir.path());
    assert_eq!(list.get(anna.key_id()).map(|known| known.removal), Some(Removal::KeyMayBeGone));
    list.know(&anna, ACCOUNT_KEY_NAME, false, false);
    assert_eq!(list.get(anna.key_id()).map(|known| known.removal), Some(Removal::None));
}
