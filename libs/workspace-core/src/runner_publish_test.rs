//! Publishing the signed settings: the key that is made once and stays in the key store, the two
//! files in the folder, what a runner can do with them, and the states the card shows.

use azul_crypto::{rng::testing::SeqRng, sig::SigningKeys};

use super::*;
use crate::{
    key_store::MemoryKeyStore,
    limits::Limits,
    runner_settings::{open_settings, SignedSettings},
    runners::RunnersCtx,
    runners_sample::sample_with_runners,
};

const ANNA: &str = "anna@example.org";

fn rng() -> SeqRng {
    SeqRng::counting(9, 16_384)
}

/// A folder of the test's own.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("azworkspace-publish-{}-{name}", std::process::id()));
    fs::create_dir_all(&dir).expect("a folder");
    dir
}

/// A store that refuses everything.
struct Locked;

impl KeyStore for Locked {
    fn put(&self, name: &str, _key: &Secret) -> Outcome<()> {
        Err(Words::new("azworkspace-key-store-failed").arg("name", name))
    }

    fn get(&self, name: &str) -> Outcome<Option<Secret>> {
        Err(Words::new("azworkspace-key-store-failed").arg("name", name))
    }

    fn remove(&self, name: &str) -> Outcome<()> {
        Err(Words::new("azworkspace-key-store-failed").arg("name", name))
    }
}

fn runner_of(ws: &Workspace) -> String {
    ws.runner_servers().first().map(|s| s.id.clone()).expect("a runner")
}

/// A change of the runners side: the first runner may take heavy runs from the team's computers.
fn change(ws: &mut Workspace) {
    let limits = Limits::default();
    let c = RunnersCtx { actor: ANNA, today: 20_833, limits: &limits };
    let id = runner_of(ws);
    let on = !ws.runners.setting(&id).team_offload;
    ws.set_team_offload(&c, &id, on).expect("a switch");
}

fn read_signed(dir: &Path) -> SignedSettings {
    serde_json::from_slice(&fs::read(dir.join(SIGNED_FILE)).expect("the signed file")).expect("a signed file")
}

fn read_public(dir: &Path) -> PublicKeyFile {
    serde_json::from_slice(&fs::read(dir.join(KEY_FILE)).expect("the key file")).expect("a key file")
}

#[test]
fn the_first_publish_makes_the_key_in_the_key_store_and_writes_the_signed_file_and_the_public_key() {
    let ws = sample_with_runners();
    let dir = folder("first");
    let store = MemoryKeyStore::new();
    let published = publish(&ws, &dir, &store, &Policy::default(), &mut rng()).expect("published");
    assert!(published.made_key);
    assert_eq!(published.runners, 3);
    assert_eq!(published.rev, ws.runners.rev);
    assert_eq!(published.file, dir.join(SIGNED_FILE));
    assert_eq!(store.names(), [SIGNING_KEY_NAME.to_string()]);
    // a runner takes the public key from the folder and the signature checks
    let keys = read_public(&dir).keys().expect("the keys");
    let doc = open_settings(&read_signed(&dir), &Policy::default(), &keys).expect("a verified file");
    assert_eq!(doc, settings_doc(&ws));
    assert_eq!(read_public(&dir).key_id, published.key_id);
}

#[test]
fn no_file_holds_the_private_half_of_the_key() {
    let ws = sample_with_runners();
    let dir = folder("private");
    let store = MemoryKeyStore::new();
    publish(&ws, &dir, &store, &Policy::default(), &mut rng()).expect("published");
    let kept = store.get(SIGNING_KEY_NAME).expect("the store answers").expect("the key");
    let seeds = kept.expose().split_once(':').expect("suite and seeds").1.to_string();
    for name in [SIGNED_FILE, KEY_FILE] {
        let text = fs::read_to_string(dir.join(name)).expect("a file");
        assert!(!text.contains(&seeds), "{name} holds the seeds of the key");
    }
    let files: Vec<String> = fs::read_dir(&dir).expect("a folder").flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(files.iter().all(|f| f == SIGNED_FILE || f == KEY_FILE), "nothing else was left: {files:?}");
}

#[test]
fn the_second_publish_signs_with_the_same_key() {
    let mut ws = sample_with_runners();
    let dir = folder("second");
    let store = MemoryKeyStore::new();
    let first = publish(&ws, &dir, &store, &Policy::default(), &mut rng()).expect("first");
    change(&mut ws);
    let second = publish(&ws, &dir, &store, &Policy::default(), &mut rng()).expect("second");
    assert!(!second.made_key);
    assert_eq!(second.key_id, first.key_id);
    assert!(second.rev > first.rev);
    assert_eq!(store.names().len(), 1);
    // the file in the folder is the newest, and it still verifies with the one public key
    let keys = read_public(&dir).keys().expect("the keys");
    let doc = open_settings(&read_signed(&dir), &Policy::default(), &keys).expect("a verified file");
    assert_eq!(doc.rev, second.rev);
}

#[test]
fn a_file_changed_by_hand_does_not_verify() {
    let ws = sample_with_runners();
    let dir = folder("forged");
    let store = MemoryKeyStore::new();
    publish(&ws, &dir, &store, &Policy::default(), &mut rng()).expect("published");
    let mut signed = read_signed(&dir);
    let mut doc = STANDARD.decode(&signed.document).expect("base64");
    let at = doc.iter().position(|b| *b == b'f').expect("a letter to change");
    doc[at] = b'g';
    signed.document = STANDARD.encode(&doc);
    let keys = read_public(&dir).keys().expect("the keys");
    let refusal = open_settings(&signed, &Policy::default(), &keys).expect_err("refused");
    assert_eq!(refusal.key, "azworkspace-runners-settings-unverified");
}

#[test]
fn the_state_is_never_then_current_then_changed_then_current_again() {
    let mut ws = sample_with_runners();
    let dir = folder("state");
    let store = MemoryKeyStore::new();
    assert_eq!(state_of(&ws), PublishState::Never);
    let first = publish(&ws, &dir, &store, &Policy::default(), &mut rng()).expect("first");
    ws.runners.published = Some(first.mark.clone());
    assert_eq!(state_of(&ws), PublishState::Current(first.rev));
    change(&mut ws);
    assert_eq!(state_of(&ws), PublishState::Changed(first.rev));
    let second = publish(&ws, &dir, &store, &Policy::default(), &mut rng()).expect("second");
    ws.runners.published = Some(second.mark.clone());
    assert_eq!(state_of(&ws), PublishState::Current(second.rev));
}

#[test]
fn a_change_the_revision_does_not_count_is_seen_through_the_digest() {
    let mut ws = sample_with_runners();
    let dir = folder("digest");
    let store = MemoryKeyStore::new();
    let published = publish(&ws, &dir, &store, &Policy::default(), &mut rng()).expect("published");
    ws.runners.published = Some(published.mark);
    // the address of a runner changes: the revision of the runners side stays
    let id = runner_of(&ws);
    let rev = ws.runners.rev;
    ws.server_mut(&id).expect("a runner").host = "198.51.100.99".to_string();
    assert_eq!(ws.runners.rev, rev);
    assert!(matches!(state_of(&ws), PublishState::Changed(_)), "the document names the address");
    // a change that the document does not hold is no change
    let before = digest_of(&ws);
    ws.people.clear();
    assert_eq!(digest_of(&ws), before);
}

#[test]
fn a_folder_that_is_not_there_is_refused_before_a_key_is_made() {
    let ws = sample_with_runners();
    let store = MemoryKeyStore::new();
    let missing = std::env::temp_dir().join(format!("azworkspace-publish-{}-nothing-here", std::process::id()));
    let refusal = publish(&ws, &missing, &store, &Policy::default(), &mut rng()).expect_err("refused");
    assert_eq!(refusal.key, "azworkspace-runners-publish-folder-missing");
    assert!(store.names().is_empty(), "no key is made for a folder that is not there");
}

#[test]
fn a_key_store_that_refuses_stops_the_publish_and_nothing_is_written() {
    let ws = sample_with_runners();
    let dir = folder("locked");
    let refusal = publish(&ws, &dir, &Locked, &Policy::default(), &mut rng()).expect_err("refused");
    assert_eq!(refusal.key, "azworkspace-key-store-failed");
    assert_eq!(fs::read_dir(&dir).expect("a folder").count(), 0);
}

#[test]
fn text_in_the_key_store_that_is_no_key_is_refused_and_not_replaced() {
    let ws = sample_with_runners();
    let dir = folder("bad-key");
    let store = MemoryKeyStore::new();
    for text in ["nothing", "x:AAAA", "5:@@@@", "5:AAAA"] {
        store.put(SIGNING_KEY_NAME, &Secret::new(text)).expect("kept");
        let refusal = publish(&ws, &dir, &store, &Policy::default(), &mut rng()).expect_err(text);
        assert_eq!(refusal.key, "azworkspace-runners-sign-failed", "{text}");
        assert_eq!(store.get(SIGNING_KEY_NAME).expect("asked").expect("kept").expose(), text, "the key of the user is not replaced");
    }
    assert_eq!(fs::read_dir(&dir).expect("a folder").count(), 0);
}

#[test]
fn the_text_of_the_key_in_the_store_reads_back_to_the_same_key() {
    let (public, keys) = sig::sig_keygen(sig::default_suite(false), &mut rng()).expect("a pair");
    let text = keys_text(&keys);
    let again: SigningKeys = keys_of_text(&text).expect("read back");
    assert_eq!(again.verify_keys(), public);
    assert_eq!(again.suite(), keys.suite());
}

#[test]
fn a_public_key_file_of_another_kind_or_layout_is_refused() {
    let (public, _keys) = sig::sig_keygen(sig::default_suite(false), &mut rng()).expect("a pair");
    let mut file = PublicKeyFile::of(&public);
    assert_eq!(file.keys().expect("read"), public);
    file.header.fmt_ver = KEY_FILE_FMT + 1;
    assert_eq!(file.keys().expect_err("too new").key, "azworkspace-runners-settings-bad");
    let mut file = PublicKeyFile::of(&public);
    file.parts[0].public = "@@@".to_string();
    assert_eq!(file.keys().expect_err("not base64").key, "azworkspace-runners-settings-bad");
}

#[test]
fn the_mark_is_saved_with_the_runners_and_an_old_file_without_it_reads() {
    use crate::runners::Runners;
    let mut ws = sample_with_runners();
    let old = serde_json::to_string(&ws.runners).expect("saved");
    assert!(!old.contains("published"), "a runners side that was never published saves no mark");
    ws.runners.published = Some(PublishedMark { rev: 3, digest: "ab".repeat(16) });
    let text = serde_json::to_string(&ws.runners).expect("saved");
    assert_eq!(serde_json::from_str::<Runners>(&text).expect("read"), ws.runners);
    assert_eq!(serde_json::from_str::<Runners>(&old).expect("an old file").published, None);
}
