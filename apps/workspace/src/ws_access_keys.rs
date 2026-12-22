//! The deploy keys as a place of access: who made one may have a copy of it. When that person leaves, or loses a device, somebody decides for
//! each key whether a new one takes its place ([`azworkspace_core::access::plan`]); this file does what was decided.
//!
//! A new key has the same name, rights and end, and one signed list says both: there is no moment with two keys or with none. Its secret half goes
//! to where the old one was, when this workspace put it there. Where that is not known the old key is stopped, and the page of the site says that
//! the CI needs a new one.

use std::{collections::BTreeMap, sync::Arc};

use azworkspace_core::{
    access::{
        model::{Book, Entry, NeededKey, Ref, RefKind, Seen, StoredKey},
        seam::{Off, Take, Taken},
    },
    secret_stores::{ScopeKind, SecretStores},
    secrets_flow::{self, PutInput},
    words::Words,
};
use serde::{Deserialize, Serialize};

use crate::{ws_site_backend::SiteBackend, ws_site_keys::Key};

/// What the work needs to know of the workspace.
#[derive(Clone)]
pub(crate) struct KeyWorld {
    pub(crate) site: Arc<dyn SiteBackend>,
    pub(crate) stores: Arc<dyn SecretStores>,
    /// The people by the ids of their accounts.
    pub(crate) accounts: BTreeMap<String, String>,
    pub(crate) stored: Vec<StoredKey>,
    pub(crate) needed: Vec<NeededKey>,
    /// The account that acts: the new keys are its own.
    pub(crate) by: String,
}

/// What became of a key that was taken away: the window notes it in the workspace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum After {
    Stored(StoredKey),
    Needed(NeededKey),
}

fn off(words: Words) -> Off {
    Off::unreachable(words)
}

/// A server from before deploy keys has none.
fn is_older(words: &Words) -> bool {
    words.args.iter().any(|(_, text)| text.contains("azproxy update"))
}

/// The name of a key and when it was used last: what a person knows it by.
fn label(key: &Key) -> String {
    match &key.last {
        Some(last) => format!("{}, {}", key.name, azul_appkit::l10n::t_args("azworkspace-site-keys-used", &[("date", azul_appkit::l10n::Arg::from(crate::ws_groups::date_words(azworkspace_core::groups::day_of(last.at))))])),
        None => format!("{}, {}", key.name, azul_appkit::l10n::t("azworkspace-site-keys-unused")),
    }
}

pub(crate) fn look(world: &KeyWorld, host: &str, network: &str, now: u64) -> Result<Seen, Off> {
    let seen = match world.site.deploy_keys(network, host) {
        Ok(seen) => seen,
        Err(words) if is_older(&words) => return Ok(Seen::default()),
        Err(words) => return Err(off(words)),
    };
    // a key that has ended opens nothing
    let entries = seen.keys.iter().filter(|key| key.until > now).map(|key| Entry { item: Ref::new(RefKind::DeployKey, key.id.as_str(), label(key)), person: world.accounts.get(&key.by).cloned(), made_at: None }).collect();
    Ok(Seen { entries, ..Seen::default() })
}

/// Puts a new key in the place of `key`; the servers that were not told, and where it is now.
fn replace(world: &KeyWorld, host: &str, network: &str, key: &Key, at: &StoredKey) -> Result<(Vec<String>, Option<StoredKey>), Off> {
    let made = world.site.deploy_key_rotate(network, host, &key.id, &world.by).map_err(off)?;
    let kind = if at.repository.is_empty() { ScopeKind::Org } else { ScopeKind::Repo };
    let input = PutInput { name: at.secret.clone(), kind, target: at.repository.clone(), value: made.key.clone() };
    if secrets_flow::put(world.stores.as_ref(), &at.store, &input).is_ok() {
        return Ok((made.missed, Some(StoredKey { key: made.id, was: key.id.clone(), ..at.clone() })));
    }
    // Nobody has its secret half: it goes as well. When that fails it stands on the list and opens nothing for anybody.
    let missed = world.site.deploy_key_stop(network, host, &made.id).unwrap_or(made.missed);
    Ok((missed, None))
}

/// A key that is on no list any more. When nothing is noted of it, the answer of the try before was lost, or the program ended on the way: then its
/// CI has no key, and nobody was told. A new key of that try, which nobody has, is stopped.
fn lost(world: &KeyWorld, host: &str, network: &str, there: &[Key], item: &Ref) -> Option<(String, String)> {
    if world.stored.iter().any(|one| one.was == item.id) || world.needed.iter().any(|one| one.was == item.id) {
        return None;
    }
    let name = item.label.rsplit_once(", ").map_or(item.label.as_str(), |(name, _)| name).to_string();
    let left = there.iter().find(|key| key.name == name && key.by == world.by && key.last.is_none() && !world.stored.iter().any(|one| one.key == key.id));
    if let Some(key) = left {
        let _ = world.site.deploy_key_stop(network, host, &key.id);
    }
    let (may, until) = left.map_or((String::new(), 0), |key| (key.may.word().to_string(), key.until));
    let after = After::Needed(NeededKey { host: host.to_string(), name, may, until, was: item.id.clone() });
    Some((item.id.clone(), serde_json::to_string(&after).unwrap_or_default()))
}

/// Takes the keys of `take` away. Doing it twice is the same as doing it once: a key that is on no list any more is gone.
pub(crate) fn take(world: &KeyWorld, host: &str, network: &str, take: &Take) -> Result<Taken, Off> {
    let before = world.site.deploy_keys(network, host).map_err(off)?;
    let mut taken = Taken { missed: before.missed.clone(), ..Taken::default() };
    for item in take.items.iter().filter(|item| item.kind == RefKind::DeployKey) {
        taken.gone.push(item.clone());
        let Some(key) = before.keys.iter().find(|key| key.id == item.id) else {
            taken.marks.extend(lost(world, host, network, &before.keys, item));
            continue;
        };
        let known = world.stored.iter().find(|one| one.key == key.id);
        let done = match known {
            Some(at) => replace(world, host, network, key, at),
            None => world.site.deploy_key_stop(network, host, &key.id).map_err(off).map(|missed| (missed, None)),
        };
        // What was done before a fault is noted: the step stays open, and the next try goes on from there.
        let (missed, now_at) = match done {
            Ok(done) => done,
            Err(fault) => {
                taken.gone.pop();
                taken.left.push(item.clone());
                taken.open = Some(fault.why);
                break;
            }
        };
        taken.missed.extend(missed);
        let after = now_at.map_or_else(|| After::Needed(NeededKey { host: host.to_string(), name: key.name.clone(), may: key.may.word().to_string(), until: key.until, was: key.id.clone() }), After::Stored);
        taken.marks.push((key.id.clone(), serde_json::to_string(&after).unwrap_or_default()));
    }
    taken.missed.sort();
    taken.missed.dedup();
    Ok(taken)
}

/// Notes in the workspace what became of a key.
pub(crate) fn note(book: &mut Book, old: &str, mark: &str) {
    match serde_json::from_str(mark) {
        Ok(After::Stored(at)) => book.store_key(at),
        Ok(After::Needed(needed)) => book.need_key(old, needed),
        Err(_) => {}
    }
}

#[cfg(test)]
#[path = "ws_access_keys_test.rs"]
mod ws_access_keys_test;
