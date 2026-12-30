//! How the keys that the map names may change from one map to the next.
//!
//! The map names the identity key of each metadata group, which certifies the keys that sign the credentials of the devices, and the
//! payments keys. Each has a first and a last second in which it is trusted. [`check_keys`] is asked before the operator signs a map. It
//! keeps an honest operator from a slip that locks every device out, for example ending the only key of a group. Against a stolen map key
//! it does not help; the root key does.

use azlin_proto::placement::map::{ClusterMap, GroupKey, PaymentsKey};
use azlin_proto::placement::names::SignerId;
use azlin_proto::placement::sign::PublicKeys;
use azlin_proto::units::Secs;

/// How long a key that is replaced is trusted beside its successor. A credential key lives 30 days and is certified by the identity key,
/// so whatever the older key signed has ended by then.
pub const BESIDE: Secs = Secs::hours(45 * 24);

/// Whose keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    /// The metadata group with this number.
    Group(u16),
    Payments,
}

impl std::fmt::Display for Owner {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Owner::Group(group) => write!(out, "metadata group {group}"),
            Owner::Payments => out.write_str("the payments service"),
        }
    }
}

/// Why keys end in this map.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// A new key takes over in its time.
    Renewal,
    /// Somebody else has the key: it ends at once, and what it signed ends with it.
    Stolen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum BadKeys {
    #[error("{owner}: key {key} is missing in the new map. A key that ended stays in the list, so that nobody brings it back")]
    Dropped { owner: Owner, key: SignerId },
    #[error("{owner}: the first second of key {key} changes")]
    OtherBeginning { owner: Owner, key: SignerId },
    #[error("{owner}: the end of key {key} is taken back or moved to a later second")]
    LivesOn { owner: Owner, key: SignerId },
    #[error("{owner}: key {key} is new and says that it was trusted before the last map")]
    Backdated { owner: Owner, key: SignerId },
    #[error("{owner}: three keys would be trusted at the same time")]
    TooMany { owner: Owner },
    #[error("{owner}: no key would be trusted any more")]
    NoneLeft { owner: Owner },
    #[error("{owner}: key {key} ends before its successor was trusted for 45 days, and what it certified ends with it. When the key was stolen, say so")]
    EndsTooSoon { owner: Owner, key: SignerId },
}

/// A key of either list.
#[derive(Clone, Copy)]
struct Entry<'a> {
    key: &'a PublicKeys,
    from: i64,
    until: Option<i64>,
}

impl Entry<'_> {
    fn trusted_at(&self, second: i64) -> bool {
        self.from <= second && self.until.is_none_or(|until| second < until)
    }

    fn is_new_in(&self, below: &[Entry<'_>]) -> bool {
        !below.iter().any(|was| was.key == self.key)
    }
}

fn keys_of(map: &ClusterMap, owner: Owner) -> Vec<Entry<'_>> {
    match owner {
        Owner::Group(group) => map
            .groups
            .iter()
            .filter(|k| k.group == group)
            .map(
                |GroupKey {
                     key, from, until, ..
                 }| Entry {
                    key,
                    from: *from,
                    until: *until,
                },
            )
            .collect(),
        Owner::Payments => map
            .payments
            .iter()
            .map(|PaymentsKey { key, from, until }| Entry {
                key,
                from: *from,
                until: *until,
            })
            .collect(),
    }
}

/// Whether the keys that `next` names may follow those of `below`.
///
/// # Errors
/// The first thing that is wrong, with the name of the key.
pub fn check_keys(below: &ClusterMap, next: &ClusterMap, reason: Reason) -> Result<(), BadKeys> {
    let mut owners = vec![Owner::Payments];
    for entry in below.groups.iter().chain(&next.groups) {
        let owner = Owner::Group(entry.group);
        if !owners.contains(&owner) {
            owners.push(owner);
        }
    }
    owners.into_iter().try_for_each(|owner| {
        let (was, will) = (keys_of(below, owner), keys_of(next, owner));
        kept(owner, &was, &will)?;
        added(owner, &was, &will, below.created_at)?;
        enough(owner, &was, &will, next.created_at)?;
        match reason {
            Reason::Renewal => in_time(owner, &was, &will),
            Reason::Stolen => Ok(()),
        }
    })
}

/// Every key of before is there, begins when it began, and ends no later than was said.
fn kept(owner: Owner, was: &[Entry<'_>], will: &[Entry<'_>]) -> Result<(), BadKeys> {
    was.iter().try_for_each(|old| {
        let key = old.key.signer_id();
        let Some(now) = will.iter().find(|now| now.key == old.key) else {
            return Err(BadKeys::Dropped { owner, key });
        };
        if now.from != old.from {
            return Err(BadKeys::OtherBeginning { owner, key });
        }
        match (old.until, now.until) {
            (None, _) => Ok(()),
            (Some(said), Some(until)) if until <= said => Ok(()),
            (Some(_), Some(_) | None) => Err(BadKeys::LivesOn { owner, key }),
        }
    })
}

fn added(
    owner: Owner,
    was: &[Entry<'_>],
    will: &[Entry<'_>],
    last_map: i64,
) -> Result<(), BadKeys> {
    let backdated = will
        .iter()
        .find(|now| now.is_new_in(was) && now.from < last_map);
    match backdated {
        Some(now) => Err(BadKeys::Backdated {
            owner,
            key: now.key.signer_id(),
        }),
        None => Ok(()),
    }
}

/// From `now` on there are at no second more than two trusted keys, and whoever had one keeps one that has no end.
fn enough(owner: Owner, was: &[Entry<'_>], will: &[Entry<'_>], now: i64) -> Result<(), BadKeys> {
    // the number of trusted keys only grows where one begins
    let seconds = will.iter().map(|k| k.from.max(now));
    for second in seconds {
        if will.iter().filter(|k| k.trusted_at(second)).count() > 2 {
            return Err(BadKeys::TooMany { owner });
        }
    }
    let had_one = was.iter().any(|k| k.until.is_none());
    if had_one && !will.iter().any(|k| k.until.is_none()) {
        return Err(BadKeys::NoneLeft { owner });
    }
    Ok(())
}

/// A key that this map ends has a successor that was trusted for [`BESIDE`] by then.
fn in_time(owner: Owner, was: &[Entry<'_>], will: &[Entry<'_>]) -> Result<(), BadKeys> {
    will.iter().try_for_each(|ending| {
        let Some(until) = ending.until else {
            return Ok(());
        };
        let said_before = was
            .iter()
            .any(|old| old.key == ending.key && old.until == ending.until);
        let successor = will.iter().any(|k| {
            k.key != ending.key
                && k.until.is_none_or(|end| end > until)
                && k.from.saturating_add(BESIDE.to_i64()) <= until
        });
        if said_before || successor {
            Ok(())
        } else {
            Err(BadKeys::EndsTooSoon {
                owner,
                key: ending.key.signer_id(),
            })
        }
    })
}

#[cfg(test)]
#[path = "identity_test.rs"]
mod tests;
