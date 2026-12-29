//! What the operator has not read yet.
//!
//! A signature of the map key says that the operator wants what stands above it. Whoever has stolen the key can say so as well.
//! Example: he publishes epoch 8, in which a server of his joins the cluster. The operator notices the theft and replaces the key,
//! and azctl signs the newest map again with the new one. Now the thief's server stands in a map that the good key has signed.
//!
//! So this computer remembers which maps were signed on it ([`Seen::signed_map`]). A step that builds on another map, or that signs
//! it again, says first what that one changes. Two operators profit from it as well: the plan of the one shows what the other one
//! has published.
//!
//! [`Seen::signed_map`]: super::super::seen::Seen::signed_map

use azlin_proto::placement::map::ClusterMap;
use azlin_proto::placement::sign::map_hash;
use serde::{Deserialize, Serialize};

use super::super::control::Ctl;
use super::super::env::Env;
use super::super::seen::SignedMap;
use super::changes::{changes, Change};
use super::{kept_record, same_content};

/// A published map that was not signed on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UnreadMap {
    pub epoch: u64,
    /// The newest epoch that was signed here: `changes` are the ones after it. None: they are the whole map.
    pub after_epoch: Option<u64>,
    pub changes: Vec<Change>,
}

impl UnreadMap {
    /// A heading, and a sentence for each change.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        let what = match self.after_epoch {
            Some(epoch) => format!("since epoch {epoch}, the last one from here, it changes this"),
            None => "this is all that is in it".to_string(),
        };
        let heading = format!(
            "epoch {} was not signed on this computer; {what}:",
            self.epoch
        );
        let changes = self.changes.iter().map(|change| format!("  {change}"));
        std::iter::once(heading).chain(changes).collect()
    }
}

/// What the published `map` says that was not signed on this computer; none when it was signed here, or says the same as the last one
/// that was. The local cluster has one operator and a memory for one run, so there it is always none.
///
/// # Errors
/// What this computer remembers cannot be read.
pub fn unread(ctl: &Ctl, env: &str, map: &ClusterMap) -> anyhow::Result<Option<UnreadMap>> {
    if Env::of(env).is_dev() {
        return Ok(None);
    }
    let last = ctl.seen.read(|seen| seen.own_map(&map.cluster))?;
    if last.as_ref().is_some_and(|last| last.hash == map_hash(map)) {
        return Ok(None);
    }
    let last = last.and_then(|last| kept(env, &map.cluster, &last));
    if last.as_ref().is_some_and(|last| same_content(last, map)) {
        return Ok(None);
    }
    Ok(Some(UnreadMap {
        epoch: map.epoch,
        after_epoch: last.as_ref().map(|last| last.epoch),
        changes: changes(last.as_ref(), map),
    }))
}

/// The map that was signed here, from the copy that was kept of it. None without the copy, or when the copy is of another map: then
/// the person reads all of the published one.
fn kept(env: &str, cluster: &str, signed: &SignedMap) -> Option<ClusterMap> {
    let row = kept_record(env, cluster, signed.epoch)?;
    if row.hash_of_body() != signed.hash {
        return None;
    }
    row.parse().ok()
}
