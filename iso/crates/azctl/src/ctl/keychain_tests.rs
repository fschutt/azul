//! The signing keys are unlocked when an operation signs, once for a burst of signatures, and
//! never to read: a key store in memory counts how often its owner is asked.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;

/// A key store in memory: it counts the owner's confirmations and the signing keys it handed
/// out, and refuses to confirm while `refuse` is set.
#[derive(Default)]
pub(crate) struct Counting {
    items: Mutex<BTreeMap<String, String>>,
    confirms: AtomicUsize,
    signing_reads: AtomicUsize,
    refuse: AtomicBool,
}

impl Counting {
    pub(crate) fn confirms(&self) -> usize {
        self.confirms.load(Ordering::SeqCst)
    }

    pub(crate) fn signing_reads(&self) -> usize {
        self.signing_reads.load(Ordering::SeqCst)
    }
}

impl KeyStore for Counting {
    fn get(&self, name: &str) -> Option<String> {
        let found = self.items.lock().unwrap().get(name).cloned();
        if found.is_some() && is_signing_key(name) {
            self.signing_reads.fetch_add(1, Ordering::SeqCst);
        }
        found
    }

    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        self.items
            .lock()
            .unwrap()
            .insert(name.to_string(), value.to_string());
        Ok(())
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        self.items.lock().unwrap().remove(name);
        Ok(())
    }

    fn confirm(&self, _reason: &str) -> Result<(), String> {
        self.confirms.fetch_add(1, Ordering::SeqCst);
        if self.refuse.load(Ordering::SeqCst) {
            return Err("the owner said no".into());
        }
        Ok(())
    }
}

/// A token master of two generations, newest first, as the keychain keeps it.
pub(crate) const MASTERS: &str =
    "g2:AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=,g1:AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";

fn keyring() -> (Arc<Counting>, Keyring) {
    let store = Arc::new(Counting::default());
    let k = Keyring::new(store.clone());
    (store, k)
}

#[test]
fn only_the_keys_that_sign_are_signing_keys() {
    for name in [
        "trial/token-master",
        "live/token-master-next",
        "trial/jwt-seed",
        "live/map-key",
    ] {
        assert!(is_signing_key(name), "{name}");
    }
    for name in [
        "trial/turso-token",
        "trial/token-master.pub",
        "trial/node/n1/admin-token",
        "trial/block/b1/box-secret",
        "trial/moderation-key",
        "secrets/identity",
    ] {
        assert!(!is_signing_key(name), "{name}");
    }
}

#[test]
fn a_burst_of_signatures_asks_the_owner_once() {
    let (store, k) = keyring();
    k.set("trial/token-master", MASTERS).unwrap();
    k.set(
        "trial/jwt-seed",
        "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
    )
    .unwrap();
    k.lock();
    assert_eq!(store.confirms(), 0, "storing a key asks nobody");
    for _ in 0..3 {
        assert_eq!(k.get("trial/token-master").as_deref(), Some(MASTERS));
    }
    assert!(k.get("trial/jwt-seed").is_some());
    assert!(
        k.get("trial/token-master-next").is_none(),
        "no unfinished rotation"
    );
    assert_eq!(store.confirms(), 1, "one unlock for every key of the burst");
}

#[test]
fn the_unlock_ends_with_its_time_and_with_a_lock() {
    let store = Arc::new(Counting::default());
    let short = Keyring::new(store.clone()).with_unlock_for(Duration::ZERO);
    short.set("trial/token-master", MASTERS).unwrap();
    short.lock();
    short.get("trial/token-master").unwrap();
    short.get("trial/token-master").unwrap();
    assert_eq!(store.confirms(), 2, "an unlock of no time asks every time");

    let (store, k) = keyring();
    k.set("trial/token-master", MASTERS).unwrap();
    k.lock();
    k.get("trial/token-master").unwrap();
    k.lock();
    k.get("trial/token-master").unwrap();
    assert_eq!(store.confirms(), 2, "a lock forgets the unlocked keys");
    assert_eq!(UNLOCK_FOR, Duration::from_secs(5 * 60));
}

#[test]
fn a_refused_unlock_reads_no_key() {
    let (store, k) = keyring();
    k.set("trial/token-master", MASTERS).unwrap();
    k.lock();
    store.refuse.store(true, Ordering::SeqCst);
    assert!(k.get("trial/token-master").is_none());
    assert_eq!(store.signing_reads(), 0, "the key was not read");
    store.refuse.store(false, Ordering::SeqCst);
    assert!(
        k.get("trial/token-master").is_some(),
        "the next signature asks again"
    );
    assert_eq!(store.confirms(), 2);
}

#[test]
fn a_plain_secret_is_read_without_asking() {
    let (store, k) = keyring();
    k.set("trial/turso-token", "a token").unwrap();
    assert_eq!(k.get("trial/turso-token").as_deref(), Some("a token"));
    assert_eq!(store.confirms(), 0);
}

#[test]
fn the_public_halves_are_kept_beside_the_keys_and_read_without_asking() {
    let (store, k) = keyring();
    k.set("trial/token-master", MASTERS).unwrap();
    k.set(
        "trial/map-key",
        "g0:BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=",
    )
    .unwrap();
    k.set(
        "trial/jwt-seed",
        "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
    )
    .unwrap();
    // another process: nothing unlocked, only the store
    let fresh = Keyring::new(store.clone());
    let reads = store.signing_reads();
    let masters: Vec<azlin_proto::master::Pin> = fresh
        .public("trial/token-master")
        .unwrap()
        .split(',')
        .map(|a| azlin_proto::master::Pin::parse_anchor(a).unwrap())
        .collect();
    let held = azlin_proto::master::MasterKey::parse_list(MASTERS).unwrap();
    assert_eq!(masters.len(), 2);
    assert_eq!(
        (masters[0].gen, masters[0].pubkey.clone()),
        (2, held[0].public_b64())
    );
    assert_eq!(
        (masters[1].gen, masters[1].pubkey.clone()),
        (1, held[1].public_b64())
    );
    let map =
        azlin_proto::master::Pin::parse_anchor(&fresh.public("trial/map-key").unwrap()).unwrap();
    assert_eq!(map.gen, 0);
    assert!(fresh.public("trial/jwt-seed").is_some());
    assert!(fresh.public("trial/token-master-next").is_none());
    assert_eq!(store.confirms(), 0, "a public half asks nobody");
    assert_eq!(store.signing_reads(), reads, "and reads no signing key");
    let public = fresh.public("trial/token-master").unwrap();
    assert!(
        !public.contains("AQEBAQEB") && !public.contains("AgICAgIC"),
        "no secret in it: {public}"
    );

    // a key goes, and its public half with it
    k.delete("trial/map-key").unwrap();
    assert!(Keyring::new(store.clone())
        .public("trial/map-key")
        .is_none());
}

#[test]
fn a_key_from_before_the_public_halves_gets_its_half_on_the_first_read() {
    let store = Arc::new(Counting::default());
    // written by an azctl that kept no public half
    store.set("trial/token-master", MASTERS).unwrap();
    let k = Keyring::new(store.clone());
    assert!(k.public("trial/token-master").is_some());
    assert_eq!(store.confirms(), 0);
    assert!(store
        .items
        .lock()
        .unwrap()
        .contains_key("trial/token-master.pub"));
    let reads = store.signing_reads();
    assert!(Keyring::new(store.clone())
        .public("trial/token-master")
        .is_some());
    assert_eq!(
        store.signing_reads(),
        reads,
        "from then on only the half is read"
    );
}

/// The checks of a read (a row's signature, the map's own key, what `secrets status` says)
/// take the public halves; only a signature unlocks, and a burst of them once.
#[test]
fn reading_checks_with_public_halves_and_only_signing_unlocks() {
    let store = Arc::new(Counting::default());
    let k = Arc::new(Keyring::new(store.clone()));
    k.set("trial/token-master", MASTERS).unwrap();
    k.set(
        "trial/map-key",
        "g0:BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=",
    )
    .unwrap();
    k.set(
        "trial/jwt-seed",
        "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
    )
    .unwrap();
    k.lock();
    let io = crate::Io::new(std::io::sink(), std::io::sink()).with_keyring(k.clone());
    let (_run, _entered) = crate::ctx::begin(io);
    // the client a Ctl holds needs the process's TLS provider, as a run installs it
    azinit::util::install_crypto_provider();
    let ctl = super::super::control::Ctl::with_token("http://127.0.0.1:9", None, "trial");

    let (newest, next) = ctl.master_pins();
    assert_eq!(newest.map(|p| p.gen), Some(2));
    assert!(next.is_none());
    let _ = super::super::map::own_trust("trial", &[]);
    assert!(public(&super::super::config::secret_name("trial", "jwt-seed")).is_some());
    assert_eq!(store.confirms(), 0, "reading asked the owner");
    assert_eq!(store.signing_reads(), 0, "reading read a signing key");

    assert_eq!(ctl.token_master().unwrap().gen, 2);
    assert!(super::super::control::jwt_seed("trial").is_some());
    assert!(super::super::map::map_key("trial").is_some());
    assert_eq!(store.confirms(), 1, "one signing operation, one unlock");
}

// ---- the OS keychains: a missing secret is not a failed read -----------------------------------

#[test]
fn the_macos_keychain_tells_an_item_that_is_not_there_from_a_read_that_failed() {
    assert_eq!(
        macos_answer("trial/x", Ok(b"value".to_vec())),
        Ok(Some("value".to_string()))
    );
    let missing = (
        MACOS_NOT_FOUND,
        "The specified item could not be found in the keychain.".to_string(),
    );
    assert_eq!(macos_answer("trial/x", Err(missing)), Ok(None));
    // a locked keychain whose password was refused, a cancelled prompt: errors, not "no secret"
    for (code, why) in [
        (
            -25293,
            "The user name or passphrase you entered is not correct.",
        ),
        (-128, "User canceled the operation."),
    ] {
        let e = macos_answer("trial/x", Err((code, why.to_string()))).unwrap_err();
        assert!(e.contains("trial/x") && e.contains(why), "{e}");
    }
    assert!(
        macos_answer("trial/x", Ok(vec![0xff, 0xfe])).is_err(),
        "not text"
    );
}

#[test]
fn the_secret_service_tells_an_item_that_is_not_there_from_a_read_that_failed() {
    assert_eq!(
        secret_tool_answer("trial/x", true, b"value", b""),
        Ok(Some("value".to_string()))
    );
    // secret-tool says nothing and exits 1 when nothing matches
    assert_eq!(secret_tool_answer("trial/x", false, b"", b""), Ok(None));
    let e = secret_tool_answer(
        "trial/x",
        false,
        b"",
        b"secret-tool: Cannot autolaunch D-Bus without X11 $DISPLAY\n",
    )
    .unwrap_err();
    assert!(e.contains("trial/x") && e.contains("D-Bus"), "{e}");
}

#[test]
fn the_windows_vault_tells_an_item_that_is_not_there_from_a_read_that_failed() {
    assert_eq!(
        powershell_answer("trial/x", Some(0), b"value", b""),
        Ok(Some("value".to_string()))
    );
    assert_eq!(
        powershell_answer("trial/x", Some(VAULT_NOT_FOUND_EXIT), b"", b""),
        Ok(None)
    );
    let e = powershell_answer("trial/x", Some(1), b"", b"Access is denied.").unwrap_err();
    assert!(
        e.contains("trial/x") && e.contains("Access is denied"),
        "{e}"
    );
    assert!(
        windows_get_script("it's").contains("'it''s'"),
        "a quote in a name is escaped"
    );
}

#[test]
fn the_backend_is_the_one_azlin_keychain_names() {
    for (name, b) in [
        ("macos", Backend::MacOs),
        ("secret-tool", Backend::SecretTool),
        ("windows", Backend::Windows),
        ("file", Backend::File),
    ] {
        let io = crate::Io::new(std::io::sink(), std::io::sink()).with_var("AZLIN_KEYCHAIN", name);
        let (_run, _entered) = crate::ctx::begin(io);
        assert_eq!(backend(), b, "{name}");
    }
}

/// K10: a name `AZLIN_KEYCHAIN` does not know (a typo) is refused, never taken for the file.
#[test]
fn k10_an_unknown_keychain_name_is_refused() {
    for name in BACKEND_NAMES {
        let io = crate::Io::new(std::io::sink(), std::io::sink()).with_var("AZLIN_KEYCHAIN", name);
        let (_run, _entered) = crate::ctx::begin(io);
        assert_eq!(backend_refusal(), None, "{name}");
    }
    for typo in ["macOS", "keychain", "File", ""] {
        let io = crate::Io::new(std::io::sink(), std::io::sink()).with_var("AZLIN_KEYCHAIN", typo);
        let (_run, _entered) = crate::ctx::begin(io);
        let m = backend_refusal().unwrap_or_else(|| panic!("{typo:?} refused"));
        assert!(m.contains("AZLIN_KEYCHAIN"), "{m}");
    }
}

#[test]
fn a_keychain_that_cannot_be_read_is_said_and_named_never_taken_for_a_missing_secret() {
    let empty = tempfile::tempdir().unwrap();
    let said = super::super::test_io::Captured::default();
    let io = crate::Io::new(said.clone(), said.clone())
        .with_var("AZLIN_KEYCHAIN", "secret-tool")
        .with_var("PATH", empty.path());
    let (_run, _entered) = crate::ctx::begin(io);
    let e = backend_read("trial/x").unwrap_err();
    assert!(e.contains("secret-tool") && e.contains("libsecret"), "{e}");
    assert_eq!(super::get("trial/plain-token"), None);
    let text = said.text();
    assert!(
        text.contains("trial/plain-token") && text.contains("secret-tool"),
        "{text}"
    );
}
