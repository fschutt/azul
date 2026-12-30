//! The two keys of others that the map names, and without which nobody signs in: the identity key of the metadata group and the payments
//! key.
//!
//! ```text
//! azctl map group-key set                       the key that the first server has made
//! azctl map payments-key set --file bills.pub   the key of the service that signs what somebody has paid for
//! azctl map payments-key set                    the key of this computer, for a storage of one's own
//! ```
//!
//! **Where the first one comes from.** The identity key certifies the keys that sign the credentials of the devices, so whoever puts his own
//! key there signs in as everybody. A server makes it, and says its public half in its signed word ([`Word`]). The key that this
//! signature is checked with stands in the row of the server that the operator signed when he took the machine in. So the control database
//! only carries the word. What stands in a column beside it counts for nothing.
//!
//! Both words change the draft. The operator compares the code of the key, and `azctl map apply` signs.
//!
//! [`Word`]: azlin_proto::server_word::Word

use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};

use azlin_clusterkeys::identity::BESIDE;
use azlin_proto::placement::address::fingerprint;
use azlin_proto::placement::map::{ClusterMap, GroupKey, PaymentsKey, ServerId};
use azlin_proto::placement::sign::PublicKeys;
use azlin_proto::server_word::{self, NoWord};
use azlin_proto::units::Secs;
use serde::Serialize;

use super::super::control::Ctl;
use super::super::words::Said;
use super::super::{out, payments_key};
use super::end_key::EndedKey;
use super::{draft, now, save_draft, DEFAULT_CLUSTER};

/// The number of the first metadata group.
const FIRST_GROUP: u16 = 0;
/// A server reports every few seconds. One that has been quiet for longer may have been set up again, with another key.
const FRESH: Secs = Secs::mins(10);
/// The most bytes that are read of a file with a public key: it is a line of 3,500 characters.
const MOST_OF_A_FILE: u64 = 8 * 1024;

/// `azctl map group-key`.
#[derive(clap::Subcommand, Debug, Clone)]
pub enum GroupKeyCmd {
    /// Name the key that the first server made for the metadata group. It certifies the keys that sign in every device.
    Set {
        /// The server whose key counts (default: the first one that has made one).
        #[arg(long)]
        server: Option<ServerId>,
        #[arg(long, default_value = DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// End a key of the group that somebody else may have: the identity key, or one that it certified.
    Revoke {
        #[command(flatten)]
        ended: EndedKey,
    },
}

/// `azctl map payments-key`.
#[derive(clap::Subcommand, Debug, Clone)]
pub enum PaymentsKeyCmd {
    /// Name the key that signs what somebody has paid for. The one before it stays good for 45 days.
    Set {
        /// The public key of a payments service: base64, on one line (default: the key of this computer).
        #[arg(long)]
        file: Option<PathBuf>,
        #[arg(long, default_value = DEFAULT_CLUSTER)]
        cluster: String,
    },
    /// End a payments key that somebody else may have.
    Revoke {
        #[command(flatten)]
        ended: EndedKey,
    },
}

/// The key that a server has made for the metadata group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundKey {
    pub server: ServerId,
    pub name: String,
    pub key: PublicKeys,
}

/// Why a server gives no key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoGroupKey {
    NoWord(NoWord),
    Quiet,
    DidNotSay,
    NotMade,
    NotAKey,
}

impl fmt::Display for NoGroupKey {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoGroupKey::NoWord(why) => why.fmt(out),
            NoGroupKey::Quiet => write!(
                out,
                "its last report is older than {} minutes",
                FRESH.get() / 60
            ),
            NoGroupKey::DidNotSay => out.write_str("its release does not say which key it made"),
            NoGroupKey::NotMade => out.write_str("it has made none"),
            NoGroupKey::NotAKey => out.write_str("what it names is no key"),
        }
    }
}

impl std::error::Error for NoGroupKey {}

/// Whether a key came into the draft.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Named {
    New,
    /// The map names this key already.
    Before,
}

/// What `azctl map group-key set` and `azctl map payments-key set` say.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NamedKey {
    /// Whose key it is.
    pub of: String,
    /// The code of the key, to compare.
    pub code: String,
    pub named: Named,
    pub draft_epoch: u64,
}

impl fmt::Display for NamedKey {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let NamedKey {
            of,
            code,
            named,
            draft_epoch,
        } = self;
        match named {
            Named::New => writeln!(
                out,
                "{of}: {code}\nCompare the code with the one that its owner shows. The draft of epoch {draft_epoch} names the key; `azctl map apply` signs it."
            ),
            Named::Before => writeln!(out, "{of}: {code}\nThe map names this key already."),
        }
    }
}

/// The key that `said` names, when the word is the server's own and not an old one.
///
/// # Errors
/// Why it gives none.
pub fn key_of(said: &Said) -> Result<PublicKeys, NoGroupKey> {
    let word = said.word.as_ref();
    let word = word.map_err(|why| NoGroupKey::NoWord(why.clone()))?;
    if !word.within(FRESH) {
        return Err(NoGroupKey::Quiet);
    }
    match &word.facts().group_key {
        server_word::GroupKey::DidNotSay => Err(NoGroupKey::DidNotSay),
        server_word::GroupKey::NotMade => Err(NoGroupKey::NotMade),
        server_word::GroupKey::Made { public } => {
            let bytes = azlin_proto::hex_decode(public).ok_or(NoGroupKey::NotAKey)?;
            PublicKeys::from_signer(&bytes).map_err(|_| NoGroupKey::NotAKey)
        }
    }
}

/// The key that a server of `map` has made for the metadata group: of the server `only`, or else of the one with the lowest number that
/// has made one. As long as the group has no key, each server that votes may have made one, and the group takes the one that the map
/// names.
///
/// # Errors
/// The servers could not be read, or none of them gives a key; then it says why for each.
pub async fn first_group_key(
    ctl: &Ctl,
    map: &ClusterMap,
    only: Option<ServerId>,
) -> anyhow::Result<FoundKey> {
    let asked: Vec<ServerId> = map
        .members()
        .map(|s| s.id)
        .filter(|id| only.is_none_or(|only| only == *id))
        .collect();
    let mut nodes = ctl.nodes(None).await?;
    nodes.retain(|node| asked.iter().any(|id| i64::from(*id) == node.id));
    nodes.sort_by_key(|node| node.id);
    let mut none = vec!["no server names a key for the metadata group".to_string()];
    for said in ctl.words_of(nodes).await? {
        let (name, id) = (&said.node.name, said.node.id);
        let server = asked.iter().find(|server| i64::from(**server) == id);
        match (key_of(&said), server) {
            (Ok(key), Some(server)) => {
                return Ok(FoundKey {
                    server: *server,
                    name: name.clone(),
                    key,
                })
            }
            (Err(why), _) => none.push(format!("server {name} ({id}): {why}")),
            (Ok(_), None) => {}
        }
    }
    Err(out::err(out::REFUSED, none.join("\n")))
}

/// Puts `key` into the draft as the first identity key of the metadata group.
///
/// # Errors
/// The group has another key already. That one is replaced by the group itself, and not by this word.
pub fn name_group_key(map: &mut ClusterMap, key: &PublicKeys, now: i64) -> anyhow::Result<Named> {
    let mut held = map.groups.iter().filter(|k| k.group == FIRST_GROUP);
    if let Some(first) = held.next() {
        return if std::iter::once(first).chain(held).any(|k| k.key == *key) {
            Ok(Named::Before)
        } else {
            let code = fingerprint(&first.key.signer_id());
            Err(out::err(
                out::REFUSED,
                format!("the map names another key for the metadata group ({code}): this word is for the first one"),
            ))
        };
    }
    map.groups.push(GroupKey {
        group: FIRST_GROUP,
        key: key.clone(),
        from: not_before(map, now),
        until: None,
    });
    Ok(Named::New)
}

/// Puts `key` into the draft as a payments key, from now on. The one before it stays good for 45 days, so everything that it has signed
/// can be signed again in its time.
///
/// # Errors
/// The key was good once and has ended.
pub fn name_payments_key(
    map: &mut ClusterMap,
    key: &PublicKeys,
    now: i64,
) -> anyhow::Result<Named> {
    if let Some(held) = map.payments.iter().find(|k| k.key == *key) {
        return match held.until {
            None => Ok(Named::Before),
            Some(_) => Err(out::err(
                out::REFUSED,
                "this payments key was replaced. A new one takes its place, and never the same one again",
            )),
        };
    }
    let from = not_before(map, now);
    for before in map.payments.iter_mut().filter(|k| k.until.is_none()) {
        before.until = Some(from.saturating_add(BESIDE.to_i64()));
    }
    map.payments.push(PaymentsKey {
        key: key.clone(),
        from,
        until: None,
    });
    Ok(Named::New)
}

/// The first second of a key that `map` is the first to name. The computer that signed the last map may be some minutes ahead of this one,
/// and a new key that is older than that map is refused ([`check_keys`]).
///
/// [`check_keys`]: azlin_clusterkeys::identity::check_keys
fn not_before(map: &ClusterMap, now: i64) -> i64 {
    now.max(map.created_at)
}

/// `azctl map group-key set`: the key of the first server comes into the draft.
///
/// # Errors
/// As [`first_group_key`] and [`name_group_key`].
pub async fn group_key(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
    only: Option<ServerId>,
) -> anyhow::Result<NamedKey> {
    let (mut draft, _) = draft(ctl, env, cluster).await?;
    let found = first_group_key(ctl, &draft.map, only).await?;
    let named = name_group_key(&mut draft.map, &found.key, now())?;
    save_draft(env, &draft)?;
    Ok(NamedKey {
        of: format!(
            "the key that server {} ({}) made for the metadata group",
            found.name, found.server
        ),
        code: fingerprint(&found.key.signer_id()),
        named,
        draft_epoch: draft.map.epoch,
    })
}

/// `azctl map payments-key set`: the public key in `file` comes into the draft. Without a file it is the one of this computer.
///
/// *Example:* somebody runs a storage for her family, and no payments service. Her own computer signs who may store how much.
///
/// # Errors
/// The file does not read, or there is no key in it. Or the key store of this computer does not answer. Or as [`name_payments_key`].
pub async fn payments_key(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
    file: Option<&Path>,
) -> anyhow::Result<NamedKey> {
    let key = match file {
        Some(file) => read_key(file)?,
        None => payments_key::own_or_new(env)?,
    };
    let (mut draft, _) = draft(ctl, env, cluster).await?;
    let named = name_payments_key(&mut draft.map, &key, now())?;
    save_draft(env, &draft)?;
    Ok(NamedKey {
        of: "the payments key".to_string(),
        code: fingerprint(&key.signer_id()),
        named,
        draft_epoch: draft.map.epoch,
    })
}

/// The public key in `file`: base64, on one line.
fn read_key(file: &Path) -> anyhow::Result<PublicKeys> {
    let not_read = |why: String| out::err(out::REFUSED, format!("{}: {why}", file.display()));
    let mut text = String::new();
    std::fs::File::open(file)
        .and_then(|open| open.take(MOST_OF_A_FILE).read_to_string(&mut text))
        .map_err(|e| not_read(e.to_string()))?;
    PublicKeys::parse(text.trim()).map_err(|_| not_read("there is no public key in it".to_string()))
}

#[cfg(test)]
#[path = "trusted_tests.rs"]
mod tests;
