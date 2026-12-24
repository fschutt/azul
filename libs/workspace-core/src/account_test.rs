//! The account: made once, never replaced, read back and proven; the file of its public half.

use azul_crypto::{registry::SUITE_STRONG_1024, rng::testing::SeqRng};
use azul_storage::testing::TempDir;

use super::*;
use crate::{key_store::MemoryKeyStore, stalwart_plan::Secret};

const NOW: u64 = 1_800_000_000;

fn rng(seed: u8) -> SeqRng {
    SeqRng::counting(seed, 16_384)
}

fn fault(result: Result<Account, Fault>) -> Fault {
    result.expect_err("refused")
}

#[test]
fn a_new_account_is_a_key_of_the_default_suite_kept_in_the_store_and_proven() {
    let store = MemoryKeyStore::new();
    let account = create(&store, &Policy::default(), &mut rng(1), NOW).expect("an account");
    assert!(account.made);
    assert_eq!(account.suite, sig::default_suite(false).0);
    assert_eq!(account.suite, SUITE_STRONG_1024.0, "suite 3 is the default today");
    assert_eq!(account.key_id.len(), 32);
    assert_eq!(account.file.created, NOW);
    assert_eq!(store.names(), vec![ACCOUNT_KEY_NAME.to_string()]);
    let kept = store.get(ACCOUNT_KEY_NAME).expect("asked").expect("kept");
    assert!(kept.expose().starts_with(&format!("{}:", account.suite)), "the stored text names its suite");
    assert!(!serde_json::to_string(&account.file).expect("json").contains(kept.expose().split_once(':').expect("text").1), "the file holds no secret");
}

#[test]
fn a_second_create_is_refused_and_the_first_key_stays() {
    let store = MemoryKeyStore::new();
    let first = create(&store, &Policy::default(), &mut rng(1), NOW).expect("an account");
    let before = store.get(ACCOUNT_KEY_NAME).expect("asked").expect("kept").expose().to_string();
    assert_eq!(fault(create(&store, &Policy::default(), &mut rng(2), NOW)), Fault::Exists);
    assert_eq!(store.get(ACCOUNT_KEY_NAME).expect("asked").expect("kept").expose(), before);
    let again = log_in(&store, Some(&first.file), &Policy::default(), &mut rng(3), NOW + 9).expect("logged in");
    assert_eq!(again.key_id, first.key_id);
    assert!(!again.made);
    assert_eq!(again.file.created, NOW, "the file of the device is kept as it was");
}

#[test]
fn log_in_without_a_key_says_so() {
    let store = MemoryKeyStore::new();
    assert_eq!(fault(log_in(&store, None, &Policy::default(), &mut rng(1), NOW)), Fault::NoKey);
}

#[test]
fn log_in_with_the_key_of_another_account_is_refused() {
    let theirs = MemoryKeyStore::new();
    let other = create(&theirs, &Policy::default(), &mut rng(1), NOW).expect("an account");
    let ours = MemoryKeyStore::new();
    let _ = create(&ours, &Policy::default(), &mut rng(2), NOW).expect("an account");
    assert_eq!(fault(log_in(&ours, Some(&other.file), &Policy::default(), &mut rng(3), NOW)), Fault::OtherKey);
}

#[test]
fn log_in_without_the_file_takes_the_key_as_the_account() {
    let store = MemoryKeyStore::new();
    let made = create(&store, &Policy::default(), &mut rng(1), NOW).expect("an account");
    let again = log_in(&store, None, &Policy::default(), &mut rng(2), NOW + 5).expect("logged in");
    assert_eq!(again.key_id, made.key_id);
    assert_eq!(again.file.public, made.file.public);
}

#[test]
fn what_is_not_a_key_is_refused_by_name() {
    let store = MemoryKeyStore::new();
    store.put(ACCOUNT_KEY_NAME, &Secret::new("3:not base64")).expect("put");
    assert_eq!(fault(log_in(&store, None, &Policy::default(), &mut rng(1), NOW)), Fault::BadKey);
}

#[test]
fn the_file_is_written_read_and_a_broken_one_put_aside() {
    let dir = TempDir::new("account-file");
    assert_eq!(load_file(dir.path()), None);
    let store = MemoryKeyStore::new();
    let account = create(&store, &Policy::default(), &mut rng(1), NOW).expect("an account");
    save_file(dir.path(), &account.file, &Limits::default()).expect("saved");
    assert_eq!(load_file(dir.path()).as_ref(), Some(&account.file));
    assert_eq!(account.file.key_id(), account.key_id);
    fs::write(path_in(dir.path()), b"{ not json").expect("written");
    assert_eq!(load_file(dir.path()), None);
    assert!(dir.path().join("account.json.broken").exists(), "the broken file is kept beside");
}

#[test]
fn a_file_of_another_version_is_put_aside_and_locks_nobody_out() {
    let dir = TempDir::new("account-newer");
    let store = MemoryKeyStore::new();
    let mut file = create(&store, &Policy::default(), &mut rng(1), NOW).expect("an account").file;
    file.header.fmt_ver = ACCOUNT_FILE_FMT + 1;
    save_file(dir.path(), &file, &Limits::default()).expect("saved");
    assert_eq!(load_file(dir.path()), None);
    assert!(!path_in(dir.path()).exists() && dir.path().join("account.json.broken").exists());
    // the key is where it was, and signs in without the file
    assert_eq!(log_in(&store, None, &Policy::default(), &mut rng(2), NOW).expect("signed in").key_id, file.public.key_id);
}

#[test]
fn an_account_beside_the_first_has_an_entry_of_its_own_and_touches_no_other() {
    let store = MemoryKeyStore::new();
    let first = create_now(&store, NOW).expect("an account");
    assert_eq!(create_now(&store, NOW).expect_err("there is one"), Fault::Exists);
    let second = create_beside_now(&store, NOW).expect("another account");
    assert!(is_id(&second.key_id) && !is_id("../../etc") && !is_id(""));
    let text = |entry: &str| store.get(entry).expect("read").expect("there");
    assert_eq!(keys_of_text(&text(ACCOUNT_KEY_NAME)).expect("a key").verify_keys().bundle_id().to_hex(), first.key_id);
    assert_eq!(keys_of_text(&text(&own_entry(&second.key_id))).expect("a key").verify_keys().bundle_id().to_hex(), second.key_id);
}

#[test]
fn the_short_id_is_twelve_digits_in_three_groups_of_four() {
    assert_eq!(short_id("0123456789abcdef0123456789abcdef"), "0123 4567 89ab");
    assert_eq!(short_id("12"), "12");
}

#[test]
fn the_route_is_the_passkey_on_the_web_the_keystore_on_a_phone_and_the_keyring_else() {
    assert_eq!(Route::of(false, false), Route::Keyring);
    assert_eq!(Route::of(true, false), Route::Keystore);
    assert_eq!(Route::of(true, true), Route::Passkey);
    assert_eq!(Route::of(false, true), Route::Passkey);
}
