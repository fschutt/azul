//! The rows of `cluster_maps` that are no maps, and `azctl map drop-rows`.
//!
//! Whoever can write into the control database can put a row with a high number above the newest map. No server takes it, because no map key
//! has signed it. But a command that looked only at the newest row would stop there, and nobody could change the map until the row is gone.
//! So the newest map is the newest row that can be one ([`sign::may_be_newest`]), and the rows above it are named together with the
//! command that takes them away.
//!
//! Example: map 12 is published, and somebody writes a row with the number 13 and no signature. `azctl map plan` shows the draft for map 13
//! and says that a row is in its way. `azctl map apply` cannot use the number 13, says so, and `azctl map drop-rows` frees it.
//!
//! A damaged row of a real map looks the same from here. So this computer keeps a copy of every row that it takes away, and it takes away no
//! row of a map that a server holds unless it can publish the good one again.

use std::path::PathBuf;

use azlin_proto::args;
use azlin_proto::placement::rows::{
    below, map_row, maps_sql, FROM_THE_TOP, POLL_BUDGET, POLL_ROWS,
};
use azlin_proto::placement::sign::{self, MapMemory, MapRow, MapTrust, Refusal, MAX_BODY};
use serde_json::json;

use azinit::util::now;

use super::super::config::{confirm, write_private};
use super::super::control::Ctl;
use super::super::out::{self, Action};
use super::super::target::{Target, TargetKind, Targets};
use super::keys::own_trust;
use super::{held, holds, kept_record, records_dir, HeldEpoch, Holder, DEFAULT_CLUSTER};

/// So many rows are read at most for one answer. An operator signs a few maps in a week.
const ROWS_AT_MOST: usize = 256 * POLL_ROWS;

/// So many rows are named to the person, one by one.
const ROWS_SHOWN: usize = 5;

/// The rows of a cluster, from the newest one down.
#[derive(Debug)]
pub struct Listed {
    /// The newest first.
    pub rows: Vec<MapRow>,
    /// What is wrong with the rows above the newest one that can be a map. With all of them, when none can.
    pub above: Vec<Refusal>,
}

impl Listed {
    /// The newest row that can be a map, and those below it.
    pub fn from_newest(&self) -> &[MapRow] {
        self.rows.get(self.above.len()..).unwrap_or_default()
    }

    /// The rows above the newest map, each with what is wrong with it.
    pub fn no_maps(&self) -> impl Iterator<Item = (&MapRow, &Refusal)> {
        self.rows.iter().zip(&self.above)
    }

    /// `number 14: the row is not signed; number 13: ...`, the first few of them.
    fn why(&self) -> String {
        let mut said: Vec<String> = self
            .no_maps()
            .take(ROWS_SHOWN)
            .map(|(row, why)| format!("number {}: {why}", row.epoch))
            .collect();
        let more = self.above.len().saturating_sub(ROWS_SHOWN);
        if more > 0 {
            said.push(format!("and {more} more"));
        }
        said.join("; ")
    }

    /// What the person hears about the rows above the newest map. None when there is none.
    pub fn warning(&self, cluster: &str) -> Option<String> {
        (!self.above.is_empty()).then(|| {
            format!(
                "the control database has rows above the newest map that are no maps ({}). `{}` takes them away",
                self.why(),
                drop_rows_words(cluster)
            )
        })
    }

    /// The answer when the database has rows of the cluster and none of them can be a map.
    pub fn none_counts(&self, cluster: &str) -> anyhow::Error {
        out::err(
            out::REFUSED,
            format!(
                "the control database has no map of cluster {cluster} that counts ({}). `{}` takes these rows away",
                self.why(),
                drop_rows_words(cluster)
            ),
        )
    }
}

/// `azctl map drop-rows`, with the name of the cluster where it is needed.
pub fn drop_rows_words(cluster: &str) -> String {
    if cluster == DEFAULT_CLUSTER {
        "azctl map drop-rows".to_string()
    } else {
        format!("azctl map drop-rows --cluster {cluster}")
    }
}

/// The page of rows whose highest number is `top`, unchecked, the newest first.
async fn page(ctl: &Ctl, cluster: &str, top: i64) -> anyhow::Result<Vec<MapRow>> {
    let longest = i64::try_from(MAX_BODY)?;
    let args = args![longest, cluster, POLL_BUDGET.to_i64(), top];
    let rows = ctl.client.query(&maps_sql(), args).await?;
    Ok(rows.iter().map(map_row).collect())
}

/// The newest rows of `cluster`, unchecked.
///
/// # Errors
/// The database does not answer.
pub async fn newest(ctl: &Ctl, cluster: &str) -> anyhow::Result<Vec<MapRow>> {
    page(ctl, cluster, FROM_THE_TOP).await
}

/// The row with the number `epoch`, unchecked. None: there is none.
///
/// # Errors
/// The database does not answer.
pub async fn at(ctl: &Ctl, cluster: &str, epoch: u64) -> anyhow::Result<Option<MapRow>> {
    let Ok(top) = i64::try_from(epoch) else {
        return Ok(None);
    };
    let rows = page(ctl, cluster, top).await?;
    Ok(rows.into_iter().find(|row| row.epoch == epoch))
}

/// Goes down from the page `newest` until `count` rows can be a map, or until there is none left. `may_be` says why a row cannot.
///
/// # Errors
/// The database does not answer.
pub async fn down(
    ctl: &Ctl,
    cluster: &str,
    newest: Vec<MapRow>,
    count: usize,
    may_be: impl Fn(&MapRow) -> Result<(), Refusal>,
) -> anyhow::Result<Listed> {
    let mut listed = Listed {
        rows: Vec::new(),
        above: Vec::new(),
    };
    let mut maps = 0;
    let mut read = newest;
    loop {
        let next = below(&read);
        for row in read {
            match may_be(&row) {
                Ok(()) => maps += 1,
                Err(why) if maps == 0 => listed.above.push(why),
                // below the newest map it is in nobody's way
                Err(_) => {}
            }
            listed.rows.push(row);
        }
        match next {
            Some(top) if maps < count && listed.rows.len() < ROWS_AT_MOST => {
                read = page(ctl, cluster, top).await?;
            }
            Some(_) | None => return Ok(listed),
        }
    }
}

/// Whether the number `epoch` is still to be had for the next map.
///
/// # Errors
/// A row has it, or the database does not answer.
pub async fn number_is_free(ctl: &Ctl, cluster: &str, epoch: u64) -> anyhow::Result<()> {
    match at(ctl, cluster, epoch).await? {
        None => Ok(()),
        Some(_) => Err(out::err(out::REFUSED, taken(cluster, epoch))),
    }
}

/// What the person hears when a row has the number of the map that is to be published.
pub fn taken(cluster: &str, epoch: u64) -> String {
    format!(
        "a row of the control database has the number {epoch} already. Either somebody published a map meanwhile (`azctl map show`), or the row is no map: then `{}` takes it away",
        drop_rows_words(cluster)
    )
}

/// Who holds the map of `row`, when this computer has no good copy to publish again. `held`: the map that this computer remembers.
/// `servers`: what the servers say.
fn needed_by(
    env: &str,
    trust: &MapTrust,
    row: &MapRow,
    held: Option<&MapMemory>,
    servers: &[HeldEpoch],
) -> Option<Holder> {
    let hash = row.hash_of_body();
    let good =
        |kept: &MapRow| kept.hash_of_body() == hash && sign::verify_taken(trust, kept).is_ok();
    if kept_record(env, &row.cluster, row.epoch).is_some_and(|kept| good(&kept)) {
        return None;
    }
    if held.is_some_and(|held| held.epoch == row.epoch && held.hash == hash) {
        return Some(Holder::ThisComputer);
    }
    let same = |server: &&HeldEpoch| server.epoch == row.epoch && server.hash == Some(hash);
    servers.iter().find(same).map(|server| server.by)
}

/// Where this computer keeps a copy of a row that it took away. The name has a part of the row's own hash, so a second bad row with the
/// same number does not take the place of the first.
fn copy_path(env: &str, row: &MapRow, bytes: &[u8]) -> PathBuf {
    let hash = blake3::hash(bytes).to_hex();
    let part: String = hash.chars().take(12).collect();
    records_dir(env).join(format!(
        "{}-{:010}-dropped-{part}.json",
        row.cluster, row.epoch
    ))
}

fn keep_copy(env: &str, row: &MapRow) -> anyhow::Result<()> {
    std::fs::create_dir_all(records_dir(env))?;
    let bytes = serde_json::to_vec(row)?;
    write_private(&copy_path(env, row, &bytes), &bytes)
}

/// `azctl map drop-rows`: takes the rows above the newest map away that are no maps. It never touches a map, also not one of a key that has
/// ended: such a one lies below the newest map, and nothing below it is looked at.
///
/// # Errors
/// There is no such row; a row is the damaged one of a map that a server holds, and this computer has no good copy; or the database does
/// not answer.
pub async fn drop_rows(
    ctl: &Ctl,
    env: &str,
    cluster: &str,
    yes: bool,
    dry_run: bool,
) -> anyhow::Result<Action> {
    let seen = ctl.seen.read(|seen| seen.maps().remove(cluster))?;
    let trust = own_trust(ctl, env).await?;
    let may_be = |row: &MapRow| sign::may_be_newest(&trust, seen.as_ref(), row, now());
    let listed = down(ctl, cluster, newest(ctl, cluster).await?, 1, may_be).await?;

    let rows: Vec<(&MapRow, &Refusal)> = listed.no_maps().collect();
    // every server that is heard, also one that this computer finds in no map: the map that names it may be the damaged one
    let mut servers = held::registered(ctl).await?;
    if let Some(newest) = listed.from_newest().first() {
        let newest = newest.parse();
        servers.extend(newest.iter().flat_map(held::members));
    }
    let servers = held::recently(&held::words(ctl, &servers).await?);
    for (row, _) in &rows {
        if let Some(by) = needed_by(env, &trust, row, seen.as_ref(), &servers) {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "{} the map of number {}, and its row in the control database is damaged. This computer has no good copy of it in {}: run the command on the computer that signed it, which publishes it again with `azctl map apply`",
                    holds(by),
                    row.epoch,
                    records_dir(env).display()
                ),
            ));
        }
    }
    let targets = rows.iter().map(|(row, why)| {
        Target::own(
            TargetKind::Database,
            format!(
                "row {} of cluster {cluster} in cluster_maps: {why}",
                row.epoch
            ),
        )
    });
    let targets = Targets::of(targets).ok_or_else(|| {
        out::err(
            out::REFUSED,
            format!(
                "no row lies above the newest map of cluster {cluster}: there is none to take away"
            ),
        )
    })?;
    let mut a = Action::destructive(
        "map drop-rows",
        dry_run,
        format!("take {} rows away that are no maps", rows.len()),
        targets,
    );
    a.steps = vec![
        format!("keep a copy of each in {}", records_dir(env).display()),
        "delete them from the control database".to_string(),
    ];
    a.warnings.push(
        "azctl writes no such rows. If you cannot say how they came about, somebody else writes into the control database: give it a new token"
            .to_string(),
    );
    let numbers: Vec<u64> = rows.iter().map(|(row, _)| row.epoch).collect();
    a.details = json!({ "cluster": cluster, "rows": numbers });
    if dry_run {
        return Ok(a);
    }
    if !yes {
        say!("{}", listed.why());
    }
    let question = format!("take {} rows away that are no maps?", rows.len());
    if !confirm(&question, yes)? {
        return Err(out::err(out::REFUSED, "cancelled"));
    }
    let mut gone: Vec<u64> = Vec::new();
    for (row, _) in rows {
        keep_copy(env, row)?;
        // only the row that was read: one that took its number since then may be a map
        let sql =
            "delete from cluster_maps where cluster = ? and epoch = ? and hash = ? and sig = ?";
        let args = args![cluster, row.epoch, row.hash.as_str(), row.sig.as_str()];
        if ctl.client.execute(sql, args).await? > 0 {
            gone.push(row.epoch);
        }
    }
    a.finish(json!({ "rows": gone }));
    Ok(a)
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
