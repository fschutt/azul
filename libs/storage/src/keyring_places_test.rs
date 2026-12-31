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
        if found.is_some() && service == OTHERS {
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
        (format!("azworkspace.recovery.newest-{id}"), "io.azlin.workspace", "Azlin: date of the recovery code of account 2f55"),
        (String::from("azworkspace.somebody"), "io.azlin.workspace", "Azlin: somebody signed in on this computer"),
        (format!("azlin-workspace-ssh-vps1-{id}"), "io.azlin.ssh", "Azlin: SSH key vps1"),
        (String::from("AzMail/anna@example.org/imap"), "io.azlin.mail", "Azlin: mailbox anna@example.org"),
        (String::from("azlin-dav/7"), "io.azlin.mail", "Azlin: password of a calendar and contacts account"),
        (String::from("azul-storage/s3/d_1/device-key"), "io.azlin.storage", "Azlin: sign-in of the drive d_1"),
        (String::from(DRIVE), "io.azlin.storage", "Azlin: key of the drive d_1"),
        (format!("azlin-account/{id}/workspace/device"), "io.azlin.storage", "Azlin: this computer's keys of the storage account 2f55"),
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
    assert!(!services.contains(&OTHERS));
}

const ANNA: &str = "2f55aabbccddeeff00112233445566aa";
const BEN: &str = "77aa00112233445566778899aabbccdd";

/// Anna and Ben share a computer. What the system asks about names the account, and no two of their entries are the same one.
#[test]
fn what_belongs_to_an_account_says_whose_it_is() {
    let ssh = format!("azlin-workspace-ssh-vps1-{BEN}");
    let table = [
        ("azlin-workspace-runner-settings-signing", AccountKey::Signing, "", "io.azlin.workspace", "Azlin: key that signs the settings of your servers, account 2f55"),
        ("azlin-workspace-runner-settings-signing-before-0", AccountKey::Signing, "", "io.azlin.workspace", "Azlin: earlier key that signed the settings of your servers, account 2f55"),
        (ssh.as_str(), AccountKey::Ssh, "vps1", "io.azlin.ssh", "Azlin: SSH key vps1, account 2f55"),
        ("azlin-workspace-page-p1", AccountKey::PageLink, "", "io.azlin.hosting", "Azlin: key of the private link of a page, account 2f55"),
        ("azworkspace.relay.example.org", AccountKey::MailRelay, "example.org", "io.azlin.mail", "Azlin: password for sending mail of example.org, account 2f55"),
        ("azworkspace.cloudflare.zone-token.example.org", AccountKey::ZoneToken, "example.org", "io.azlin.hosting", "Azlin: access to the DNS of example.org, account 2f55"),
        ("azworkspace.cloudflare.oauth", AccountKey::Cloudflare, "", "io.azlin.hosting", "Azlin: access to Cloudflare, account 2f55"),
        ("azworkspace.registrar.cloudflare", AccountKey::Registrar, "", "io.azlin.hosting", "Azlin: access to Cloudflare, to buy domains, account 2f55"),
        ("azworkspace.provider.hetzner", AccountKey::Provider, "hetzner", "io.azlin.hosting", "Azlin: access to hetzner, account 2f55"),
        ("azworkspace/vm-token/hetzner", AccountKey::Servers, "hetzner", "io.azlin.hosting", "Azlin: access to the servers at hetzner, account 2f55"),
        ("azworkspace/ticket-key/hetzner", AccountKey::Support, "hetzner", "io.azlin.hosting", "Azlin: access to the support of hetzner, account 2f55"),
    ];
    for (name, key, readable, service, label) in table {
        assert_eq!(account_key(name), Some((key, readable.to_string())), "{name}");
        let (anna, ben) = (entry_of(ANNA, name), entry_of(BEN, name));
        assert!(anna != ben && anna != name, "{name}");
        let (place, alone) = (place_of(&anna).expect("a place"), place_of(name).expect("a place"));
        assert_eq!((place.service, place.label.as_str()), (service, label), "{name}");
        assert_eq!((place.steady, place.never_twice), (alone.steady, alone.never_twice), "{name}");
        assert_eq!(is_steady(&anna), is_steady(name), "{name}");
        let older = older_entry_of(ANNA, name);
        assert_eq!(place_of(&older).map(|place| (place.service, place.label)), Some((service, format!("{label}, older"))), "{name}");
        assert_eq!((account_of(&anna), account_of(&older), account_of(name)), (Some(ANNA), Some(ANNA), None), "{name}");
        // a name that says whose it is stays as it is
        assert_eq!((entry_of(BEN, &anna), account_key(&anna)), (anna.clone(), None), "{name}");
    }
}

#[test]
fn what_the_accounts_of_a_computer_share_has_one_name() {
    let recovery = format!("azworkspace.recovery.newest-{ANNA}");
    for name in [ACCOUNT, "azworkspace.recovery.newest", recovery.as_str(), "azworkspace.somebody", "AzMail/anna@example.org/imap", DRIVE, "azcloud/checkouts", "something/else"] {
        assert_eq!((account_key(name), entry_of(ANNA, name).as_str()), (None, name), "{name}");
        assert_eq!(place_of(&format!("account/{ANNA}/{name}")), None, "{name}");
    }
    assert_eq!(place_of("account//azworkspace.cloudflare.oauth"), None);
    assert_eq!(place_of("account/../azworkspace.cloudflare.oauth"), None);
}

#[test]
fn an_entry_that_an_earlier_version_left_elsewhere_is_not_read_and_not_touched() {
    let system = System::new("earlier");
    for entry in [ACCOUNT, DRIVE] {
        system.put(OTHERS, entry, "old");
        let keyring = Placed::new(system.clone());
        assert_eq!(keyring.get(entry), Ok(None));
        keyring.set(entry, "key").expect("kept");
        assert_eq!(keyring.get(entry), Ok(Some(String::from("key"))));
        keyring.delete(entry).expect("removed");
        assert_eq!((keyring.get(entry), system.text(OTHERS, entry).as_deref()), (Ok(None), Some("old")));
    }
    assert_eq!(system.questions.load(Ordering::SeqCst), 0, "nobody was asked about it");
    // a name the list does not know is there
    Placed::new(system.clone()).set("something/else", "text").expect("kept");
    assert_eq!(system.text(OTHERS, "something/else").as_deref(), Some("text"));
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
    let system = System { refused: Some(ACCOUNT), ..System::new("refused") };
    system.put("io.azlin.workspace", ACCOUNT, "key");
    assert_eq!(Placed::new(system.clone()).get(ACCOUNT), Err(KeyringError::Denied));
    assert_eq!(system.text("io.azlin.workspace", ACCOUNT).as_deref(), Some("key"), "and it stays");
}

#[test]
fn what_was_removed_does_not_come_back_and_what_could_not_be_removed_is_still_there() {
    let system = System::new("removed");
    system.put("io.azlin.storage", DRIVE, "key");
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
    system.put(OTHERS, ACCOUNT, "key");
    let keyring = Placed::new(system.clone());
    assert_eq!(keyring.get(ACCOUNT), Ok(Some(String::from("key"))));
    keyring.set(ACCOUNT, "other").expect("kept");
    assert_eq!(keyring.get(ACCOUNT), Ok(Some(String::from("other"))));
    keyring.called(ACCOUNT, "Anna's work");
    keyring.remake(ACCOUNT, "other", false).expect("nothing to do");
    assert_eq!(system.text(OTHERS, ACCOUNT).as_deref(), Some("other"));
    keyring.delete(ACCOUNT).expect("removed");
    assert_eq!(keyring.get(ACCOUNT), Ok(None));
}

/// A rebuild that is cut off leaves a copy of the key: it is as good as the key.
#[test]
fn a_copy_of_the_key_of_an_account_is_one() {
    for key in [String::from(ACCOUNT), format!("{ACCOUNT}.copy"), format!("{ACCOUNT}-2f55"), format!("{ACCOUNT}-2f55.copy")] {
        assert!(is_account_key(&key), "{key}");
    }
    for other in ["azlin-workspace-accounts", "azlin-workspace-ssh-vps1-00", "azworkspace.recovery.newest-2f55", "azworkspace.somebody"] {
        assert!(!is_account_key(other), "{other}");
    }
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
