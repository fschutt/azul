//! The rows of the control database that azctl acts on, and the one place that reads them.
//!
//! Whoever takes over a single storage server can write into this database. Example: he adds a row
//! to `nodes` with the address and the key of his own computer. If azctl took that row for one of
//! our servers, it would seal a token of the database to his key, or cancel the server whose
//! address he wrote there.
//!
//! So a row says what to do only while it carries a signature of the token master, whose secret half
//! lies in the operator's keychain. [`Signed`] is a row whose signature was checked. This module
//! alone can make one, and whatever seals, signs, sends a token, erases, cancels or opens a firewall
//! takes a `Signed<Node>` or a `Signed<Block>`: with a row nobody checked, that code does not
//! compile.
//!
//! Which keys count is asked of the keychain ([`Ctl::pins`]), never of the database: an emptied
//! table `master_generations` changes nothing about which rows count. Which rows are old is asked of
//! this computer's memory ([`super::seen`]): the row of a server that was replaced stays out when
//! somebody puts it back.
//!
//! `signed_tests.rs` holds the gate: a statement elsewhere in azctl that reads these tables fails
//! there with its file and its line.

use azlin_proto::args;
use azlin_proto::backup::Export;
use azlin_proto::control::rows::{row_block, row_node, row_sig};
use azlin_proto::control::{Block, Node};
use azlin_proto::hrana::{Row, StmtKind, Value};
use azlin_proto::master::Pin;
use azlin_proto::rowsig;
use azlin_proto::scrub::visible;

use super::config::secret_name;
use super::control::Ctl;
use super::keychain::{self, Read};
use super::out;
use super::seen::Seen;

/// A row of the control database that carries a signature of this keychain's token master, or of the
/// next one of a rotation that was cut off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed<T> {
    row: T,
    /// The version its signature covers; 0 for a cluster, whose row has none.
    version: i64,
}

impl<T> std::ops::Deref for Signed<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.row
    }
}

/// For the functions of `azlin_proto` that only read rows, whoever checked them.
impl<T> std::borrow::Borrow<T> for Signed<T> {
    fn borrow(&self) -> &T {
        &self.row
    }
}

impl<T: serde::Serialize> serde::Serialize for Signed<T> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.row.serialize(s)
    }
}

#[cfg(test)]
impl<T> Signed<T> {
    /// `row` as if its signature had been checked, for a test that has no database.
    pub(crate) fn for_test(row: T) -> Signed<T> {
        Signed { row, version: 0 }
    }
}

/// Why a row is none of ours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotOurs {
    /// No signature, or one that no key of this keychain made.
    Signature,
    /// It is called something no server or cluster is called.
    Name,
    /// Its public address is no plain address (`0.0.0.0/0` would open a firewall to everybody).
    Address,
    /// Its server was removed: somebody put the row back.
    Removed,
    /// This computer saw a newer version of it: somebody put the older one back.
    Older,
}

impl std::fmt::Display for NotOurs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            NotOurs::Signature => "carries no signature of this keychain's token master",
            NotOurs::Name => {
                "has a name that no server or cluster has (small letters, digits and -, up to 63)"
            }
            NotOurs::Address => "has a public address that is no plain IP address",
            NotOurs::Removed => "is the row of a server that was removed, put back",
            NotOurs::Older => "is older than the one this computer saw before, put back",
        })
    }
}

/// A row that azctl leaves out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stranger {
    pub id: i64,
    /// The name it gives itself, as text that is safe to show.
    pub name: String,
    /// The version the row gives itself.
    pub version: i64,
    pub why: NotOurs,
}

/// What a read found: our rows, and the others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found<T> {
    pub ours: Vec<Signed<T>>,
    pub strangers: Vec<Stranger>,
}

impl<T: Kept> Found<T> {
    /// The numbers of all its rows, whoever wrote them.
    fn numbers(&self) -> Vec<i64> {
        let ours = self.ours.iter().map(|row| row.id());
        ours.chain(self.strangers.iter().map(|s| s.id)).collect()
    }
}

/// Which table a row is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Of {
    Server,
    Cluster,
}

/// A row that is not as azctl left it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Odd {
    /// It is there and none of ours.
    Stranger(Of, Stranger),
    /// The row with this number is gone.
    Gone(Of, i64),
}

/// What the name of a server or of a cluster looks like: `n1`, `block-eu-2`. The names stand in
/// entries of the keychain, in host names and in arguments of programs, so nothing else is one.
///
/// # Errors
/// `name` is not made of 1 to 63 small letters, digits and `-`, or starts with `-`.
pub fn plain_name(name: &str) -> Result<(), String> {
    let good = (1..=63).contains(&name.len())
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if good {
        Ok(())
    } else {
        Err(format!(
            "{:?} is no name for a server or a cluster: 1 to 63 small letters, digits and -, and it does not start with -",
            visible(name)
        ))
    }
}

/// A table whose rows are signed.
trait Kept: Sized {
    const TABLE: &'static str;
    /// What one row stands for, in a message.
    const WHAT: &'static str;
    fn of(r: Row<'_>) -> Self;
    fn id(&self) -> i64;
    fn name(&self) -> &str;
    fn signed_by(&self, pins: &[Pin], r: Row<'_>) -> bool;
    /// Whether the public addresses it names are plain ones.
    fn plain_addresses(&self) -> bool;
}

impl Kept for Node {
    const TABLE: &'static str = "nodes";
    const WHAT: &'static str = "server";

    fn of(r: Row<'_>) -> Node {
        row_node(r)
    }
    fn id(&self) -> i64 {
        self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn signed_by(&self, pins: &[Pin], r: Row<'_>) -> bool {
        rowsig::node_signed_by_pins(pins, self, &row_sig(r))
    }
    fn plain_addresses(&self) -> bool {
        let is = |a: &Option<String>, plain: fn(&str) -> bool| a.as_deref().is_none_or(plain);
        is(&self.ipv4, |a| a.parse::<std::net::Ipv4Addr>().is_ok())
            && is(&self.ipv6, |a| a.parse::<std::net::Ipv6Addr>().is_ok())
    }
}

impl Kept for Block {
    const TABLE: &'static str = "blocks";
    const WHAT: &'static str = "cluster";

    fn of(r: Row<'_>) -> Block {
        row_block(r)
    }
    fn id(&self) -> i64 {
        self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn signed_by(&self, pins: &[Pin], r: Row<'_>) -> bool {
        rowsig::block_signed_by_pins(pins, self, &row_sig(r))
    }
    fn plain_addresses(&self) -> bool {
        true
    }
}

/// The one check: the row `r`, when one of `pins` signed it and what it says is plain.
fn check<T: Kept>(pins: &[Pin], r: Row<'_>) -> Result<Signed<T>, Stranger> {
    let row = T::of(r);
    let why = if !row.signed_by(pins, r) {
        NotOurs::Signature
    } else if plain_name(row.name()).is_err() {
        NotOurs::Name
    } else if !row.plain_addresses() {
        NotOurs::Address
    } else {
        return Ok(Signed {
            row,
            version: row_sig(r).version,
        });
    };
    Err(stranger(&row, row_sig(r).version, why))
}

/// How many rows the table `T` has in `backup`.
fn rows_in<T: Kept>(backup: &Export) -> usize {
    let table = backup.tables.iter().find(|t| t.name == T::TABLE);
    table.map_or(0, |t| t.rows.len())
}

/// The rows of the table `T` in `backup` that pass the check. A row with a value that does not read
/// is none of ours.
fn ours_in<T: Kept>(pins: &[Pin], backup: &Export) -> Vec<Signed<T>> {
    let tables = backup.tables.iter().filter(|t| t.name == T::TABLE);
    let rows = tables.flat_map(|t| t.rows.iter().map(move |row| (&t.cols, row)));
    rows.filter_map(|(cols, row)| {
        let values: Vec<Value> = row
            .iter()
            .map(Value::try_from_json)
            .collect::<Option<_>>()?;
        let values = &values;
        check(pins, Row { cols, values }).ok()
    })
    .collect()
}

/// What the token master of this computer says about the servers and clusters of a backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SignedBy {
    /// It signed them. Also the answer for a backup that has none, and for one of another
    /// environment: those rows never count here, and a restore of it is meant for the other data.
    ThisMaster,
    /// It signed none of them.
    AnotherMaster(NoneOfOurs),
}

/// The servers and clusters of a backup of which this computer's token master signed none. Its text
/// is what a person reads before he restores the backup without the token master that did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NoneOfOurs {
    /// What there is and how many, as in "servers (2)".
    what: Vec<String>,
    /// The entry of the token master in the keychain.
    entry: String,
}

impl std::fmt::Display for NoneOfOurs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the token master in this computer's keychain signed none of the {} in the backup, so azctl leaves them all out after the restore. The computer that set this environment up has the right one as `{}` in its keychain: copy it from there first. Go on without it only when it is lost, or when the backup is older than the last two rotations of the token master",
            self.what.join(" and "),
            self.entry
        )
    }
}

/// The servers in `backup` whose rows carry the signature of this computer's token master for the
/// environment of the backup. None when it has no token master.
///
/// # Errors
/// The keychain could not be read.
pub(super) fn servers_of(backup: &Export) -> anyhow::Result<Vec<Signed<Node>>> {
    Ok(ours_in(&pins_of(&backup.env)?, backup))
}

fn stranger<T: Kept>(row: &T, version: i64, why: NotOurs) -> Stranger {
    Stranger {
        id: row.id(),
        version,
        name: visible(row.name()).chars().take(63).collect(),
        why,
    }
}

/// The public halves of the keys whose signature makes a row of `env` ours: the generations of the
/// token master in the keychain, and the next one of a rotation that was cut off. Read without
/// unlocking a key.
///
/// # Errors
/// The keychain could not be read, or what it holds is no token master: who signs our rows is not
/// known then, and no row is taken.
fn pins_of(env: &str) -> anyhow::Result<Vec<Pin>> {
    let mut pins = Vec::new();
    for name in ["token-master", "token-master-next"] {
        let anchors = keychain::public_checked(&secret_name(env, name))
            .map_err(|why| keychain::not_read("the token master", &why))?;
        for anchor in anchors.iter().flat_map(|list| list.split(',')) {
            pins.push(
                Pin::parse_anchor(anchor)
                    .map_err(|why| keychain::not_read("the token master", &why))?,
            );
        }
    }
    Ok(pins)
}

impl Ctl {
    /// The keys whose signature makes a row of this environment ours.
    ///
    /// # Errors
    /// As [`pins_of`].
    pub fn pins(&self) -> anyhow::Result<Vec<Pin>> {
        pins_of(&self.env)
    }

    /// [`Ctl::pins`] for a table that has rows: at least one key is there to check them with.
    fn pins_for<T: Kept>(&self) -> anyhow::Result<Vec<Pin>> {
        let pins = self.pins()?;
        if pins.is_empty() {
            return Err(out::err(
                out::NOT_CONFIGURED,
                format!(
                    "the table `{}` has rows, and this computer's keychain holds no token master for {} to check their signatures with: copy `{}` from the keychain of the computer that set this environment up",
                    T::TABLE,
                    self.env,
                    secret_name(&self.env, "token-master")
                ),
            ));
        }
        Ok(pins)
    }

    /// The rows of one statement, each checked.
    async fn found<T: Kept>(&self, sql: &str, args: Vec<Value>) -> anyhow::Result<Found<T>> {
        let rows = self.client.query(sql, args).await?;
        let mut found = Found {
            ours: Vec::new(),
            strangers: Vec::new(),
        };
        if rows.iter().next().is_none() {
            return Ok(found);
        }
        let pins = self.pins_for::<T>()?;
        for r in rows.iter() {
            match check(&pins, r) {
                Ok(row) => found.ours.push(row),
                Err(stranger) => found.strangers.push(stranger),
            }
        }
        Ok(found)
    }

    /// The clusters of one statement: each row checked, and kept in this computer's memory.
    async fn clusters(&self, sql: &str, args: Vec<Value>) -> anyhow::Result<Found<Block>> {
        let found = self.found::<Block>(sql, args).await?;
        if !found.ours.is_empty() {
            self.seen
                .change(|seen| found.ours.iter().for_each(|b| seen.cluster(b.id)))
                .await?;
        }
        Ok(found)
    }

    /// The servers of one statement: each row checked, and asked of this computer's memory.
    async fn servers(&self, sql: &str, args: Vec<Value>) -> anyhow::Result<Found<Node>> {
        let Found {
            ours,
            mut strangers,
        } = self.found::<Node>(sql, args).await?;
        if ours.is_empty() {
            return Ok(Found { ours, strangers });
        }
        let removed = self.removed_servers().await?;
        let verdicts = self
            .seen
            .change(|seen| {
                removed.iter().for_each(|id| seen.remove(*id));
                ours.iter()
                    .map(|n| seen.row(n.id, n.version))
                    .collect::<Vec<_>>()
            })
            .await?;
        let mut count = Vec::with_capacity(ours.len());
        for (node, verdict) in ours.into_iter().zip(verdicts) {
            match verdict {
                Ok(()) => count.push(node),
                Err(why) => strangers.push(stranger(&node.row, node.version, why)),
            }
        }
        Ok(Found {
            ours: count,
            strangers,
        })
    }

    /// The numbers of the servers that a signed word in the database calls removed.
    async fn removed_servers(&self) -> anyhow::Result<Vec<i64>> {
        let words = self
            .client
            .query(
                "select key, value, version, sig from node_config where substr(key, 1, ?) = ?",
                args![rowsig::NODE_REMOVED.len() as i64, rowsig::NODE_REMOVED],
            )
            .await?;
        if words.iter().next().is_none() {
            return Ok(Vec::new());
        }
        let pins = self.pins()?;
        Ok(words
            .iter()
            .filter_map(|r| {
                rowsig::removed_by_pins(&pins, &r.str("key"), &r.str("value"), &row_sig(r))
            })
            .collect())
    }

    /// The value of the setting `key`, by which a command deletes something. `None` when there is no such
    /// setting.
    ///
    /// # Errors
    /// The setting is there without a signature of ours. The command stops, because "there is no such
    /// setting" would be the wrong answer too.
    pub(super) async fn signed_setting(&self, key: &str) -> anyhow::Result<Option<String>> {
        let rows = self
            .client
            .query(
                "select value, version, sig from node_config where key = ?",
                args![key],
            )
            .await?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let value = row.str("value");
        if rowsig::config_signed_by_pins(&self.pins()?, key, &value, &row_sig(row)) {
            return Ok(Some(value));
        }
        Err(out::err(
            out::REFUSED,
            format!(
                "the setting {} carries no signature of ours: somebody else wrote or changed it, and azctl deletes nothing because of it (`azctl node-config` lists the settings)",
                visible(key)
            ),
        ))
    }

    /// Our rows of `found`; the others are told to the operator, each once in a run.
    ///
    /// They are left out and do not stop the command: with one planted row a stranger could
    /// otherwise keep the operator from every command, the ones that throw him out included.
    fn told<T: Kept>(&self, found: Found<T>) -> Vec<Signed<T>> {
        for s in &found.strangers {
            let line = left_out::<T>(s);
            if self.seen.is_new(&line) {
                say!("{line}");
            }
        }
        found.ours
    }

    /// Our rows of `found`, for a step that takes them for ALL there are.
    ///
    /// # Errors
    /// A row is none of ours.
    fn whole<T: Kept>(found: Found<T>) -> anyhow::Result<Vec<Signed<T>>> {
        match found.strangers.first() {
            None => Ok(found.ours),
            Some(s) => Err(out::err(
                out::REFUSED,
                format!(
                    "{}. This step needs to know every {}, so it changes nothing while such a row is there",
                    left_out::<T>(s),
                    T::WHAT
                ),
            )),
        }
    }

    /// The one row of `found`: none when there is no such row.
    ///
    /// # Errors
    /// The row is there and is none of ours.
    fn one<T: Kept>(found: Found<T>) -> anyhow::Result<Option<Signed<T>>> {
        if let Some(s) = found.strangers.first() {
            return Err(out::err(out::REFUSED, left_out::<T>(s)));
        }
        Ok(found.ours.into_iter().next())
    }

    /// Our clusters, in the order they were made.
    pub async fn blocks(&self) -> anyhow::Result<Vec<Signed<Block>>> {
        Ok(self.told(self.found_blocks().await?))
    }

    async fn found_blocks(&self) -> anyhow::Result<Found<Block>> {
        self.clusters("select * from blocks order by id", vec![])
            .await
    }

    /// [`Ctl::blocks`] for a step that takes the list for all clusters there are: it deletes the
    /// load balancer of every other one. A row that is none of ours stops it, and so does a row that
    /// is gone.
    pub async fn all_blocks(&self) -> anyhow::Result<Vec<Signed<Block>>> {
        let blocks = Ctl::whole(self.found_blocks().await?)?;
        let there: Vec<i64> = blocks.iter().map(|b| b.id).collect();
        none_gone::<Block>(&self.seen.read(|seen| seen.gone_clusters(&there))?)?;
        Ok(blocks)
    }

    /// The cluster named `name`, if there is one. A read that failed is the error: a step that makes
    /// the cluster when there is none must not make it then (X-DELTA-OPS-CMD-6).
    pub async fn block_row(&self, name: &str) -> anyhow::Result<Option<Signed<Block>>> {
        Ctl::one(
            self.clusters("select * from blocks where name = ?", args![name])
                .await?,
        )
    }

    /// The cluster named `name`.
    pub async fn block_by_name(&self, name: &str) -> anyhow::Result<Signed<Block>> {
        self.block_row(name)
            .await?
            .ok_or_else(|| out::err(out::NOT_FOUND, format!("no block named {name}")))
    }

    /// The cluster with the number `id`: what a bucket or a drive names.
    pub async fn block_by_id(&self, id: i64) -> anyhow::Result<Signed<Block>> {
        Ctl::one(
            self.clusters("select * from blocks where id = ?", args![id])
                .await?,
        )?
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no block {id}")))
    }

    async fn found_nodes(&self, block_id: Option<i64>) -> anyhow::Result<Found<Node>> {
        match block_id {
            Some(b) => {
                self.servers(
                    "select * from nodes where block_id = ? order by slot",
                    args![b],
                )
                .await
            }
            None => {
                self.servers("select * from nodes order by block_id, slot", vec![])
                    .await
            }
        }
    }

    /// Our servers, of one cluster or of all.
    pub async fn nodes(&self, block_id: Option<i64>) -> anyhow::Result<Vec<Signed<Node>>> {
        Ok(self.told(self.found_nodes(block_id).await?))
    }

    /// [`Ctl::nodes`] for a step that takes the list for all servers there are: it wipes a server
    /// because none of ours stands at its address, or closes a firewall to everybody else. One row
    /// that is none of ours stops it, since a server of ours whose row somebody spoiled would be
    /// missing in the list. So does a row that is gone: this computer saw the server, and no signed
    /// word says that it was removed.
    ///
    /// The whole table is read for one cluster too: whether a deleted row was of this cluster
    /// is not known, since the memory has only the server's number.
    pub async fn all_nodes(&self, block_id: Option<i64>) -> anyhow::Result<Vec<Signed<Node>>> {
        let mut nodes = Ctl::whole(self.found_nodes(None).await?)?;
        let there: Vec<i64> = nodes.iter().map(|n| n.id).collect();
        none_gone::<Node>(&self.seen.read(|seen| seen.gone(&there))?)?;
        if let Some(block) = block_id {
            nodes.retain(|n| n.block_id == block);
        }
        Ok(nodes)
    }

    /// The rows of servers and clusters that are none of ours, and those that are gone although this
    /// computer saw them and azctl did not remove them: what `azctl node strangers` shows.
    pub(super) async fn odd_rows(&self) -> anyhow::Result<Vec<Odd>> {
        let nodes = self.found_nodes(None).await?;
        let blocks = self.found_blocks().await?;
        let (servers, clusters) = (nodes.numbers(), blocks.numbers());
        let (gone_servers, gone_clusters) = self
            .seen
            .read(|seen| (seen.gone(&servers), seen.gone_clusters(&clusters)))?;
        let mut odd = Vec::new();
        for (of, strangers, gone) in [
            (Of::Server, nodes.strangers, gone_servers),
            (Of::Cluster, blocks.strangers, gone_clusters),
        ] {
            odd.extend(strangers.into_iter().map(|s| Odd::Stranger(of, s)));
            odd.extend(gone.into_iter().map(|id| Odd::Gone(of, id)));
        }
        Ok(odd)
    }

    /// Whether azctl can go on with the servers and the clusters of `backup` once they are restored:
    /// what [`Ctl::take_restored`] needs is there, and the token master of this computer is the one
    /// that signed them. Asked before the first row of a restore is written: found out afterwards,
    /// the run ended with an error, or well and with no server left that counts, although the whole
    /// database was written.
    ///
    /// # Errors
    /// The keychain has no token master, or the keychain or the memory of this computer could not be
    /// read.
    pub(super) fn can_take(&self, backup: &Export) -> anyhow::Result<SignedBy> {
        self.seen.read(|_| ())?;
        if self.signer_of(backup)? == SignedBy::ThisMaster {
            return Ok(SignedBy::ThisMaster);
        }
        // The answer comes from the public half that is kept beside the key. Whoever copied the
        // right key over a wrong one by hand left the wrong one's half there. So the key itself is
        // read once, which renews the half, before anybody is told that it is the wrong key.
        match keychain::read_anew(&secret_name(&self.env, "token-master")) {
            Read::Found(_) | Read::Absent => self.signer_of(backup),
            Read::Failed(why) => Err(keychain::not_read("the token master", &why)),
        }
    }

    fn signer_of(&self, backup: &Export) -> anyhow::Result<SignedBy> {
        let servers = self.none_of_ours::<Node>(backup)?;
        let clusters = self.none_of_ours::<Block>(backup)?;
        let what: Vec<String> = servers.into_iter().chain(clusters).collect();
        if what.is_empty() {
            return Ok(SignedBy::ThisMaster);
        }
        Ok(SignedBy::AnotherMaster(NoneOfOurs {
            what,
            entry: secret_name(&self.env, "token-master"),
        }))
    }

    /// What the rows of `T` in `backup` are and how many, when none of them is ours. One of ours is
    /// enough for the token master to be the right one, since somebody may have planted others.
    fn none_of_ours<T: Kept>(&self, backup: &Export) -> anyhow::Result<Option<String>> {
        let rows = rows_in::<T>(backup);
        if rows == 0 {
            return Ok(None);
        }
        let pins = self.pins_for::<T>()?;
        if backup.env != self.env || !ours_in::<T>(&pins, backup).is_empty() {
            return Ok(None);
        }
        Ok(Some(format!("{}s ({rows})", T::WHAT)))
    }

    /// The control database was just written from a backup, so its rows are as old as the backup.
    /// This computer saw newer ones, and takes these from now on. Only the rows that carry our
    /// signature say which: somebody may have planted a row before the backup was made.
    pub(super) async fn take_restored(&self) -> anyhow::Result<()> {
        let nodes = self
            .found::<Node>("select * from nodes", vec![])
            .await?
            .ours;
        let blocks = self
            .found::<Block>("select * from blocks", vec![])
            .await?
            .ours;
        self.seen
            .change(|seen| {
                nodes.iter().for_each(|n| seen.restored(n.id, n.version));
                blocks.iter().for_each(|b| seen.cluster(b.id));
                seen.maps_restored();
            })
            .await
    }

    /// The server named `name`, if there is one; a read that failed is the error, as in
    /// [`Ctl::block_row`].
    pub async fn node_row(&self, name: &str) -> anyhow::Result<Option<Signed<Node>>> {
        Ctl::one(
            self.servers("select * from nodes where name = ?", args![name])
                .await?,
        )
    }

    /// The server named `name`.
    pub async fn node_by_name(&self, name: &str) -> anyhow::Result<Signed<Node>> {
        self.node_row(name)
            .await?
            .ok_or_else(|| out::err(out::NOT_FOUND, format!("no node named {name}")))
    }

    /// The server with the number `id`.
    pub async fn signed_node(&self, id: i64) -> anyhow::Result<Signed<Node>> {
        Ctl::one(
            self.servers("select * from nodes where id = ?", args![id])
                .await?,
        )?
        .ok_or_else(|| out::err(out::NOT_FOUND, format!("no node {id}")))
    }

    /// The servers with the numbers `ids`, and beside them the rows that are none of ours: they get
    /// no key.
    pub async fn nodes_by_id(&self, ids: &[i64]) -> anyhow::Result<Found<Node>> {
        let list = ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        self.servers(&format!("select * from nodes where id in ({list})"), vec![])
            .await
    }

    /// The servers that hold the key of `block`: its own, and those of the other clusters it was
    /// sealed to (REVIEW27 R03). The rows that are none of ours come beside them.
    pub async fn key_holders(&self, block: &Signed<Block>) -> anyhow::Result<Found<Node>> {
        self.servers(
            "select * from nodes where block_id = ? or id in (select node_id from block_keys where block_id = ?) order by block_id, slot",
            args![block.id, block.id],
        )
        .await
    }

    /// The number of the next server. A number is never given twice, the number of a server that is
    /// gone included: its status, its reports and its place in the map are filed under it. The
    /// database can forget a number, when somebody deletes the last row and empties
    /// `sqlite_sequence`; this computer knows it still.
    pub(super) async fn next_node_id(&self) -> anyhow::Result<i64> {
        let highest = self
            .number("select coalesce(max(id), 0) as n from nodes")
            .await?;
        let given = "select coalesce(max(seq), 0) as n from sqlite_sequence where name = 'nodes'";
        let given = match self.client.query(given, vec![]).await {
            Ok(rows) => rows.first().map_or(0, |r| r.i64("n")),
            // a database made before the table counted the numbers it gave
            Err(e) if e.kind() == Some(StmtKind::NoSuchTable) => 0,
            Err(e) => return Err(e.into()),
        };
        let known = self.seen.read(Seen::highest_server)?;
        next_after(highest.max(given).max(known))
    }

    /// The number of the next cluster, also one that no cluster had before.
    pub(super) async fn next_block_id(&self) -> anyhow::Result<i64> {
        let highest = self
            .number("select coalesce(max(id), 0) as n from blocks")
            .await?;
        next_after(highest.max(self.seen.read(Seen::highest_cluster)?))
    }

    async fn number(&self, sql: &str) -> anyhow::Result<i64> {
        Ok(self
            .client
            .query(sql, vec![])
            .await?
            .first()
            .map_or(0, |r| r.i64("n")))
    }
}

/// The number after `highest`, which fits into the 32 bits the credentials have for it.
///
/// # Errors
/// There is none: one planted row with an enormous number uses them all up.
fn next_after(highest: i64) -> anyhow::Result<i64> {
    let next = highest.max(0).saturating_add(1);
    if u32::try_from(next).is_ok() {
        Ok(next)
    } else {
        Err(out::err(
            out::REFUSED,
            format!("a row of the control database has the number {highest}, after which none is left: somebody else wrote it. Remove it first"),
        ))
    }
}

/// Whether every row this computer saw is still there: `gone` are the numbers of those that are not.
///
/// # Errors
/// One is gone: somebody deleted it without azctl.
fn none_gone<T: Kept>(gone: &[i64]) -> anyhow::Result<()> {
    let Some(id) = gone.first() else {
        return Ok(());
    };
    let what = T::WHAT;
    Err(out::err(
        out::REFUSED,
        format!(
            "the row of {what} number {id} is gone from the control database, and azctl did not remove it. This step needs to know every {what}, so it changes nothing. Put the row back from a backup (`azctl backup restore`), or, when the {what} is really gone: `azctl node strangers --take-back`"
        ),
    ))
}

/// What the operator reads about a row azctl leaves out.
fn left_out<T: Kept>(s: &Stranger) -> String {
    format!(
        "the row {:?} (number {}) of the table `{}` {}: somebody else wrote or changed it, and azctl does not take it for a {} of ours (`azctl secrets status` shows which token master this computer holds)",
        s.name,
        s.id,
        T::TABLE,
        s.why,
        T::WHAT
    )
}

#[cfg(test)]
#[path = "signed_tests.rs"]
mod tests;
