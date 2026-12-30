//! Every key that the recovery of a workspace holds, and whether its loss can be made good.
//!
//! The copies for the recovery code ([`Sources::names`]) and the line that says that keys are in no backup (`Ws::look_keys`) both read [`HeldKey`]. A new kind of
//! key gets a variant here, or for an entry of the shared keyring in [`AccountKey`]; until each `match` below knows it, the program does not compile.

use std::collections::BTreeSet;

use azproxy::keychain::{CONTROL_ITEM, OWNER_ITEM, OWNER_SERVICE};
use azul_crypto::key_loss::Loss;
use azul_storage::keyring_places::{account_key, AccountKey};
use azworkspace_core::{account::ACCOUNT_KEY_NAME, admin_model::Workspace, secret_stores::StoreEntry, secret_stores_library::KEYRING_SERVICE, signed_doc::SIGNING_KEY_NAME, signing_change::names_before, ssh_keys::KeyRef};

use crate::ws_recovery::SHARED;

/// What a key is for.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HeldKey {
    /// The key of the account: it signs in, and it proves the copies of the others.
    Account,
    /// One of the entries that each account of a computer has for itself.
    OfAccount(AccountKey),
    /// Signs the pages.
    Pages,
    /// Signs the orders to the servers of the websites.
    Control,
    /// Opens a store with the secrets of builds.
    Store,
    /// The access to the database that such a store lies in.
    StoreToken,
    /// An entry whose name says none of these.
    Other,
}

impl HeldKey {
    /// What the entry `name` of the keyring `service` is.
    pub(crate) fn of(service: &str, name: &str) -> HeldKey {
        match (service, name) {
            (SHARED, ACCOUNT_KEY_NAME) => HeldKey::Account,
            (SHARED, name) => account_key(name).map_or(HeldKey::Other, |(key, _)| HeldKey::OfAccount(key)),
            (OWNER_SERVICE, OWNER_ITEM) => HeldKey::Pages,
            (OWNER_SERVICE, CONTROL_ITEM) => HeldKey::Control,
            (KEYRING_SERVICE, name) if name.starts_with(TOKEN) => HeldKey::StoreToken,
            (KEYRING_SERVICE, _) => HeldKey::Store,
            (_, _) => HeldKey::Other,
        }
    }

    /// Whether the person can get it again when this computer is gone.
    pub(crate) const fn loss(self) -> Loss {
        match self {
            // nobody else can let a sole owner in, no server takes what a new key signs, and a link that was sent opens with the old key only
            HeldKey::Account | HeldKey::Pages | HeldKey::Control | HeldKey::Store => Loss::Final,
            HeldKey::OfAccount(AccountKey::Signing | AccountKey::Ssh | AccountKey::PageLink) => Loss::Final,
            // each of these comes from the page of a provider, and the person makes the next one there
            HeldKey::OfAccount(
                AccountKey::MailRelay | AccountKey::ZoneToken | AccountKey::Cloudflare | AccountKey::Registrar | AccountKey::Provider | AccountKey::Servers | AccountKey::Support,
            )
            | HeldKey::StoreToken => Loss::Renewable,
            // what nobody knows is not called replaceable
            HeldKey::Other => Loss::Final,
        }
    }

    /// The kind after this one in the order of [`HeldKey`]. `None`: it is the last.
    const fn after(self) -> Option<HeldKey> {
        Some(match self {
            HeldKey::Account => HeldKey::OfAccount(AccountKey::Signing),
            HeldKey::OfAccount(AccountKey::Signing) => HeldKey::OfAccount(AccountKey::Ssh),
            HeldKey::OfAccount(AccountKey::Ssh) => HeldKey::OfAccount(AccountKey::PageLink),
            HeldKey::OfAccount(AccountKey::PageLink) => HeldKey::OfAccount(AccountKey::MailRelay),
            HeldKey::OfAccount(AccountKey::MailRelay) => HeldKey::OfAccount(AccountKey::ZoneToken),
            HeldKey::OfAccount(AccountKey::ZoneToken) => HeldKey::OfAccount(AccountKey::Cloudflare),
            HeldKey::OfAccount(AccountKey::Cloudflare) => HeldKey::OfAccount(AccountKey::Registrar),
            HeldKey::OfAccount(AccountKey::Registrar) => HeldKey::OfAccount(AccountKey::Provider),
            HeldKey::OfAccount(AccountKey::Provider) => HeldKey::OfAccount(AccountKey::Servers),
            HeldKey::OfAccount(AccountKey::Servers) => HeldKey::OfAccount(AccountKey::Support),
            HeldKey::OfAccount(AccountKey::Support) => HeldKey::Pages,
            HeldKey::Pages => HeldKey::Control,
            HeldKey::Control => HeldKey::Store,
            HeldKey::Store => HeldKey::StoreToken,
            HeldKey::StoreToken => HeldKey::Other,
            HeldKey::Other => return None,
        })
    }

    /// Every kind.
    pub(crate) fn all() -> impl Iterator<Item = HeldKey> {
        std::iter::successors(Some(HeldKey::Account), |key| key.after())
    }

    /// The entries of this kind in the keyrings, as `from` names them: the service and the name of each.
    fn entries(self, from: &Sources<'_>) -> Vec<(String, String)> {
        let workspace = from.workspace;
        let entries_of = |service: &str, names: Vec<String>| -> Vec<(String, String)> { names.into_iter().map(|name| (service.to_string(), name)).collect() };
        let shared = |names| entries_of(SHARED, names);
        let builds = |names| entries_of(KEYRING_SERVICE, names);
        match self {
            HeldKey::Account => shared(vec![ACCOUNT_KEY_NAME.to_string()]),
            HeldKey::OfAccount(AccountKey::Signing) => shared(std::iter::once(SIGNING_KEY_NAME.to_string()).chain(names_before()).collect()),
            HeldKey::OfAccount(AccountKey::Ssh) => {
                let logins = workspace.servers.iter().flat_map(|server| server.key.iter().chain(&server.classical_key)).filter_map(KeyRef::store_name);
                let moved = workspace.ssh.moved.iter().filter_map(|moved| moved.key.store_name());
                let kept = workspace.ssh.kept.iter().filter_map(|kept| kept.key.store_name());
                shared(logins.chain(moved).chain(kept).chain(from.logins.iter().cloned()).collect())
            }
            HeldKey::OfAccount(AccountKey::PageLink) => shared(workspace.pages.list.iter().map(|page| azworkspace_core::page_link::share_store_name(&page.id)).collect()),
            HeldKey::OfAccount(AccountKey::MailRelay) => shared(workspace.domains.iter().map(|domain| azworkspace_core::mail_relay::secret_entry(&domain.name)).collect()),
            HeldKey::OfAccount(AccountKey::ZoneToken) => {
                let hosts = workspace.pages.list.iter().map(|page| page.address.as_str());
                shared(workspace.domains.iter().map(|domain| domain.name.as_str()).chain(hosts).flat_map(crate::ws_zone::token_entries).collect())
            }
            HeldKey::OfAccount(AccountKey::Cloudflare) => shared([crate::ws_move_dns::KEY_ENTRY, azworkspace_core::cloudflare_signin::LOGIN_ENTRY].map(str::to_string).to_vec()),
            HeldKey::OfAccount(AccountKey::Registrar) => shared(vec![crate::ws_buy_jobs::CLOUDFLARE_ENTRY.to_string()]),
            HeldKey::OfAccount(AccountKey::Provider) => shared(azworkspace_core::providers::ALL_PROVIDERS.iter().map(|provider| provider.entry_name()).collect()),
            HeldKey::OfAccount(AccountKey::Servers) => shared(azworkspace_core::vm::model::PROVIDERS.iter().map(|provider| azworkspace_core::vm::token::entry_name(*provider)).collect()),
            HeldKey::OfAccount(AccountKey::Support) => shared(azworkspace_core::vm::unblock::TABLE.iter().map(azworkspace_core::port25_ticket::entry_name).collect()),
            HeldKey::Pages => vec![(OWNER_SERVICE.to_string(), OWNER_ITEM.to_string())],
            HeldKey::Control => vec![(OWNER_SERVICE.to_string(), CONTROL_ITEM.to_string())],
            HeldKey::Store => builds(from.stores.iter().map(|store| store.keyring_id.clone()).collect()),
            HeldKey::StoreToken => builds(from.stores.iter().map(|store| format!("{TOKEN}{}@{}", store.name, store.address)).collect()),
            // an entry that no list names is copied when it is written (`WithCopy`)
            HeldKey::Other => Vec::new(),
        }
    }
}

/// What the entry of the access to a store's database begins with.
const TOKEN: &str = "token:";

/// Where the names of the keys stand.
pub(crate) struct Sources<'a> {
    pub(crate) workspace: &'a Workspace,
    /// The logins that only the lists beside the workspace name (`ws_key_records`).
    pub(crate) logins: BTreeSet<String>,
    /// The stores with the secrets of builds.
    pub(crate) stores: &'a [StoreEntry],
}

impl<'a> Sources<'a> {
    /// The workspace alone: no list of this computer was read.
    pub(crate) fn of(workspace: &'a Workspace) -> Sources<'a> {
        Sources { workspace, logins: BTreeSet::new(), stores: &[] }
    }

    /// Every name under which a key can be in the keyrings, with the service. Many of them are not there.
    pub(crate) fn names(&self) -> Vec<(String, String)> {
        let mut names: Vec<(String, String)> = HeldKey::all().flat_map(|key| key.entries(self)).collect();
        names.sort();
        names.dedup();
        names
    }
}

#[cfg(test)]
#[path = "ws_recovery_keys_test.rs"]
mod ws_recovery_keys_test;
