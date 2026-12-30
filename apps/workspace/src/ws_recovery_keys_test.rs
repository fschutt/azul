use azul_storage::keyring_places::place_of;
use azworkspace_core::{limits::Limits, secret_stores::StoreKind};

use super::*;

/// The names that go into the recovery and the kinds that the line of the backup reads are one list: each name is found again under the kind that gave it.
#[test]
fn each_name_is_of_the_kind_that_gave_it() {
    let mut workspace = Workspace::default();
    workspace.add_domain("example.org", &Limits::default()).unwrap();
    let store = StoreEntry { name: "team".to_string(), kind: StoreKind::Azlin, address: "/a.db".to_string(), keyring_id: "azlin-store-team".to_string() };
    let from = Sources { workspace: &workspace, logins: BTreeSet::from(["azlin-workspace-ssh-vps1-3f9a".to_string()]), stores: &[store] };
    // no page is in this workspace, and nothing gives a name of the last kind
    let without = [HeldKey::OfAccount(AccountKey::PageLink), HeldKey::Other];
    for kind in HeldKey::all() {
        let entries = kind.entries(&from);
        assert_eq!(entries.is_empty(), without.contains(&kind), "{kind:?}");
        for (service, name) in entries {
            assert_eq!(HeldKey::of(&service, &name), kind, "{name}");
            assert!(service != SHARED || place_of(&name).is_some(), "{name} is in no place of the keyring");
        }
    }
    let page = azworkspace_core::page_link::share_store_name("p1");
    assert_eq!(HeldKey::of(SHARED, &page), HeldKey::OfAccount(AccountKey::PageLink));
}

/// Each kind comes once.
#[test]
fn no_kind_is_there_twice() {
    let kinds: Vec<HeldKey> = HeldKey::all().take(100).collect();
    assert_eq!(kinds.last(), Some(&HeldKey::Other));
    for (at, kind) in kinds.iter().enumerate() {
        assert!(!kinds[..at].contains(kind), "{kind:?}");
    }
}

/// What a person can make anew at a provider is no open point, and a name that nobody knows counts as one.
#[test]
fn what_nobody_knows_is_not_called_replaceable() {
    for name in ["azworkspace.relay.example.org", "azworkspace.cloudflare.oauth", "azworkspace.registrar.cloudflare", "azworkspace/vm-token/hetzner", "azworkspace/ticket-key/ovh"] {
        assert_eq!(HeldKey::of(SHARED, name).loss(), Loss::Renewable, "{name}");
    }
    assert_eq!(HeldKey::of(KEYRING_SERVICE, "token:team@libsql://x").loss(), Loss::Renewable);
    for (service, name) in [(SHARED, "something"), (OWNER_SERVICE, "something"), ("another service", ACCOUNT_KEY_NAME), (KEYRING_SERVICE, "azlin-store-team"), (SHARED, SIGNING_KEY_NAME)] {
        assert_eq!(HeldKey::of(service, name).loss(), Loss::Final, "{service} {name}");
    }
}
