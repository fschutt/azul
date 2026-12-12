//! The token: its shape, the keyring, the sentences about the permission it needs, and the scan
//! that no file the app writes ever holds a token.

use std::{fs, path::Path};

use azul_storage::{
    keyring::{KeyringError, KeyringStore, MemoryKeyring},
    testing::TempDir,
    transport::Method,
};
use serde_json::json;

use super::token::*;
use crate::{
    limits::Limits,
    registrar::FileJournal,
    ssh_keys,
    stalwart_ssh::Reach,
    stalwart_plan::Secret,
    timing::{CountingPace, Pace},
    vm::{
        api::TOKEN_MAX,
        hetzner::Hetzner,
        model::{ImageWish, ProviderId, API_PROVIDERS, GUIDED_PROVIDERS},
        order::{ConfirmedDelete, Confirmed, DeleteOrder, Deletion, Followed, Order, OrderSettings, Orderer, Placed, VmJournal},
        provider::VmProvider,
        stub_net_test::{empty, path_of, reply, Stub},
    },
};

const TOKEN: &str = "htz-token-that-must-never-be-written-anywhere-0123456789abcdef";

#[test]
fn the_tokens_of_the_four_providers_are_taken_as_they_are_pasted() {
    // the shapes of the real tokens, made here from parts: a token that looks real must not be in the source
    let digitalocean = ["dop", "v1", &"0123456789abcdef".repeat(4)].join("_");
    let linode = "0123456789abcdef".repeat(4);
    for token in [
        "Zq5NfWk3Pj9rLmT0xYvB2cDhE8aSgU4oIdQwR7nHtKyJ1pVeXbCl6AuMfGz3iO5s",
        digitalocean.as_str(),
        "ABCDEFGHIJKLMNOPQRSTUVWXYZ012345678901",
        linode.as_str(),
    ] {
        assert_eq!(token_of(token).unwrap().expose(), token);
        assert_eq!(token_of(&format!("  {token}\r\n")).unwrap().expose(), token, "the spaces and the line end of a paste are dropped");
    }
}

#[test]
fn a_text_that_cannot_be_a_token_is_refused_with_the_longest_allowed_length() {
    let long = "a".repeat(TOKEN_MAX + 1);
    for bad in ["", "   ", "two words", "tab\there", "new\nline", "bell\u{7}", "\u{fc}ber", "token\u{200b}", long.as_str()] {
        let refused = token_of(bad).unwrap_err();
        assert_eq!(refused.key, "azworkspace-vm-token-shape", "{bad:?}");
        assert_eq!(refused.get("max"), Some(TOKEN_MAX.to_string().as_str()));
    }
    assert!(token_of(&"a".repeat(TOKEN_MAX)).is_ok());
}

#[test]
fn a_secret_never_shows_its_text_when_it_is_printed() {
    let secret = token_of(TOKEN).unwrap();
    assert!(!format!("{secret:?}").contains(TOKEN));
}

#[test]
fn each_provider_has_its_own_entry_in_the_keyring() {
    let mut names: Vec<String> = API_PROVIDERS.iter().chain(GUIDED_PROVIDERS.iter()).map(|p| entry_name(*p)).collect();
    assert!(names.iter().all(|n| n.starts_with("azworkspace/vm-token/")));
    names.sort();
    names.dedup();
    assert_eq!(names.len(), API_PROVIDERS.len() + GUIDED_PROVIDERS.len());
}

#[test]
fn a_token_is_kept_read_replaced_and_forgotten_in_the_keyring_only() {
    let keyring = MemoryKeyring::new();
    let vault = TokenVault::new(&keyring);
    assert!(vault.load(ProviderId::Hetzner).unwrap().is_none());
    vault.save(ProviderId::Hetzner, &Secret::new(TOKEN)).unwrap();
    assert_eq!(vault.load(ProviderId::Hetzner).unwrap().unwrap().expose(), TOKEN);
    assert!(vault.load(ProviderId::Vultr).unwrap().is_none(), "another provider has its own entry");
    vault.save(ProviderId::Hetzner, &Secret::new("second-token-0123456789")).unwrap();
    assert_eq!(vault.load(ProviderId::Hetzner).unwrap().unwrap().expose(), "second-token-0123456789");
    // the names of the entries never hold a token
    assert!(keyring.names().iter().all(|n| !n.contains("token-0123456789") && !n.contains(TOKEN)));
    vault.forget(ProviderId::Hetzner).unwrap();
    assert!(vault.load(ProviderId::Hetzner).unwrap().is_none());
    vault.forget(ProviderId::Hetzner).unwrap();
}

#[test]
fn an_empty_entry_is_no_token() {
    let keyring = MemoryKeyring::new();
    keyring.set(&entry_name(ProviderId::Linode), "").unwrap();
    assert!(TokenVault::new(&keyring).load(ProviderId::Linode).unwrap().is_none());
}

struct Broken;

impl KeyringStore for Broken {
    fn get(&self, _key: &str) -> Result<Option<String>, KeyringError> {
        Err(KeyringError::Unavailable)
    }
    fn set(&self, _key: &str, _secret: &str) -> Result<(), KeyringError> {
        Err(KeyringError::Denied)
    }
    fn delete(&self, _key: &str) -> Result<(), KeyringError> {
        Err(KeyringError::Unavailable)
    }
}

#[test]
fn a_keyring_that_does_not_work_is_told_and_the_token_is_not_kept_anywhere_else() {
    let vault = TokenVault::new(&Broken);
    for words in [vault.save(ProviderId::Vultr, &Secret::new(TOKEN)).unwrap_err(), vault.load(ProviderId::Vultr).unwrap_err(), vault.forget(ProviderId::Vultr).unwrap_err()] {
        assert_eq!((words.key.as_str(), words.get("provider")), ("azworkspace-vm-token-keyring", Some("Vultr")));
        assert!(!format!("{words:?}").contains(TOKEN));
    }
}

#[test]
fn every_provider_says_which_permission_the_token_needs() {
    for provider in API_PROVIDERS {
        let words = scope_words(provider);
        assert_eq!(words.key, format!("azworkspace-vm-scope-{}", provider.as_str()));
        assert_eq!(words.get("provider"), Some(provider.display()));
    }
    assert_eq!(scope_words(ProviderId::BuyVm).key, "azworkspace-vm-scope-none");
}

struct Up;

impl Reach for Up {
    fn can_connect(&self, _host: &str, _port: u16) -> bool {
        true
    }
}

/// Every file under `dir`, with its text (lossy).
fn files_under(dir: &Path, out: &mut Vec<(String, String)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files_under(&path, out);
        } else {
            out.push((path.display().to_string(), String::from_utf8_lossy(&fs::read(&path).unwrap()).into_owned()));
        }
    }
}

#[test]
fn no_file_the_app_writes_holds_the_token_through_a_whole_order_and_a_delete() {
    let site = Stub::new(|call| match (call.method, path_of(call).as_str()) {
        (Method::Get, "/v1/pricing") => reply(200, &json!({ "pricing": { "currency": "EUR" } })),
        (Method::Get, "/v1/locations") => reply(200, &json!({ "locations": [{ "id": 1, "name": "fsn1", "city": "Falkenstein", "country": "DE" }] })),
        (Method::Get, "/v1/server_types") => reply(
            200,
            &json!({ "server_types": [{ "name": "cpx12", "cores": 1, "memory": 2.0, "disk": 40, "architecture": "x86", "prices": [{ "location": "fsn1", "price_hourly": { "net": "0.0087" }, "price_monthly": { "net": "5.49" } }], "locations": [{ "name": "fsn1", "available": true }] }], "meta": { "pagination": { "next_page": null } } }),
        ),
        (Method::Post, "/v1/ssh_keys") => reply(201, &json!({ "ssh_key": { "id": 4711 } })),
        (Method::Post, "/v1/servers") => reply(201, &json!({ "server": { "id": 42, "name": "n", "status": "initializing" } })),
        (Method::Get, p) if p.starts_with("/v1/servers/") => {
            let name = "azlin-x";
            reply(200, &json!({ "server": { "id": 42, "name": name, "status": "running", "public_net": { "ipv4": { "ip": "203.0.113.10" }, "ipv6": { "ip": "2a01:4f8:c17:1::/64" } } } }))
        }
        (Method::Post, p) if p.ends_with("/actions/change_dns_ptr") => reply(201, &json!({ "action": {} })),
        (Method::Delete, _) => reply(200, &json!({ "action": {} })),
        _ => empty(404),
    });
    let hetzner = Hetzner::production(&site, Secret::new(TOKEN), Limits::default());
    let dir = TempDir::new("vm-token-scan");
    let store = FileJournal::new(&dir.path().join("vm").join("journal.json"));
    let journal = VmJournal::new(&store);
    let pace = CountingPace::at(1_796_000_000);

    let offers = hetzner.catalog().unwrap();
    let settings = OrderSettings::default();
    let order = Order::from_offer(&offers[0], ImageWish::Debian12, &settings).unwrap();
    let confirmed = Confirmed::press(&order, &order.shown()).unwrap();
    let orderer = Orderer::new(&hetzner, settings);
    let key = ssh_keys::generate("azlin-test").unwrap().public_line;
    let Placed::Accepted(seq) = orderer.place(confirmed, &key, &journal, pace.now()) else { panic!("not accepted") };
    let Followed::Ready { receipt, ssh_up } = orderer.follow(seq, &journal, &pace, &Up, Some("mail.example.org")) else { panic!("not ready") };
    assert!(ssh_up);
    let intent = journal.intent(seq).unwrap();
    let delete_order = DeleteOrder::from_intent(&intent).unwrap();
    let confirmed_delete: ConfirmedDelete = ConfirmedDelete::press(&delete_order, &delete_order.shown()).unwrap();
    assert_eq!(orderer.delete(confirmed_delete, &journal), Deletion::Deleted);

    // what the app wrote: the journal and nothing else, and no token in it
    let mut files = Vec::new();
    files_under(dir.path(), &mut files);
    assert_eq!(files.len(), 1, "one journal file and no leftover: {:?}", files.iter().map(|(p, _)| p).collect::<Vec<_>>());
    for (path, text) in &files {
        assert!(!text.contains(TOKEN), "the token is in {path}");
    }
    // nor in what the app shows
    let shown_text = format!("{receipt:?} {intent:?} {:?} {:?}", orderer, journal.read().unwrap());
    assert!(!shown_text.contains(TOKEN));
    // the token went out in the header of every call, and nowhere else
    for call in site.calls() {
        assert!(!call.url.contains(TOKEN) && !String::from_utf8_lossy(&call.body).contains(TOKEN));
    }
}
