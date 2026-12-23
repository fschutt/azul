//! The account: made once, never replaced, read back and proven; the file of its public half.

use azul_crypto::{registry::SUITE_STRONG_1024, rng::testing::SeqRng};
use azul_storage::testing::TempDir;

use super::*;
use crate::{key_store::MemoryKeyStore, stalwart_plan::Secret};

const NOW: u64 = 1_800_000_000;

fn rng(seed: u8) -> SeqRng {
    SeqRng::counting(seed, 16_384)
}

fn key(result: Outcome<Account>) -> String {
    result.expect_err("refused").key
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
    assert_eq!(key(create(&store, &Policy::default(), &mut rng(2), NOW)), "azworkspace-login-exists");
    assert_eq!(store.get(ACCOUNT_KEY_NAME).expect("asked").expect("kept").expose(), before);
    let again = log_in(&store, Some(&first.file), &Policy::default(), &mut rng(3), NOW + 9).expect("logged in");
    assert_eq!(again.key_id, first.key_id);
    assert!(!again.made);
    assert_eq!(again.file.created, NOW, "the file of the device is kept as it was");
}

#[test]
fn log_in_without_a_key_says_so() {
    let store = MemoryKeyStore::new();
    assert_eq!(key(log_in(&store, None, &Policy::default(), &mut rng(1), NOW)), "azworkspace-login-no-key");
}

#[test]
fn log_in_with_the_key_of_another_account_is_refused() {
    let theirs = MemoryKeyStore::new();
    let other = create(&theirs, &Policy::default(), &mut rng(1), NOW).expect("an account");
    let ours = MemoryKeyStore::new();
    let _ = create(&ours, &Policy::default(), &mut rng(2), NOW).expect("an account");
    assert_eq!(key(log_in(&ours, Some(&other.file), &Policy::default(), &mut rng(3), NOW)), "azworkspace-login-other-key");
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
    let refused = log_in(&store, None, &Policy::default(), &mut rng(1), NOW).expect_err("refused");
    assert_eq!(refused.key, "azworkspace-login-failed");
    assert_eq!(refused.get("why"), Some("key-bad"));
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
    assert_eq!(create_now(&store, NOW).expect_err("there is one").key, "azworkspace-login-exists");
    let (second, _session) = create_beside_now(&store, NOW, 3600).expect("another account");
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

#[test]
fn a_sign_in_is_remembered_for_its_own_account_only_until_expiry() {
    let dir = TempDir::new("account-remember");
    let store = MemoryKeyStore::new();
    let (account, session) =
        create_with_session(&store, Place::First, &Policy::default(), &mut rng(1), NOW, SESSION_MAX_SECONDS).expect("an account");
    assert_eq!(remembered_now(dir.path(), Some(&account.file), NOW), None, "nothing remembered yet");
    save_session(dir.path(), &session, &Limits::default()).expect("remembered");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(dir.path().join(SIGNED_IN_FILE)).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "session marker is private");
    }
    assert_eq!(remembered_now(dir.path(), Some(&account.file), NOW), Some(NOW + SESSION_MAX_SECONDS));
    assert_eq!(remembered_now(dir.path(), Some(&account.file), NOW + SESSION_MAX_SECONDS - 1), Some(NOW + SESSION_MAX_SECONDS));
    assert_eq!(remembered_now(dir.path(), None, NOW), None, "no account file: nothing to be signed in as");
    let text = fs::read_to_string(dir.path().join(SIGNED_IN_FILE)).expect("read");
    assert!(text.contains(&account.key_id) && !text.contains("seed"), "the file holds the id and nothing secret: {text}");
    assert!(dir.path().join(SIGNED_IN_FILE).exists());
    // Wrong account file rejects and deletes the marker.
    let other = create(&MemoryKeyStore::new(), &Policy::default(), &mut rng(2), NOW).expect("another account");
    assert_eq!(remembered_now(dir.path(), Some(&other.file), NOW), None, "the file names another key");
    assert!(!dir.path().join(SIGNED_IN_FILE).exists(), "mismatched marker is deleted");
}

#[test]
fn unsigned_v1_tampered_stretched_and_expired_markers_are_rejected_and_deleted() {
    let dir = TempDir::new("account-marker-security");
    let store = MemoryKeyStore::new();
    let (account, session) = create_with_session(&store, Place::First, &Policy::default(), &mut rng(1), NOW, 3600).expect("an account");
    let marker = dir.path().join(SIGNED_IN_FILE);

    // 1. Legacy unsigned v1 JSON is rejected and deleted.
    fs::create_dir_all(dir.path()).expect("dir");
    let v1 = serde_json::json!({
        "header": Header::plain(Kind::File, 1),
        "key_id": account.key_id,
        "since": NOW,
    });
    fs::write(&marker, serde_json::to_vec(&v1).expect("json")).expect("written");
    assert_eq!(remembered_now(dir.path(), Some(&account.file), NOW), None);
    assert!(!marker.exists(), "unsigned v1 marker must be deleted");

    // 2. Tampered expires_at fails signature check and is deleted.
    let mut tampered_exp = session.clone();
    tampered_exp.expires_at += 1;
    save_session(dir.path(), &tampered_exp, &Limits::default()).expect("saved");
    assert_eq!(remembered_now(dir.path(), Some(&account.file), NOW), None);
    assert!(!marker.exists(), "tampered expires_at marker must be deleted");

    // 3. Tampered key_id fails verification and is deleted.
    let (other, other_session) =
        create_with_session(&MemoryKeyStore::new(), Place::First, &Policy::default(), &mut rng(2), NOW, 3600).expect("other");
    let mut wrong_sig = other_session.clone();
    wrong_sig.key_id = account.key_id.clone();
    save_session(dir.path(), &wrong_sig, &Limits::default()).expect("saved");
    assert_eq!(remembered_now(dir.path(), Some(&account.file), NOW), None);
    assert!(!marker.exists(), "wrong-key signed marker must be deleted");
    assert_ne!(other.key_id, account.key_id);

    // 4. Even a legitimately signed marker exceeding SESSION_MAX_SECONDS is refused.
    assert!(create_with_session(&MemoryKeyStore::new(), Place::First, &Policy::default(), &mut rng(3), NOW, SESSION_MAX_SECONDS + 1).is_err());
    let text = store.get(ACCOUNT_KEY_NAME).expect("get").expect("key");
    let keys = keys_of_text(&text).expect("keys");
    let stretched_exp = NOW + SESSION_MAX_SECONDS + 1;
    let stretched_msg = session_message(&account.key_id, NOW, stretched_exp);
    let stretched_sig = sig::sign(&Policy::default(), &keys, SESSION_DOMAIN, &stretched_msg, &mut rng(4)).expect("sign");
    let stretched = SignedInFile {
        header: Header::plain(Kind::File, SIGNED_IN_FILE_FMT),
        key_id: account.key_id.clone(),
        since: NOW,
        expires_at: stretched_exp,
        signature: STANDARD.encode(stretched_sig.to_bytes()),
    };
    save_session(dir.path(), &stretched, &Limits::default()).expect("saved");
    assert_eq!(remembered_now(dir.path(), Some(&account.file), NOW), None);
    assert!(!marker.exists(), "stretched TTL marker must be deleted");

    // 5. Expired marker is rejected and deleted.
    save_session(dir.path(), &session, &Limits::default()).expect("saved");
    assert_eq!(remembered_now(dir.path(), Some(&account.file), NOW + 3600), None);
    assert!(!marker.exists(), "expired marker must be deleted");

    // 6. Future-dated `since` beyond skew is rejected and deleted.
    save_session(dir.path(), &session, &Limits::default()).expect("saved");
    assert_eq!(remembered_now(dir.path(), Some(&account.file), NOW - MAX_CLOCK_SKEW_SECONDS - 1), None);
    assert!(!marker.exists(), "future-dated marker must be deleted");
}

#[test]
fn sign_out_forgets_and_a_second_sign_out_is_fine() {
    let dir = TempDir::new("account-forget");
    let (account, session) = create_with_session(&MemoryKeyStore::new(), Place::First, &Policy::default(), &mut rng(1), NOW, 3600).expect("an account");
    save_session(dir.path(), &session, &Limits::default()).expect("remembered");
    forget(dir.path()).expect("signed out");
    assert_eq!(remembered_now(dir.path(), Some(&account.file), NOW), None);
    forget(dir.path()).expect("no file is fine");
}

#[test]
fn a_broken_or_newer_marker_remembers_nothing() {
    let dir = TempDir::new("account-marker-broken");
    let (account, session) = create_with_session(&MemoryKeyStore::new(), Place::First, &Policy::default(), &mut rng(1), NOW, 3600).expect("an account");
    let marker = dir.path().join(SIGNED_IN_FILE);
    fs::create_dir_all(dir.path()).expect("dir");
    fs::write(&marker, b"{ not json").expect("written");
    assert_eq!(remembered_now(dir.path(), Some(&account.file), NOW), None);
    assert!(!marker.exists(), "broken marker is deleted");
    let mut newer = session;
    newer.header.fmt_ver = SIGNED_IN_FILE_FMT + 1;
    fs::write(&marker, serde_json::to_vec(&newer).expect("json")).expect("written");
    assert_eq!(remembered_now(dir.path(), Some(&account.file), NOW), None);
    assert!(marker.exists(), "newer-version marker is left alone");
}
