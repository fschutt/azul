//! The map key that comes out of a recovery kit: this computer takes it, and the table `map_keys` gets its row.
//!
//! *Example:* the office has burnt, with every computer that had the map key. On an empty computer somebody types in the kit from the
//! safe and brings the databases back. The kit gives him the next map key, for which the root key vouches. After [`take`] this computer
//! signs with it. The newest map still has the signature of the lost key, so `azctl map key rotate` comes after it: it shows the map,
//! and signs it again when the person says that it is right.

use azlin_clusterkeys::root::NewMapKey;
use azlin_proto::placement::sign::{key_trust, KeyRow, MapKey};

use super::super::control::Ctl;
use super::super::keychain;
use super::super::out;
use super::super::seen::Seen;
use super::keys::{
    insert_key_row, kept_key_name, key_name, key_rows, map_key_read, remember, trust_from,
};
use super::{clusters, found, look_by};

/// Takes `new` as the map key of `env`. It is in the key store before its row is published, and what was in the key store stays there
/// beside it.
///
/// The newest map of the cluster is taken in first, while the key that has signed it still counts: the word of the root for `new` can end
/// that key. An empty computer has seen no map, and it would take none whose key has ended.
///
/// A run that was cut off is run again with the same key.
///
/// # Errors
/// This computer has the map key of another cluster, or a later one. The database has a later one, or another one with this number.
/// The newest map does not count. Then no key was changed. Or the key store or the database does not answer.
pub async fn take(ctl: &Ctl, env: &str, new: &NewMapKey) -> anyhow::Result<()> {
    let card = new.key.card();
    let before = match map_key_read(env) {
        keychain::Read::Found(key) => Some(key).filter(|key| key.card() != card),
        keychain::Read::Absent => None,
        keychain::Read::Failed(why) => return Err(keychain::not_read("the map key", &why)),
    };
    if let Some(before) = &before {
        may_follow(before, new)?;
    }

    trust_from(ctl, &card.issuer).await?;
    for cluster in clusters(ctl).await? {
        found(
            &cluster,
            look_by(ctl, env, &cluster, Some(card.issuer)).await?,
        )?;
    }

    let rows = key_rows(ctl).await?;
    is_the_newest(ctl, &rows, new)?;

    let keep = |name: &str, key: &MapKey| {
        keychain::put(name, &format!("the map key `{name}`"), &key.entry()).map(|_| ())
    };
    if let Some(before) = &before {
        keep(&kept_key_name(env, before.gen), before)?;
    }
    keep(&kept_key_name(env, card.gen), &new.key)?;
    if !rows.iter().any(|row| row.is_of(&card)) {
        insert_key_row(ctl, &new.row).await?;
    }
    remember(ctl, std::slice::from_ref(&new.row)).await?;
    // the next rotation signs everything with this key, and makes no other one
    ctl.seen
        .change(|seen| seen.rotation_begins(card.gen))
        .await?;
    keep(&key_name(env), &new.key)
}

/// Whether the key of the kit may take the place of `before`, the one of this computer.
fn may_follow(before: &MapKey, new: &NewMapKey) -> anyhow::Result<()> {
    if before.issuer() != new.key.issuer() {
        return Err(refused(format!(
            "this computer has the map key of the cluster {}, and the kit is one of {}: another cluster gets an environment of its own",
            before.issuer().cluster,
            new.key.issuer().cluster
        )));
    }
    if before.gen >= new.key.gen {
        return Err(refused(format!(
            "this computer signs with generation {} of the map key, and the one of the kit is generation {}: the kit is not needed here",
            before.gen, new.key.gen
        )));
    }
    Ok(())
}

/// Whether the root vouches for the key of the kit and for no later one, in `rows` and in what this computer has seen.
fn is_the_newest(ctl: &Ctl, rows: &[KeyRow], new: &NewMapKey) -> anyhow::Result<()> {
    let card = new.key.card();
    let held = ctl.seen.read(Seen::map_keys)?;
    let mut offered = rows.to_vec();
    offered.push(new.row.clone());
    let trust = key_trust(Some(&card.issuer), &held, &offered);
    let counts = trust.rows().iter().any(|row| row.is_of(&card));
    let taken = rows
        .iter()
        .any(|row| row.gen == card.gen && !row.is_of(&card));
    if counts && !taken && trust.newest() == Some(card.gen) {
        return Ok(());
    }
    Err(refused(format!(
        "map_keys has generation {} or a later one already, and it is another key than the one of the kit. If this computer has it, `{}` goes on with it",
        card.gen,
        super::keys::ROTATE
    )))
}

fn refused(why: String) -> anyhow::Error {
    out::err(out::REFUSED, why)
}

#[cfg(test)]
#[path = "restored_tests.rs"]
mod tests;
