//! The signing keys are unlocked when an operation signs, once for a burst of signatures, and
//! never to read: a key store in memory counts how often its owner is asked.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use azlin_proto::placement::fixture;
use azlin_proto::placement::sign::MapKeyCard;

use super::*;

/// What a locked keychain answers a read with (the double's [`Counting::lock_up`]).
pub(crate) const LOCKED: &str = "the test keychain is locked (the owner cancelled the prompt)";

/// What the double answers a write of the item [`Counting::refuse_writes_of`] names.
pub(crate) const REFUSED_WRITE: &str = "the test keychain took no more entries";

/// A key store in memory: it counts the owner's confirmations, the signing keys it handed out
/// and the writes it took; it refuses to confirm while `refuse` is set, and fails its reads the
/// way a locked keychain or a cancelled prompt does while [`Counting::lock_up`] says so (a read
/// that fails is no read that finds nothing: its `get` says none, as the OS store's does, and its
/// `read` says why).
#[derive(Default)]
pub(crate) struct Counting {
    items: Mutex<BTreeMap<String, String>>,
    confirms: AtomicUsize,
    signing_reads: AtomicUsize,
    refuse: AtomicBool,
    locked: AtomicBool,
    /// The one item whose reads fail (the rest read on): a prompt cancelled for one entry.
    locked_item: Mutex<Option<String>>,
    /// The one item whose writes fail (the rest write on): a keychain that took the first entry
    /// of a run and not the second.
    refused_item: Mutex<Option<String>>,
    fail_next: AtomicUsize,
    writes: AtomicUsize,
}

impl Counting {
    pub(crate) fn confirms(&self) -> usize {
        self.confirms.load(Ordering::SeqCst)
    }

    pub(crate) fn signing_reads(&self) -> usize {
        self.signing_reads.load(Ordering::SeqCst)
    }

    /// How many stores and removals it took.
    pub(crate) fn writes(&self) -> usize {
        self.writes.load(Ordering::SeqCst)
    }

    /// Every read fails with [`LOCKED`] from now on (`false`: they work again).
    pub(crate) fn lock_up(&self, locked: bool) {
        self.locked.store(locked, Ordering::SeqCst);
    }

    /// Reads of `name` fail with [`LOCKED`] from now on while every other item reads on (`None`:
    /// they work again): one entry whose prompt was cancelled.
    pub(crate) fn lock_up_item(&self, name: Option<&str>) {
        *self.locked_item.lock().unwrap() = name.map(str::to_string);
    }

    /// Writes of `name` fail from now on while every other item writes on (`None`: they work
    /// again).
    pub(crate) fn refuse_writes_of(&self, name: Option<&str>) {
        *self.refused_item.lock().unwrap() = name.map(str::to_string);
    }

    /// The next `n` reads fail with [`LOCKED`], then it answers (a prompt cancelled once).
    pub(crate) fn fail_next_reads(&self, n: usize) {
        self.fail_next.store(n, Ordering::SeqCst);
    }

    /// What is stored as `name`, looked at without a read that counts or fails.
    pub(crate) fn held(&self, name: &str) -> Option<String> {
        self.items.lock().unwrap().get(name).cloned()
    }

    /// Every item it holds, looked at without a read that counts or fails.
    pub(crate) fn items(&self) -> BTreeMap<String, String> {
        self.items.lock().unwrap().clone()
    }
}

impl KeyStore for Counting {
    fn get(&self, name: &str) -> Option<String> {
        self.read(name).ok().flatten()
    }

    fn read(&self, name: &str) -> Result<Option<String>, String> {
        let failing_once = self
            .fail_next
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok();
        let item_locked = self.locked_item.lock().unwrap().as_deref() == Some(name);
        if failing_once || item_locked || self.locked.load(Ordering::SeqCst) {
            return Err(LOCKED.to_string());
        }
        let found = self.items.lock().unwrap().get(name).cloned();
        if found.is_some() && is_signing_key(name) {
            self.signing_reads.fetch_add(1, Ordering::SeqCst);
        }
        Ok(found)
    }

    fn set(&self, name: &str, value: &str) -> Result<(), String> {
        if self.refused_item.lock().unwrap().as_deref() == Some(name) {
            return Err(REFUSED_WRITE.to_string());
        }
        self.writes.fetch_add(1, Ordering::SeqCst);
        self.items
            .lock()
            .unwrap()
            .insert(name.to_string(), value.to_string());
        Ok(())
    }

    fn delete(&self, name: &str) -> Result<(), String> {
        self.writes.fetch_add(1, Ordering::SeqCst);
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

/// A run whose key store is `store` and whose configuration lives in `dir`; a stray read of a
/// keychain lands in an encrypted file there, never in the computer's.
pub(crate) fn run_with(store: &Arc<Counting>, dir: &std::path::Path) -> crate::Io {
    run_with_ring(Arc::new(Keyring::new(store.clone())), dir)
}

/// [`run_with`] whose signing keys stay unlocked for no time (`unlock_for` of zero): a key read once
/// and then locked up is a read that fails, as it is once the burst of signatures is over. With the
/// burst a second read is answered from memory and the store is not asked.
pub(crate) fn run_with_no_burst(store: &Arc<Counting>, dir: &std::path::Path) -> crate::Io {
    run_with_ring(
        Arc::new(Keyring::new(store.clone()).with_unlock_for(Duration::ZERO)),
        dir,
    )
}

fn run_with_ring(ring: Arc<Keyring>, dir: &std::path::Path) -> crate::Io {
    crate::Io::new(std::io::sink(), std::io::sink())
        .with_var("AZLIN_CONFIG_DIR", dir.join("config"))
        .with_var("AZLIN_DEV_STATE", dir.join("dev"))
        .with_var("HOME", dir.join("home"))
        .with_var("AZLIN_KEYCHAIN", "file")
        .with_var("AZLIN_KEYCHAIN_PASSPHRASE", "a passphrase of the test")
        .with_keyring(ring)
}

#[test]
fn only_the_keys_that_sign_are_signing_keys() {
    for name in [
        "trial/token-master",
        "live/token-master-next",
        "trial/jwt-seed",
        "live/map-key",
        "live/payments-key",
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
    k.set("trial/map-key", &fixture::map_key(0).entry())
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
    let map = MapKeyCard::parse(&fresh.public("trial/map-key").unwrap()).unwrap();
    assert_eq!(map, fixture::map_key(0).card());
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
    k.set("trial/map-key", &fixture::map_key(0).entry())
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
    assert!(super::super::map::own_issuer("trial").is_ok());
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
fn the_windows_store_tells_an_entry_that_is_not_there_from_a_read_that_failed() {
    assert_eq!(
        windows_answer("trial/x", Ok(b"value".to_vec())),
        Ok(Some("value".to_string()))
    );
    let code = |code: u32, why: &str| Err((code, why.to_string()));
    assert_eq!(
        windows_answer("trial/x", code(1168, "Element not found.")),
        Ok(None)
    );
    let e = windows_answer("trial/x", code(5, "Access is denied.")).unwrap_err();
    assert!(
        e.contains("trial/x") && e.contains("Access is denied"),
        "{e}"
    );
    assert!(windows_answer("trial/x", Ok(vec![0xff, 0xfe])).is_err());
}

/// In a sign-in over ssh with a key each call ends with error 1312 (azbuild-win1, Windows Server 2025).
/// That is no missing entry, or azctl would make a new secret, and the error names the way out.
#[test]
fn a_sign_in_without_a_credential_manager_is_told_and_is_no_missing_entry() {
    let why = "A specified logon session does not exist. It may already have been terminated. (os error 1312)";
    let e = windows_answer("trial/x", Err((WINDOWS_NO_SESSION, why.to_string()))).unwrap_err();
    assert!(
        e.contains("trial/x") && e.contains("AZLIN_KEYCHAIN=file"),
        "{e}"
    );
    assert_eq!(e.matches("1312").count(), 1, "{e}");
    // no other error gets that advice
    let e = windows_refused(
        "store",
        "trial/x",
        (5, "Access is denied. (os error 5)".into()),
    );
    assert!(!e.contains("AZLIN_KEYCHAIN"), "{e}");
}

/// The name of a server or a cluster is part of a secret's name, and somebody who writes the control
/// database chose it. The name was text inside a PowerShell script, where U+2019 ends a string as `'`
/// does, and the rest of the name ran as a command. It is the name of an entry now, character for
/// character, and one that would name another entry is refused.
#[test]
fn a_hostile_name_is_only_the_name_of_an_entry_on_windows() {
    for quote in ['\'', '\u{2018}', '\u{2019}', '\u{201a}', '\u{201b}'] {
        let name = format!("trial/x{quote}); Start-Process calc; #");
        let target = windows_target(&name).expect("a name");
        let (end, text) = target.split_last().expect("it ends with a NUL");
        assert_eq!(*end, 0);
        let text = String::from_utf16(text).expect("text");
        assert_eq!(text, format!("{SERVICE}:{name}"));
    }
    assert!(windows_target("trial/x\0y").is_err());
}

#[test]
fn a_value_that_no_windows_entry_holds_is_refused_before_it_is_written() {
    let longest = "v".repeat(WINDOWS_LONGEST);
    assert_eq!(
        windows_value("trial/x", &longest).map(<[u8]>::len),
        Ok(2560)
    );
    let e = windows_value("trial/x", &format!("{longest}v")).unwrap_err();
    assert!(
        e.contains("2561") && e.contains("AZLIN_KEYCHAIN=file"),
        "{e}"
    );
}

/// No text of azctl becomes the source of a PowerShell script: a name or a value inside such a script
/// needs an escape that knows every quote of the language.
#[test]
fn azctl_runs_no_powershell() {
    use azlin_proto::pins::gate::kit::{Debt, Gate};
    use azlin_proto::pins::gate::{Needle, Root};
    Gate {
        name: "a PowerShell script made by azctl",
        roots: &[Root {
            dir: "iso/crates/azctl/src",
            min_files: 100,
        }],
        needles: vec![Needle::line(
            "powershell",
            |line| {
                let line = line.to_ascii_lowercase();
                line.matches("powershell").count() + line.matches("\"pwsh").count()
            },
            &[
                "let mut c = crate::ctx::command(\"powershell\");",
                "let mut c = crate::ctx::command(\"pwsh.exe\");",
            ],
            &["let ok = unsafe { CredWriteW(&entry, 0) };"],
        )],
        allows: &[],
        debt: Debt::None,
    }
    .run();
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
    // RF14 step 1: the three-state read says why; it never answers "absent" for a keychain it
    // could not read
    match read("trial/plain-token") {
        Read::Failed(why) => assert!(
            why.contains("secret-tool") && why.contains("libsecret"),
            "{why}"
        ),
        other => panic!("a keychain that could not be read answered {other:?}"),
    }
    // the readers that still fold a failure into none say what they could not read
    drop(super::get("trial/plain-token"));
    let text = said.text();
    assert!(
        text.contains("trial/plain-token") && text.contains("secret-tool"),
        "{text}"
    );
}

// ---- RF14 step 1: a read has three answers --------------------------------------------------------

/// ARCH28 AR3-2 step 1: found, not there and could not be read are three answers, for a plain
/// secret and for a signing key. A failed read is never an absent one, and it is not remembered.
#[test]
fn rf14_a_keyring_read_is_found_absent_or_failed_and_a_failure_is_no_absent_key() {
    let (store, k) = keyring();
    k.set("trial/turso-token", "a token").unwrap();
    k.set("trial/token-master", MASTERS).unwrap();
    k.lock();
    assert_eq!(
        k.read("trial/turso-token"),
        Read::Found("a token".to_string())
    );
    assert_eq!(
        k.read("trial/token-master"),
        Read::Found(MASTERS.to_string())
    );
    assert_eq!(k.read("trial/not-there"), Read::Absent);
    assert_eq!(
        k.read("trial/jwt-seed"),
        Read::Absent,
        "a signing key that is not there"
    );

    store.lock_up(true);
    k.lock();
    for name in [
        "trial/turso-token",
        "trial/token-master",
        "trial/not-there",
        "trial/jwt-seed",
    ] {
        match k.read(name) {
            Read::Failed(why) => assert!(why.contains(LOCKED), "{name}: {why}"),
            other => panic!("{name}: a locked keychain read as {other:?}"),
        }
    }
    // the keychain answers again: nothing was remembered
    store.lock_up(false);
    k.lock();
    assert_eq!(
        k.read("trial/turso-token"),
        Read::Found("a token".to_string())
    );
    assert_eq!(
        k.read("trial/token-master"),
        Read::Found(MASTERS.to_string())
    );
    assert_eq!(k.read("trial/not-there"), Read::Absent);
}

/// The owner's no to an unlock is a read that failed, not a key that is not there: a step that
/// makes a signing key when there is none must not make one over a key it was not allowed to read.
#[test]
fn rf14_an_owner_who_says_no_to_an_unlock_is_a_failed_read_not_an_absent_key() {
    let (store, k) = keyring();
    k.set("trial/token-master", MASTERS).unwrap();
    k.lock();
    store.refuse.store(true, Ordering::SeqCst);
    match k.read("trial/token-master") {
        Read::Failed(why) => assert!(why.contains("the owner said no"), "{why}"),
        other => panic!("a refused unlock read as {other:?}"),
    }
    assert_eq!(store.signing_reads(), 0, "the key was not read");
    store.refuse.store(false, Ordering::SeqCst);
    assert_eq!(
        k.read("trial/token-master"),
        Read::Found(MASTERS.to_string())
    );
    assert_eq!(store.confirms(), 2, "the next read asks again");
    // and once unlocked, the keys of the burst ride on that answer
    assert_eq!(
        k.read("trial/token-master"),
        Read::Found(MASTERS.to_string())
    );
    assert_eq!(store.confirms(), 2, "one unlock for the burst");
}

/// A key that is stored and does not read as a key is no absent key: a step that makes a key
/// when there is none must not make one over it (the public half would be none, and was read as
/// "absent").
#[test]
fn rf14_a_stored_key_that_does_not_read_as_a_key_is_an_error_not_an_absent_key() {
    let (store, k) = keyring();
    assert_eq!(k.public_checked("trial/token-master"), Ok(None));
    store.set("trial/token-master", "not a key").unwrap();
    let e = k.public_checked("trial/token-master").unwrap_err();
    assert!(e.contains("does not read as a key"), "{e}");
    store.set("trial/token-master", MASTERS).unwrap();
    assert!(k.public_checked("trial/token-master").unwrap().is_some());
    store.lock_up(true);
    assert_eq!(
        k.public_checked("trial/jwt-seed"),
        Err(LOCKED.to_string()),
        "a locked store is an error, not no key"
    );
    // the three-answer form of it
    let none = std::sync::Arc::new(Counting::default());
    let (_run, _entered) = crate::ctx::begin(
        crate::Io::new(std::io::sink(), std::io::sink())
            .with_keyring(Arc::new(Keyring::new(none.clone()))),
    );
    assert_eq!(read_public("trial/token-master"), Read::Absent);
    none.set("trial/token-master", "not a key").unwrap();
    assert!(matches!(read_public("trial/token-master"), Read::Failed(_)));
    none.set("trial/token-master", MASTERS).unwrap();
    assert!(matches!(read_public("trial/token-master"), Read::Found(_)));
}

/// The run's variable stands in for a secret of an environment that is not live; live reads its
/// own store (K10-4), and a secret that is not there is absent.
#[test]
fn rf14_the_read_takes_a_variable_for_a_stand_in_but_not_for_live() {
    let store = Arc::new(Counting::default());
    store.set("live/turso-token", "stored").unwrap();
    let io = crate::Io::new(std::io::sink(), std::io::sink())
        .with_keyring(Arc::new(Keyring::new(store.clone())))
        .with_var("AZLIN_SECRET_TRIAL_TURSO_TOKEN", "from the variable")
        .with_var("AZLIN_SECRET_LIVE_TURSO_TOKEN", "from the variable");
    let (_run, _entered) = crate::ctx::begin(io);
    assert_eq!(
        read("trial/turso-token"),
        Read::Found("from the variable".to_string())
    );
    assert_eq!(
        read("live/turso-token"),
        Read::Found("stored".to_string()),
        "live reads its own store"
    );
    assert_eq!(read("trial/other"), Read::Absent);
    store.lock_up(true);
    assert!(matches!(read("live/turso-token"), Read::Failed(_)));
}

/// `holds_none` is the create-if-absent test: only an absent answer makes, and a failed one
/// stops the step with the key store's reason, as `failed`.
#[test]
fn rf14_a_step_that_makes_a_secret_when_there_is_none_makes_it_only_on_absent() {
    assert!(holds_none("a seed", Read::Absent).unwrap());
    assert!(!holds_none("a seed", Read::Found("v".to_string())).unwrap());
    let e = holds_none("the seed", Read::Failed(LOCKED.to_string())).unwrap_err();
    assert_eq!(super::super::out::kind_of(&e), super::super::out::FAILED);
    let said = format!("{e:#}");
    assert!(said.contains("the seed") && said.contains(LOCKED), "{said}");
    assert!(said.contains("nothing was changed"), "{said}");
}

/// REVIEW28 C1-11: a debug build always opens the encrypted FILE with a passphrase that is built in
/// when `AZLIN_KEYCHAIN_PASSPHRASE` is not set, and nothing refused `--env live` there: the live
/// token master and signing seeds sat behind a passphrase anyone with the source knows. A live run
/// refuses that store; trial and dev do not, nor does live with a passphrase of its own or the OS
/// keychain.
#[test]
fn c1_11_a_live_run_refuses_a_debug_builds_test_file_keychain() {
    use super::super::env::Env;
    let run = |vars: &[(&str, &str)]| {
        // a run without a passphrase of its own is one that does not see the process's (ci-local.sh
        // and the test lanes export AZLIN_KEYCHAIN_PASSPHRASE: the refusal must not depend on it)
        let mut io = crate::Io::new(std::io::sink(), std::io::sink())
            .without_var("AZLIN_KEYCHAIN_PASSPHRASE");
        for (k, v) in vars {
            io = io.with_var(*k, *v);
        }
        io
    };
    // the file store with no passphrase of its own
    {
        let (_run, _entered) = crate::ctx::begin(run(&[("AZLIN_KEYCHAIN", "file")]));
        let why = backend_for(Env::of("live")).expect_err("live on a debug build's test file");
        assert!(
            why.contains("debug build") && why.contains("AZLIN_KEYCHAIN_PASSPHRASE"),
            "{why}"
        );
        assert_eq!(backend_for(Env::of("trial")), Ok(Backend::File));
        assert_eq!(backend_for(Env::of("dev")), Ok(Backend::File));
        // and the run's own gate says so before anything else is done
        let e = super::super::checked_env("live".to_string()).expect_err("refused");
        assert_eq!(super::super::out::kind_of(&e), super::super::out::USAGE);
        assert!(format!("{e:#}").contains("debug build"), "{e:#}");
        assert!(super::super::checked_env("trial".to_string()).is_ok());
    }
    // a passphrase of its own
    {
        let (_run, _entered) = crate::ctx::begin(run(&[
            ("AZLIN_KEYCHAIN", "file"),
            (
                "AZLIN_KEYCHAIN_PASSPHRASE",
                "a passphrase of the operator's",
            ),
        ]));
        assert_eq!(backend_for(Env::of("live")), Ok(Backend::File));
    }
    // the OS keychain
    {
        let (_run, _entered) = crate::ctx::begin(run(&[("AZLIN_KEYCHAIN", "macos")]));
        assert_eq!(backend_for(Env::of("live")), Ok(Backend::MacOs));
    }
}

// ---- ARCH29 C4: the seal. A creator takes an Absent, an overwrite a Found --------------------------

/// The gate that lists the writers that no witness reaches yet (a debt that burns down).
#[path = "keychain_writers_tests.rs"]
mod writers;

/// A run whose key store is a counting double (the double itself is returned to look at).
fn seal_io() -> (Arc<Counting>, crate::Io) {
    let store = Arc::new(Counting::default());
    let io = crate::Io::new(std::io::sink(), std::io::sink())
        .with_keyring(Arc::new(Keyring::new(store.clone())));
    (store, io)
}

/// The strict read mints the licence to make a secret only where nothing is stored, and a read that
/// failed gives no witness at all: it is an error with the key store's reason, kind `failed`.
#[test]
fn arch29_c4_seen_mints_an_absent_only_where_nothing_is_stored_and_a_failed_read_is_an_error() {
    let (store, io) = seal_io();
    let (_run, _entered) = crate::ctx::begin(io);
    match seen("trial/x", "the x").unwrap() {
        Seen::Absent(_) => {}
        other => panic!("nothing is stored: {other:?}"),
    }
    store.set("trial/x", "v").unwrap();
    match seen("trial/x", "the x").unwrap() {
        Seen::Found(v, _) => assert_eq!(v, "v"),
        other => panic!("stored: {other:?}"),
    }
    store.lock_up_item(Some("trial/x"));
    let e = seen("trial/x", "the x").unwrap_err();
    let said = format!("{e:#}");
    assert!(said.contains("the x") && said.contains(LOCKED), "{said}");
    assert_eq!(super::super::out::kind_of(&e), super::super::out::FAILED);
}

/// `create` writes through an `Absent` before it returns, hands back the `Found` of what it made,
/// and that proof is what a replacement and a cleanup name.
#[test]
fn arch29_c4_create_writes_through_an_absent_and_its_found_is_what_replace_and_remove_name() {
    let (store, io) = seal_io();
    let (_run, _entered) = crate::ctx::begin(io);
    let Seen::Absent(none) = seen("trial/y", "the y").unwrap() else {
        panic!("nothing is stored");
    };
    let made = create(none, "trial/y", "v1").unwrap();
    assert_eq!(store.held("trial/y").as_deref(), Some("v1"));
    replace(&made, "trial/y", "v2").unwrap();
    assert_eq!(store.held("trial/y").as_deref(), Some("v2"));
    remove(&made).unwrap();
    assert_eq!(store.held("trial/y"), None);
}

/// A witness is for the secret it was read for: another name is refused with nothing written, and a
/// store that takes no new entry hands back no proof.
#[test]
fn arch29_c4_a_witness_read_for_one_secret_writes_no_other_and_a_refused_write_makes_no_proof() {
    let (store, io) = seal_io();
    let (_run, _entered) = crate::ctx::begin(io);
    let Seen::Absent(none) = seen("trial/a", "the a").unwrap() else {
        panic!("nothing is stored");
    };
    let writes = store.writes();
    let why = create(none, "trial/b", "v").unwrap_err();
    assert!(why.contains("read for trial/a, not for trial/b"), "{why}");
    assert_eq!((store.writes(), store.held("trial/b")), (writes, None));
    store.set("trial/a", "mine").unwrap();
    store.set("trial/b", "theirs").unwrap();
    let Seen::Found(_, there) = seen("trial/a", "the a").unwrap() else {
        panic!("stored");
    };
    let writes = store.writes();
    let why = replace(&there, "trial/b", "z").unwrap_err();
    assert!(why.contains("read for trial/a, not for trial/b"), "{why}");
    assert_eq!(store.held("trial/b").as_deref(), Some("theirs"));
    assert_eq!(store.writes(), writes);
    // a store that takes no new entry: no proof, and the store's words
    store.refuse_writes_of(Some("trial/c"));
    let Seen::Absent(none) = seen("trial/c", "the c").unwrap() else {
        panic!("nothing is stored");
    };
    let why = create(none, "trial/c", "v").unwrap_err();
    assert!(why.contains(REFUSED_WRITE), "{why}");
    assert_eq!(store.held("trial/c"), None);
}

/// `put` is the strict read and then the write: a key store that cannot be read writes nothing
/// (it is no store without the secret), a missing secret is made, a stored one written over.
#[test]
fn arch29_c4_put_stops_on_a_failed_read_and_otherwise_creates_or_replaces() {
    let (store, io) = seal_io();
    let (_run, _entered) = crate::ctx::begin(io);
    store.lock_up(true);
    let e = put("trial/p", "the p", "v").unwrap_err();
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    assert_eq!(super::super::out::kind_of(&e), super::super::out::FAILED);
    assert_eq!(store.writes(), 0, "a failed read writes nothing");
    store.lock_up(false);
    put("trial/p", "the p", "v1").unwrap();
    assert_eq!(store.held("trial/p").as_deref(), Some("v1"));
    put("trial/p", "the p", "v2").unwrap();
    assert_eq!(store.held("trial/p").as_deref(), Some("v2"));
    store.refuse_writes_of(Some("trial/q"));
    let e = put("trial/q", "the q", "v").unwrap_err();
    let said = format!("{e:#}");
    assert!(
        said.contains("did not take the q") && said.contains(REFUSED_WRITE),
        "{said}"
    );
    assert_eq!(store.held("trial/q"), None);
    // what it hands back is the proof of what it made, which a cleanup names
    store.refuse_writes_of(None);
    let made = put("trial/r", "the r", "v").unwrap();
    remove(&made).unwrap();
    assert_eq!(store.held("trial/r"), None);
}

/// `get_lenient` is today's `get` under the name that says what it does: a failed read and a
/// missing secret both read as none, which is why every caller of it states its reason.
#[test]
fn arch29_c4_get_lenient_is_get_and_folds_a_failed_read_into_none() {
    let (store, io) = seal_io();
    let (_run, _entered) = crate::ctx::begin(io);
    assert_eq!(get_lenient("trial/g"), None);
    store.set("trial/g", "v").unwrap();
    assert_eq!(get_lenient("trial/g").as_deref(), Some("v"));
    assert_eq!(get_lenient("trial/g"), get("trial/g"));
    store.lock_up(true);
    assert_eq!(get_lenient("trial/g"), None, "locked reads as none");
    assert_eq!(get_lenient("trial/g"), get("trial/g"));
}

/// What a `Seen` prints never includes the secret it found.
#[test]
fn arch29_c4_a_seen_never_prints_the_secret() {
    let (store, io) = seal_io();
    let (_run, _entered) = crate::ctx::begin(io);
    store.set("trial/s", "the-secret-value").unwrap();
    let said = format!("{:?}", seen("trial/s", "the s").unwrap());
    assert!(!said.contains("the-secret-value"), "{said}");
    assert!(
        said.contains("trial/s"),
        "the proof names the secret: {said}"
    );
}

/// `seen_public` is `seen` for the creators of the signing keys: it reads the public half, so it
/// asks nobody to unlock the key, mints an `Absent` only where no key is kept, and a read that
/// failed is the error.
#[test]
fn arch29_c4_seen_public_asks_nobody_to_unlock_and_mints_an_absent_only_where_no_key_is_kept() {
    let (store, io) = seal_io();
    let (_run, _entered) = crate::ctx::begin(io);
    let name = "trial/jwt-seed";
    let Seen::Absent(none) = seen_public(name, "the JWT seed").unwrap() else {
        panic!("no key is kept");
    };
    create(
        none,
        name,
        "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
    )
    .unwrap();
    assert!(store.held(name).is_some() && store.held("trial/jwt-seed.pub").is_some());
    store.lock_up_item(None);
    match seen_public(name, "the JWT seed").unwrap() {
        Seen::Found(public, _) => assert!(!public.is_empty(), "the public half"),
        other => panic!("a key is kept: {other:?}"),
    }
    assert_eq!(store.confirms(), 0, "nobody was asked to unlock the key");
    store.lock_up_item(Some("trial/jwt-seed.pub"));
    let e = seen_public(name, "the JWT seed").unwrap_err();
    assert!(format!("{e:#}").contains(LOCKED), "{e:#}");
    assert_eq!(super::super::out::kind_of(&e), super::super::out::FAILED);
}
