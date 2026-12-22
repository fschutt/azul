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
    assert!(list.all().is_empty(), "no file is an empty list");
    list.know(&anna, ACCOUNT_KEY_NAME, true);
    list.know(&ben, "azlin-workspace-account-ben", false);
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
fn the_one_that_was_used_last_is_the_first() {
    let (anna, ben) = (made(), made());
    let mut list = AccountsHere::default();
    list.know(&anna, ACCOUNT_KEY_NAME, true);
    list.know(&ben, "azlin-workspace-account-ben", false);
    list.used(ben.key_id(), 2);
    list.used(anna.key_id(), 1);
    assert_eq!(list.all().iter().map(Known::id).collect::<Vec<_>>(), [ben.key_id(), anna.key_id()]);
}

#[test]
fn an_entry_holds_the_key_of_one_account() {
    let (anna, ben) = (made(), made());
    let mut list = AccountsHere::default();
    list.know(&anna, ACCOUNT_KEY_NAME, true);
    list.call(anna.key_id(), "Anna").expect("a name");
    // the key of Ben comes to the place of Anna's, which is put aside first
    list.put_aside(anna.key_id(), "azlin-workspace-account-anna");
    list.know(&ben, ACCOUNT_KEY_NAME, false);
    assert_eq!((list.entry_of(anna.key_id()), list.entry_of(ben.key_id())), ("azlin-workspace-account-anna", ACCOUNT_KEY_NAME));
    assert_eq!(list.get(anna.key_id()).and_then(|known| known.name.as_deref()), Some("Anna"), "its name stays");
    // an account nobody noted has the account's own entry
    assert_eq!(AccountsHere::default().entry_of(anna.key_id()), ACCOUNT_KEY_NAME);
    list.forget(anna.key_id());
    assert!(list.get(anna.key_id()).is_none());
}

#[test]
fn a_file_that_is_no_list_is_put_aside_and_a_newer_one_is_left_alone() {
    let dir = azul_storage::testing::TempDir::new("accounts-here-broken");
    let path = dir.path().join(FILE);
    std::fs::write(&path, b"{not json").expect("written");
    assert!(AccountsHere::load(dir.path()).all().is_empty());
    assert_eq!(std::fs::read(dir.path().join(format!("{FILE}.broken"))).expect("put aside"), b"{not json");
    let mut newer = serde_json::to_value(AccountsHere::default()).expect("json");
    newer["header"]["fmt_ver"] = (VERSION + 1).into();
    let newer = serde_json::to_vec(&newer).expect("json");
    std::fs::write(&path, &newer).expect("written");
    let mut list = AccountsHere::load(dir.path());
    list.know(&made(), ACCOUNT_KEY_NAME, true);
    list.save(dir.path(), &Limits::default()).expect("nothing to do");
    assert_eq!(std::fs::read(&path).expect("read"), newer);
}
