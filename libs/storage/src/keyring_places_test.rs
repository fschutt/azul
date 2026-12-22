//! No order of failures, programs and versions loses a key, and none is ever reported missing because it could not be read.

use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
};

use super::*;

const ACCOUNT: &str = "azlin-workspace-account";
const DRIVE: &str = "azul-storage/drive-key/d_1";

/// A system's keyring that stops working after some calls, as when a program is ended or the person refuses.
#[derive(Clone, Default)]
struct System {
    entries: Arc<Mutex<BTreeMap<(String, String), (String, String)>>>,
    calls: Arc<AtomicUsize>,
    /// The call after which every call fails (`None`: none does).
    fails_after: Option<usize>,
    /// The entries that the person is asked about, and refuses.
    refused: Option<&'static str>,
    /// Android: the service does not count.
    one_place: bool,
    /// A Mac: a mark without its entry is another build's.
    other_builds: bool,
    /// It takes what it is given and keeps nothing.
    forgets: bool,
    questions: Arc<AtomicUsize>,
    locks: String,
}

impl System {
    fn new(test: &str) -> System {
        System { locks: test.to_string(), ..System::default() }
    }

    fn at(&self, service: &str, entry: &str) -> (String, String) {
        (if self.one_place { String::new() } else { service.to_string() }, entry.to_string())
    }

    fn call(&self) -> Result<(), KeyringError> {
        let before = self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fails_after.is_some_and(|last| before >= last) { Err(KeyringError::Unavailable) } else { Ok(()) }
    }

    fn put(&self, service: &str, entry: &str, secret: &str) {
        self.entries.lock().unwrap().insert(self.at(service, entry), (secret.to_string(), service.to_string()));
    }

    fn text(&self, service: &str, entry: &str) -> Option<String> {
        self.entries.lock().unwrap().get(&self.at(service, entry)).map(|(secret, _)| secret.clone())
    }

    fn label(&self, service: &str, entry: &str) -> Option<String> {
        self.entries.lock().unwrap().get(&self.at(service, entry)).map(|(_, label)| label.clone())
    }

    /// Every place that holds `secret`.
    fn holds(&self, secret: &str) -> usize {
        self.entries.lock().unwrap().values().filter(|(text, _)| text == secret).count()
    }
}

impl Services for System {
    fn get(&self, service: &str, entry: &str) -> Result<Option<String>, KeyringError> {
        self.call()?;
        let found = self.text(service, entry);
        if found.is_some() && service == BEFORE {
            self.questions.fetch_add(1, Ordering::SeqCst);
        }
        if found.is_some() && self.refused == Some(entry) {
            return Err(KeyringError::Denied);
        }
        Ok(found)
    }

    fn set(&self, service: &str, entry: &str, secret: &str, label: &str) -> Result<(), KeyringError> {
        self.call()?;
        if !self.forgets {
            self.entries.lock().unwrap().insert(self.at(service, entry), (secret.to_string(), label.to_string()));
        }
        Ok(())
    }

    fn has_other_builds(&self) -> bool {
        self.other_builds
    }

    fn delete(&self, service: &str, entry: &str) -> Result<(), KeyringError> {
        self.call()?;
        self.entries.lock().unwrap().remove(&self.at(service, entry));
        Ok(())
    }

    fn are_apart(&self) -> bool {
        !self.one_place
    }

    fn alone(&self, entry: &str) -> Result<crate::lock::HeldLock, KeyringError> {
        crate::lock::in_process(&format!("{}/{entry}", self.locks), std::time::Duration::from_secs(10)).map_err(|e| KeyringError::Failed(e.to_string()))
    }
}

#[test]
fn every_entry_of_the_programs_has_a_place_and_a_name_a_person_understands() {
    let id = "2f55aabbccddeeff00112233445566aa";
    let table = [
        (String::from(ACCOUNT), "io.azlin.workspace", "Azlin: account key"),
        (format!("{ACCOUNT}-{id}"), "io.azlin.workspace", "Azlin: account key 2f55"),
        (format!("azlin-workspace-ssh-vps1-{id}"), "io.azlin.ssh", "Azlin: SSH key vps1"),
        (String::from("AzMail/anna@example.org/imap"), "io.azlin.mail", "Azlin: mailbox anna@example.org"),
        (String::from("azlin-dav/7"), "io.azlin.mail", "Azlin: password of a calendar and contacts account"),
        (String::from("azul-storage/s3/d_1/device-key"), "io.azlin.storage", "Azlin: sign-in of the drive d_1"),
        (String::from(DRIVE), "io.azlin.storage", "Azlin: key of the drive d_1"),
        (String::from("forge/anna@github.com/grant"), "io.azlin.git", "Azlin: sign-in at anna@github.com"),
        (String::from("azworkspace.provider.hetzner"), "io.azlin.hosting", "Azlin: access to hetzner"),
        (String::from("azworkspace.cloudflare.zone-token.example.org"), "io.azlin.hosting", "Azlin: access to the DNS of example.org"),
        (String::from("azworkspace.cloudflare.oauth"), "io.azlin.hosting", "Azlin: access to Cloudflare"),
        (String::from("ai-remote/mistral"), "io.azlin.ai", "Azlin: key for the AI service mistral"),
    ];
    for (entry, service, label) in table {
        let place = place_of(&entry).unwrap_or_else(|| panic!("{entry} has no place"));
        assert_eq!((place.service, place.label.as_str()), (service, label), "{entry}");
    }
    for kind in crate::footprint::KeyEntry::ALL {
        let place = place_of(&kind.name("d_1")).expect("a drive's entry");
        assert_eq!(place.service, "io.azlin.storage", "{kind:?}");
        assert!(place.label.ends_with("d_1"), "{kind:?}: {}", place.label);
    }
    assert_eq!(place_of("something/else"), None);
    let mut services: Vec<&str> = Purpose::ALL.iter().map(|purpose| purpose.service()).collect();
    services.dedup();
    assert_eq!(services.len(), Purpose::ALL.len());
    assert!(!services.contains(&BEFORE));
}

#[test]
fn an_entry_moves_at_its_first_need_and_is_asked_for_once() {
    let system = System::new("moves");
    system.put(BEFORE, DRIVE, "key");
    let keyring = Placed::new(system.clone());
    assert_eq!(keyring.get(DRIVE), Ok(Some(String::from("key"))));
    assert_eq!(system.questions.load(Ordering::SeqCst), 1, "the old place is read once");
    assert_eq!(system.text("io.azlin.storage", DRIVE).as_deref(), Some("key"));
    assert_eq!(system.text(BEFORE, DRIVE).as_deref(), Some(MOVED), "an AzDrive of the time before makes no second key");
    assert_eq!(system.label("io.azlin.storage", DRIVE).as_deref(), Some("Azlin: key of the drive d_1"));
    assert_eq!(keyring.get(DRIVE), Ok(Some(String::from("key"))));
    assert_eq!(system.questions.load(Ordering::SeqCst), 1);
    // a password that is typed again leaves nothing behind
    system.put(BEFORE, "AzMail/anna/imap", "password");
    assert_eq!(keyring.get("AzMail/anna/imap"), Ok(Some(String::from("password"))));
    assert_eq!(system.text(BEFORE, "AzMail/anna/imap"), None);
}

#[test]
fn a_program_that_is_ended_at_any_moment_of_the_move_leaves_the_key() {
    for entry in [ACCOUNT, DRIVE] {
        for last in 0..14 {
            let system = System::new("ended");
            system.put(BEFORE, entry, "key");
            let broken = Placed::new(System { fails_after: Some(last), ..system.clone() });
            let answer = broken.get(entry);
            assert_ne!(answer, Ok(None), "{entry}, ended after {last} calls: never said to be missing");
            assert!(system.holds("key") >= 1, "{entry}, ended after {last} calls: it is somewhere");
            assert_eq!(Placed::new(system.clone()).get(entry), Ok(Some(String::from("key"))), "{entry}, ended after {last} calls: the next start finds it");
        }
    }
}

#[test]
fn a_name_that_is_changed_and_ended_at_any_moment_leaves_the_key() {
    for last in 0..14 {
        let system = System::new("renamed");
        Placed::new(system.clone()).set(ACCOUNT, "key").expect("kept");
        let broken = Placed::new(System { fails_after: Some(last), calls: Arc::default(), ..system.clone() });
        broken.called(ACCOUNT, "Anna's work");
        let _broken_off = broken.remake(ACCOUNT, "key", false);
        assert_eq!(Placed::new(system.clone()).get(ACCOUNT), Ok(Some(String::from("key"))), "ended after {last} calls");
    }
    let system = System::new("renamed");
    let keyring = Placed::new(system.clone());
    keyring.set(ACCOUNT, "key").expect("kept");
    keyring.called(ACCOUNT, "Anna's work");
    keyring.remake(ACCOUNT, "key", false).expect("made anew");
    assert_eq!(system.label("io.azlin.workspace", ACCOUNT).as_deref(), Some("Azlin: account key \u{201c}Anna's work\u{201d}"));
    assert_eq!(system.holds("key"), 1, "no copy stays");
}

#[test]
fn a_refusal_is_never_a_missing_key() {
    for service in [BEFORE, "io.azlin.workspace"] {
        let system = System { refused: Some(ACCOUNT), ..System::new("refused") };
        system.put(service, ACCOUNT, "key");
        assert_eq!(Placed::new(system.clone()).get(ACCOUNT), Err(KeyringError::Denied), "{service}");
        assert_eq!(system.text(service, ACCOUNT).as_deref(), Some("key"), "{service}: and it stays");
    }
}

#[test]
fn a_program_of_an_earlier_version_finds_something_that_is_no_key() {
    let system = System::new("earlier");
    system.put(BEFORE, ACCOUNT, "3:c2VlZA==");
    let keyring = Placed::new(system.clone());
    assert_eq!(keyring.get(ACCOUNT), Ok(Some(String::from("3:c2VlZA=="))));
    // it asks whether there is an entry before it makes one
    assert_eq!(system.text(BEFORE, ACCOUNT).as_deref(), Some(MOVED));
    // a mark alone is no key: it was moved, and then its new place was emptied
    system.delete("io.azlin.workspace", ACCOUNT).expect("emptied");
    assert_eq!(keyring.get(ACCOUNT), Ok(None));
    // a new account leaves the mark too, and its removal takes it away
    keyring.set(ACCOUNT, "3:bmV3").expect("kept");
    assert_eq!(system.text(BEFORE, ACCOUNT).as_deref(), Some(MOVED));
    keyring.delete(ACCOUNT).expect("removed");
    assert_eq!((system.text(BEFORE, ACCOUNT), keyring.get(ACCOUNT)), (None, Ok(None)));
}

#[test]
fn two_programs_that_move_at_once_end_with_one_key() {
    for round in 0..50 {
        let system = System::new(&format!("two-{round}"));
        system.put(BEFORE, ACCOUNT, "key");
        let answers: Vec<_> = std::thread::scope(|scope| {
            let runs: Vec<_> = (0..4).map(|_| { let system = system.clone(); scope.spawn(move || Placed::new(system).get(ACCOUNT)) }).collect();
            runs.into_iter().map(|run| run.join().expect("a program")).collect()
        });
        assert!(answers.iter().all(|answer| answer.as_ref().is_ok_and(|text| text.as_deref() == Some("key"))), "{answers:?}");
        assert_eq!(system.holds("key"), 1);
    }
}

#[test]
fn a_new_value_that_another_program_writes_during_the_move_wins() {
    for round in 0..50 {
        let system = System::new(&format!("writes-{round}"));
        system.put(BEFORE, DRIVE, "old");
        std::thread::scope(|scope| {
            let (one, two) = (system.clone(), system.clone());
            scope.spawn(move || Placed::new(one).get(DRIVE).expect("an answer"));
            scope.spawn(move || Placed::new(two).set(DRIVE, "new").expect("kept"));
        });
        assert_eq!(Placed::new(system).get(DRIVE), Ok(Some(String::from("new"))), "round {round}");
    }
}

#[test]
fn what_was_removed_does_not_come_back_and_what_could_not_be_removed_is_still_there() {
    let system = System::new("removed");
    system.put(BEFORE, DRIVE, "key");
    let keyring = Placed::new(system.clone());
    keyring.delete(DRIVE).expect("removed");
    assert_eq!(keyring.get(DRIVE), Ok(None));
    keyring.set(DRIVE, "key").expect("kept");
    let broken = Placed::new(System { fails_after: Some(0), ..system.clone() });
    assert!(broken.delete(DRIVE).is_err());
    assert_eq!(keyring.get(DRIVE), Ok(Some(String::from("key"))));
}

#[test]
fn a_system_that_ignores_the_service_keeps_its_entries() {
    let system = System { one_place: true, ..System::new("one-place") };
    system.put(BEFORE, ACCOUNT, "key");
    let keyring = Placed::new(system.clone());
    assert_eq!(keyring.get(ACCOUNT), Ok(Some(String::from("key"))));
    keyring.set(ACCOUNT, "other").expect("kept");
    assert_eq!(keyring.get(ACCOUNT), Ok(Some(String::from("other"))));
    keyring.called(ACCOUNT, "Anna's work");
    keyring.remake(ACCOUNT, "other", false).expect("nothing to do");
    assert_eq!(system.text(BEFORE, ACCOUNT).as_deref(), Some("other"), "no mark over the key");
    keyring.delete(ACCOUNT).expect("removed");
    assert_eq!(keyring.get(ACCOUNT), Ok(None));
}

#[test]
fn only_what_never_changes_is_remembered() {
    assert!(is_steady(ACCOUNT) && is_steady("azlin-workspace-ssh-vps1-00"));
    // another program may have used up the token of a drive since
    assert!(!is_steady("azul-storage/s3/d_1") && !is_steady(DRIVE) && !is_steady("something/else"));
}

#[test]
fn a_keyring_that_keeps_nothing_is_no_place_for_a_new_key() {
    let system = System { forgets: true, ..System::new("forgets") };
    assert!(Placed::new(system).set(ACCOUNT, "key").is_err(), "said at once, not at the next start");
    let system = System { forgets: true, ..System::new("forgets-moved") };
    system.put(BEFORE, DRIVE, "key");
    assert_eq!(Placed::new(system.clone()).get(DRIVE), Ok(Some(String::from("key"))));
    assert_eq!(system.text(BEFORE, DRIVE).as_deref(), Some("key"), "it stays where it can be read");
}

#[test]
fn an_entry_that_holds_another_key_now_is_not_made_anew() {
    let system = System::new("stale");
    let keyring = Placed::new(system.clone());
    keyring.set(ACCOUNT, "the key another window made").expect("kept");
    assert!(keyring.remake(ACCOUNT, "the key this window remembers", false).is_err());
    assert_eq!(keyring.get(ACCOUNT), Ok(Some(String::from("the key another window made"))));
    keyring.delete(ACCOUNT).expect("removed");
    assert!(keyring.remake(ACCOUNT, "key", false).is_err(), "and one that was removed does not come back");
    assert_eq!(keyring.get(ACCOUNT), Ok(None));
}

#[test]
fn a_look_moves_nothing() {
    let system = System::new("look");
    system.put(BEFORE, DRIVE, "key");
    let keyring = Placed::new(system.clone());
    assert_eq!(keyring.look(DRIVE), Ok(Some(String::from("key"))));
    assert_eq!((system.text(BEFORE, DRIVE).as_deref(), system.holds("key")), (Some("key"), 1), "an earlier version of its program finds it");
    assert_eq!(keyring.get(DRIVE), Ok(Some(String::from("key"))));
    assert_eq!(keyring.look(DRIVE), Ok(Some(String::from("key"))), "and it is found in its place");
}

#[test]
fn a_key_that_another_build_keeps_is_not_said_to_be_gone() {
    let system = System { other_builds: true, ..System::new("builds") };
    system.put(BEFORE, ACCOUNT, MOVED);
    let keyring = Placed::new(system.clone());
    assert_eq!(keyring.get(ACCOUNT), Err(KeyringError::Failed(ELSEWHERE.to_string())));
    // the recovery code puts the key here all the same
    keyring.set(ACCOUNT, "key").expect("kept");
    assert_eq!(keyring.get(ACCOUNT), Ok(Some(String::from("key"))));
}
