//! The tokens of an earlier version: read for a delete, taken out of the keyring when no server of any account needs them, and never said
//! to be gone when the keyring kept them.

use azul_storage::{
    keyring::{KeyringError, KeyringStore, MemoryKeyring},
    testing::TempDir,
};

use super::{
    model::{ProviderId, PROVIDERS},
    ordered::{lists_in, VmIntent, VmJournalFile, VmState, JOURNAL_FILE},
    token::*,
};
use crate::{accounts_here::folder_of, registrar::Money};

const TOKEN: &str = "htz-token-that-must-never-be-written-anywhere-0123456789abcdef";

fn server(provider: ProviderId, state: VmState, server_id: Option<&str>) -> VmIntent {
    VmIntent {
        seq: 1,
        provider,
        name: "azlin-x".to_string(),
        region: "fsn1".to_string(),
        size: "cx22".to_string(),
        price: Money::parse("3.79").unwrap(),
        currency: "EUR".to_string(),
        at: 1_796_000_000,
        state,
        server_id: server_id.map(str::to_string),
        key_id: None,
        ipv4: None,
        delete_lost: false,
    }
}

fn list(intents: Vec<VmIntent>) -> VmJournalFile {
    VmJournalFile { intents, ..VmJournalFile::new() }
}

fn with_every_token() -> MemoryKeyring {
    let keyring = MemoryKeyring::new();
    for provider in PROVIDERS {
        keyring.set(&entry_name(provider), TOKEN).unwrap();
    }
    keyring
}

fn of(swept: &[(ProviderId, Swept)], provider: ProviderId) -> &Swept {
    &swept.iter().find(|(id, _)| *id == provider).unwrap().1
}

#[test]
fn each_provider_has_its_own_entry_in_the_keyring() {
    let mut names: Vec<String> = PROVIDERS.iter().map(|p| entry_name(*p)).collect();
    assert!(names.iter().all(|n| n.starts_with("azworkspace/vm-token/")));
    names.sort();
    names.dedup();
    assert_eq!(names.len(), PROVIDERS.len());
}

#[test]
fn a_token_is_read_and_forgotten_and_an_empty_entry_is_none() {
    let keyring = with_every_token();
    let vault = TokenVault::new(&keyring);
    assert_eq!(vault.load(ProviderId::Hetzner).unwrap().unwrap().expose(), TOKEN);
    vault.forget(ProviderId::Hetzner).unwrap();
    assert!(vault.load(ProviderId::Hetzner).unwrap().is_none());
    vault.forget(ProviderId::Hetzner).unwrap();
    assert!(vault.load(ProviderId::Vultr).unwrap().is_some(), "another provider has its own entry");
    keyring.set(&entry_name(ProviderId::Linode), "").unwrap();
    assert!(vault.load(ProviderId::Linode).unwrap().is_none());
}

#[test]
fn a_token_that_was_kept_for_ordering_only_goes_and_the_next_look_finds_none() {
    let keyring = with_every_token();
    let other = "azworkspace/ticket-key/linode";
    keyring.set(other, "a key for tickets").unwrap();
    let swept = sweep(&[list(Vec::new())], &keyring);
    assert_eq!(swept.len(), PROVIDERS.len());
    assert!(swept.iter().all(|(_, one)| *one == Swept::Removed), "{swept:?}");
    assert_eq!(keyring.names(), vec![other.to_string()], "nothing else is touched");
    assert!(sweep(&[list(Vec::new())], &keyring).iter().all(|(_, one)| *one == Swept::Absent));
}

#[test]
fn a_token_stays_while_a_server_can_be_deleted_with_it() {
    let keyring = with_every_token();
    let lists = [
        list(vec![server(ProviderId::Hetzner, VmState::Ready, Some("42")), server(ProviderId::Vultr, VmState::Deleted, Some("43"))]),
        // another account of this computer
        list(vec![server(ProviderId::Linode, VmState::Deleting, Some("44")), server(ProviderId::DigitalOcean, VmState::Unknown, None)]),
    ];
    let swept = sweep(&lists, &keyring);
    assert_eq!((of(&swept, ProviderId::Hetzner), of(&swept, ProviderId::Linode)), (&Swept::InUse, &Swept::InUse));
    assert_eq!(of(&swept, ProviderId::Vultr), &Swept::Removed, "its server is gone");
    assert_eq!(of(&swept, ProviderId::DigitalOcean), &Swept::Removed, "without its number the app cannot delete it: the person does");
    let vault = TokenVault::new(&keyring);
    assert!(vault.load(ProviderId::Hetzner).unwrap().is_some() && vault.load(ProviderId::Linode).unwrap().is_some());
}

struct Broken {
    reads: bool,
}

impl KeyringStore for Broken {
    fn get(&self, _key: &str) -> Result<Option<String>, KeyringError> {
        if self.reads {
            Ok(Some(TOKEN.to_string()))
        } else {
            Err(KeyringError::Unavailable)
        }
    }
    fn set(&self, _key: &str, _secret: &str) -> Result<(), KeyringError> {
        Err(KeyringError::Denied)
    }
    fn delete(&self, _key: &str) -> Result<(), KeyringError> {
        Err(KeyringError::Denied)
    }
}

#[test]
fn a_keyring_that_does_not_let_go_of_a_token_is_told_and_never_called_removed() {
    for reads in [true, false] {
        let broken = Broken { reads };
        for (provider, swept) in sweep(&[list(Vec::new())], &broken) {
            let Swept::NotRemoved(words) = swept else { panic!("{provider:?}: {swept:?}") };
            assert_eq!((words.key.as_str(), words.get("provider")), ("azworkspace-vm-token-keyring", Some(provider.display())));
            assert!(!format!("{words:?}").contains(TOKEN));
        }
    }
}

#[test]
fn the_lists_of_every_account_are_read_and_one_that_cannot_be_read_stops_the_look() {
    let home = TempDir::new("vm-token-lists");
    assert_eq!(lists_in(home.path()).unwrap().len(), 1, "a computer with one account and no list");
    let id = "0123456789abcdef".repeat(2);
    let second = folder_of(home.path(), &id);
    std::fs::create_dir_all(&second).unwrap();
    let ordered = list(vec![server(ProviderId::Hetzner, VmState::Ready, Some("42"))]);
    std::fs::write(second.join(JOURNAL_FILE), serde_json::to_vec(&ordered).unwrap()).unwrap();
    let lists = lists_in(home.path()).unwrap();
    assert_eq!(lists.len(), 2);
    assert_eq!(lists.iter().flat_map(VmJournalFile::providers_in_use).collect::<Vec<_>>(), [ProviderId::Hetzner]);
    std::fs::write(second.join(JOURNAL_FILE), b"not a list").unwrap();
    assert_eq!(lists_in(home.path()).unwrap_err().key, "azworkspace-vm-journal-unreadable");
}
