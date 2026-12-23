//! An account goes from this computer: its files, nothing else, and also when it is cut off.

use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;
use crate::{
    account::{create_beside_now, create_now, own_entry, save_file, ACCOUNT_KEY_NAME},
    key_store::{KeyStore, MemoryKeyStore},
    recovery::RecoveryFile,
    runner_publish::keys_of_text,
};

const NOW: u64 = 1_800_000_000;

/// The home folder with the files of the other programs, the first account and one beside it. Both wrote things.
fn home(name: &str) -> (TempDir, AccountsHere, String, String, MemoryKeyStore) {
    let dir = TempDir::new(name);
    let store = MemoryKeyStore::new();
    let first = create_now(&store, NOW).expect("an account");
    let (second, _session) = create_beside_now(&store, NOW, 3600).expect("another");
    let mut accounts = AccountsHere::default();
    accounts.know(&first.file, ACCOUNT_KEY_NAME, true, false);
    accounts.know(&second.file, &own_entry(&second.key_id), true, true);
    accounts.save(dir.path(), &Limits::default()).expect("saved");
    let own = folder_of(dir.path(), &second.key_id);
    for (at, file) in [(dir.path(), &first.file), (own.as_path(), &second.file)] {
        fs::create_dir_all(at.join("page-requests")).expect("a folder");
        fs::create_dir_all(at.join("space/index")).expect("a folder");
        save_file(at, file, &Limits::default()).expect("saved");
        for name in ["workspace.json", "team.json", "space/index/one", "signed-in.json", "known_hosts", "page-requests/one.sdt", "move-example.org.json", "example.org.zone"] {
            fs::write(at.join(name), "x").expect("written");
        }
    }
    for name in ["config.json", "my-notes.txt"] {
        fs::write(dir.path().join(name), "x").expect("written");
    }
    fs::create_dir_all(dir.path().join("ci")).expect("a folder");
    fs::write(dir.path().join("ci/stores"), "x").expect("written");
    (dir, accounts, first.key_id, second.key_id, store)
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir).expect("a folder").flatten().filter_map(|entry| entry.file_name().into_string().ok()).collect();
    names.sort();
    names
}

fn with_code(dir: &Path, store: &MemoryKeyStore, id: &str, entry: &str) {
    let keys = keys_of_text(&store.get(entry).expect("read").expect("there")).expect("a key");
    let code = recovery::new_code(&mut OsRng).expect("a code");
    let file = RecoveryFile::new(&code, id, &keys, &mut OsRng, NOW).expect("a file");
    recovery::save(dir, &file).expect("saved");
}

#[test]
fn the_first_account_goes_and_the_files_of_the_others_and_of_the_programs_stay() {
    let (dir, accounts, first, second, _store) = home("remove-first");
    let before = names(&folder_of(dir.path(), &second));
    remove_files(dir.path(), accounts.get(&first).expect("known")).expect("removed");
    assert_eq!(names(dir.path()), ["accounts", "accounts-here.json", "ci", "config.json", "my-notes.txt"]);
    assert_eq!(names(&folder_of(dir.path(), &second)), before);
    // nothing is left to do, and that is no error
    remove_files(dir.path(), accounts.get(&first).expect("known")).expect("again");
}

#[test]
fn another_account_goes_with_its_folder_and_the_first_one_keeps_everything() {
    let (dir, accounts, _first, second, _store) = home("remove-second");
    let before = names(dir.path());
    remove_files(dir.path(), accounts.get(&second).expect("known")).expect("removed");
    assert!(!folder_of(dir.path(), &second).exists());
    assert_eq!(names(dir.path()), before);
}

#[test]
fn the_file_of_the_recovery_code_stays_in_a_folder_of_its_own() {
    let (dir, mut accounts, first, second, store) = home("remove-code");
    with_code(dir.path(), &store, &first, ACCOUNT_KEY_NAME);
    with_code(&folder_of(dir.path(), &second), &store, &second, &own_entry(&second));
    for id in [&first, &second] {
        remove_files(dir.path(), accounts.get(id).expect("known")).expect("removed");
        assert_eq!(names(&folder_of(dir.path(), id)), [recovery::FILE]);
    }
    assert!(left_behind(dir.path(), &accounts).is_empty(), "they are known still");
    accounts.forget(&first);
    accounts.forget(&second);
    let mut both = vec![first, second];
    both.sort();
    assert_eq!(left_behind(dir.path(), &accounts), both);
}

#[test]
fn what_was_cut_off_goes_on_at_the_next_start() {
    let (dir, mut accounts, first, _second, _store) = home("remove-cut-off");
    accounts.removes(&first);
    accounts.save(dir.path(), &Limits::default()).expect("saved");
    // the program was ended here
    let accounts = AccountsHere::load(dir.path());
    assert!(accounts.get(&first).is_none() && accounts.going().count() == 1);
    {
        // another window is at it still: it may end with an account that stays
        let _turn = turn(dir.path(), Duration::ZERO).expect("the turn");
        go_on(dir.path());
        assert!(dir.path().join("account.json").exists() && dir.path().join("workspace.json").exists());
    }
    go_on(dir.path());
    assert!(!dir.path().join("account.json").exists() && !dir.path().join("workspace.json").exists());
    let accounts = is_gone(dir.path(), &first, &Limits::default()).expect("written");
    assert_eq!((accounts.going().count(), accounts.all().count()), (0, 1));
}

/// A list as an earlier version wrote it says of no account that it is not at home.
#[test]
fn an_account_of_an_older_list_takes_no_files_of_the_one_at_home() {
    let (dir, _accounts, first, second, _store) = home("remove-older-list");
    let path = dir.path().join(crate::accounts_here::FILE);
    let mut list: serde_json::Value = serde_json::from_slice(&fs::read(&path).expect("read")).expect("json");
    for known in list["accounts"].as_array_mut().expect("a list") {
        known.as_object_mut().expect("a line").remove("is_apart");
    }
    fs::write(&path, serde_json::to_vec(&list).expect("json")).expect("written");
    let accounts = AccountsHere::load(dir.path());
    let is_apart = |id: &str| accounts.get(id).map(|known| known.is_apart);
    assert_eq!((is_apart(&first), is_apart(&second)), (Some(false), Some(true)));
    let before = names(dir.path());
    remove_files(dir.path(), accounts.get(&second).expect("known")).expect("removed");
    assert_eq!(names(dir.path()), before);
    // and a line that says the wrong thing takes nothing either
    let wrong = Known { is_apart: false, ..accounts.get(&second).expect("known").clone() };
    remove_files(dir.path(), &wrong).expect("nothing to do");
    assert_eq!(names(dir.path()), before);
}

#[test]
fn the_older_recovery_file_of_another_account_stays() {
    let (dir, accounts, first, second, store) = home("remove-older-code");
    let older = |id: &str, entry: &str, now: u64| {
        with_code(dir.path(), &store, id, entry);
        recovery::put_aside(dir.path(), now).expect("aside").expect("a name")
    };
    let (his, hers) = (older(&first, ACCOUNT_KEY_NAME, 1), older(&second, &own_entry(&second), 2));
    fs::remove_file(dir.path().join(recovery::FILE)).expect("removed");
    remove_files(dir.path(), accounts.get(&first).expect("known")).expect("removed");
    assert!(!dir.path().join(his).exists() && dir.path().join(hers).exists());
}
