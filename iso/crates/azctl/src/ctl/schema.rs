//! The control database's schema version (M51), checked whenever azctl (the CLI, and the AzCtl GUI
//! through the library) connects: a database of another schema never meets this build's SQL.
//!
//! - the same version: go on;
//! - no tables at all (never set up): the local stack's is set up from control.sql; a trial or
//!   live one is refused as not set up, pointing at Setup, whose `schema apply` sets it up
//!   ([`gate_for_apply`]);
//! - newer than this build knows (a higher version, or a later [`EPOCH`]): refused ("update
//!   first"), nothing is read or written;
//! - older, on the local stack (`dev`): rebuilt from control.sql, the old file kept beside the
//!   stack's state as `data.sqlite.old-<version>` ([`rebuild`]);
//! - older, on trial or live: the numbered steps of `schema/migrations/NNN.sql` after its
//!   version, each in a transaction, then control.sql's additive apply ([`migrate`]). A step
//!   this build lacks refuses before any runs;
//! - from an earlier epoch (made before a squash, [`EPOCH`]): no migration crosses a squash, so
//!   the local stack's is rebuilt and a trial or live one refused.
//!
//! The version is [`VERSION`], in `schema_meta` (Turso has no `pragma user_version` to write),
//! with the epoch beside it once there was a squash. The schema is nine files
//! (`azlin_proto::schema`: `common.sql` and one for each of the eight databases):
//! [`SCHEMA_SQL`] is all of them, for one database that holds the whole set, with ONE version for
//! the set and one pin per database ([`SCHEMA_PINS`]: its file and `common.sql`) at [`SCHEMA_SHA256_AT`]
//! (epoch, version): changing a file fails a test until the version is bumped and a migration for it added,
//! or the epoch raised by a squash; then `UPDATE_PINS=1` writes the new hash of exactly the files that changed
//! (`repin`; never by hand: iso/docs/TESTING.md "Pins").
//!
//! The token server and the nodes read the database without this check, on purpose: they run
//! older builds while a rollout moves through them (the database first), and control.sql only
//! ever adds (§7.7 rule 1), so an older reader of a newer schema works. azctl alone migrates.

use std::path::PathBuf;
use std::sync::Mutex;

use azlin_proto::backup::Export;
use azlin_proto::hrana::{split_sql, table_of, ColumnError, HranaError, Stmt, StmtKind, Value};
use azlin_proto::q::{self, Checked, Col, Db, FromRow, Kind, Select, Strict, TrustedCol};

use super::control::Ctl;
use super::dbmove::rows::{elsewhere, Elsewhere, Why};
// the tests of this module and its gap tests take it from here
#[cfg(test)]
use super::control::SCHEMA_SQL;

/// The schema this build writes and expects, one for the whole set of databases. Bump it with every change of a schema
/// file, add `schema/migrations/<VERSION as 3 digits>.sql` (what a database of the version before needs
/// beyond the schema files' additive apply; a comment alone when nothing) and its line in [`STEPS`],
/// then regenerate the pins ([`SCHEMA_PINS`], `UPDATE_PINS=1`).
pub const VERSION: i64 = azlin_proto::hrana::SCHEMA_VERSION;

/// The schema's epoch. Epoch 0 was the lineage of migrations 001..008 (its `schema_meta` had no
/// epoch column: read as 0); epoch 1 is the squash of 2026-11 (SQUASH28), control.sql its version 1.
/// A squash makes control.sql the one schema again, in one commit: EPOCH raised, [`FIRST`] and
/// [`VERSION`] set to 1, schema/migrations and [`STEPS`] emptied (with the tests of their steps),
/// and the pin regenerated (`UPDATE_PINS=1`, `repin` takes a higher epoch at any version). A
/// database of an earlier epoch was made before the squash: [`Verdict::BeforeSquash`].
pub const EPOCH: i64 = azlin_proto::hrana::SCHEMA_EPOCH;

/// The oldest version a database of this epoch can be at, and so where [`STEPS`] start: 1 after a
/// squash (control.sql is version 1).
#[cfg_attr(not(test), allow(dead_code))]
pub const FIRST: i64 = 1;

/// SHA-256 of the statements of `ctl`'s schema, `common.sql` and `control.sql` ([`schema_hash`]: comments do not count),
/// written by the test `rf12_pin_schema_hashes` under `UPDATE_PINS=1`, never by hand. It carries on the pin that was
/// control.sql's alone up to version 4.
#[cfg_attr(not(test), allow(dead_code))]
pub const SCHEMA_SHA256: &str = "4a33d20bb4eab4d66cb36704ae27ed8d2038751991bc9f740b8c30f039357fa0";

/// The same for `rel`: `common.sql` and `rel.sql`.
#[cfg_attr(not(test), allow(dead_code))]
pub const SCHEMA_SHA256_REL: &str =
    "dbddc95fced23f011c4f7ce9087cb6642d40a29fec749de3af4f4a43cbafe859";

/// The same for `ops`: `common.sql` and `ops.sql`.
#[cfg_attr(not(test), allow(dead_code))]
pub const SCHEMA_SHA256_OPS: &str =
    "4ca02d1c6363aa0529b094c8d2a8035ea7547f179cf64430f63fe4b8db2176f0";

/// The same for `accounts`: `common.sql` and `accounts.sql`.
#[cfg_attr(not(test), allow(dead_code))]
pub const SCHEMA_SHA256_ACCOUNTS: &str =
    "88317ad133f11661154318c3f7dac85ab20c22a30de1d71a04a19d852a2e4c57";

/// The same for `biz`: `common.sql` and `biz.sql` (the five tables of the former tax.sql are in it).
#[cfg_attr(not(test), allow(dead_code))]
pub const SCHEMA_SHA256_BIZ: &str =
    "7650fe4c28041d67163d1a19d5e28cf0560f0cfd23a5915a82358e6ce84ea0c2";

/// The same for `fleet`: `common.sql` and `fleet.sql`.
#[cfg_attr(not(test), allow(dead_code))]
pub const SCHEMA_SHA256_FLEET: &str =
    "689eed768eeefcf2afdcabf1005e4ced91a216d09eeb000d85ab11d4bad7bd48";

/// The same for `tele`: `common.sql` and `tele.sql`.
#[cfg_attr(not(test), allow(dead_code))]
pub const SCHEMA_SHA256_TELE: &str =
    "fe0daa3c7627ff43cd5a020b09c0e95f6d04a3029631fb18a3b42b28ce9b4fb0";

/// The same for `bulk`: `common.sql` and `bulk.sql`.
#[cfg_attr(not(test), allow(dead_code))]
pub const SCHEMA_SHA256_BULK: &str =
    "c33413d03defca6ed3e47beb61253c1e1da1c1eee7c6285e75a047bb9ff63954";

/// The pin of every database, with the name of its const (the test writes a pin by that name): one
/// pin per file, so a change to `accounts.sql` is not covered by a bump made for `biz.sql` (ARCH29 9.12.3).
#[cfg_attr(not(test), allow(dead_code))]
pub const SCHEMA_PINS: &[(Db, &str, &str)] = &[
    (Db::Ctl, "SCHEMA_SHA256", SCHEMA_SHA256),
    (Db::Rel, "SCHEMA_SHA256_REL", SCHEMA_SHA256_REL),
    (Db::Ops, "SCHEMA_SHA256_OPS", SCHEMA_SHA256_OPS),
    (
        Db::Accounts,
        "SCHEMA_SHA256_ACCOUNTS",
        SCHEMA_SHA256_ACCOUNTS,
    ),
    (Db::Biz, "SCHEMA_SHA256_BIZ", SCHEMA_SHA256_BIZ),
    (Db::Fleet, "SCHEMA_SHA256_FLEET", SCHEMA_SHA256_FLEET),
    (Db::Tele, "SCHEMA_SHA256_TELE", SCHEMA_SHA256_TELE),
    (Db::Bulk, "SCHEMA_SHA256_BULK", SCHEMA_SHA256_BULK),
];

/// The (epoch, version) the pins were made at: a changed schema file is pinned only at a
/// higher one (`repin`, in the tests), so no change gets its pin without its version and
/// migration, or its squash.
#[cfg_attr(not(test), allow(dead_code))]
pub const SCHEMA_SHA256_AT: (i64, i64) = (1, 13);

/// The numbered steps after [`FIRST`]: version `n` is what a database at `n - 1` runs to get there
/// (`(2, include_str!("../../../../schema/migrations/002.sql"))`, ..).
pub const STEPS: &[(i64, &str)] = &[
    (2, include_str!("../../../../schema/migrations/002.sql")),
    (3, include_str!("../../../../schema/migrations/003.sql")),
    (4, include_str!("../../../../schema/migrations/004.sql")),
    (5, include_str!("../../../../schema/migrations/005.sql")),
    (6, include_str!("../../../../schema/migrations/006.sql")),
    (7, include_str!("../../../../schema/migrations/007.sql")),
    (8, include_str!("../../../../schema/migrations/008.sql")),
    (9, include_str!("../../../../schema/migrations/009.sql")),
    (10, include_str!("../../../../schema/migrations/010.sql")),
    (11, include_str!("../../../../schema/migrations/011.sql")),
    (12, include_str!("../../../../schema/migrations/012.sql")),
    (13, include_str!("../../../../schema/migrations/013.sql")),
];

/// What a database says about its schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// No tables yet: `schema apply` makes them.
    Empty,
    /// Its `schema_meta` epoch (0 without the column) and version (0: tables from before
    /// versions).
    At { epoch: i64, version: i64 },
}

/// What azctl does with a database it [`Found`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Go,
    /// This epoch, an older version: its steps bring it up.
    Older(i64),
    /// A later epoch, or this one's newer version: refused.
    Newer {
        epoch: i64,
        version: i64,
    },
    /// An earlier epoch: made before a squash, which no migration crosses.
    BeforeSquash {
        epoch: i64,
        version: i64,
    },
}

/// The verdict on `found` for a build of schema `ours` (epoch, version).
pub fn verdict(found: Found, ours: (i64, i64)) -> Verdict {
    match found {
        Found::Empty => Verdict::Go,
        Found::At { epoch, version } if epoch < ours.0 => Verdict::BeforeSquash { epoch, version },
        Found::At { epoch, version } if epoch > ours.0 || version > ours.1 => {
            Verdict::Newer { epoch, version }
        }
        Found::At { version, .. } if version < ours.1 => Verdict::Older(version),
        Found::At { .. } => Verdict::Go,
    }
}

/// Why this build must not restore `ex` (REVIEW28-delta X-DELTA-OPS-CMD-7): the restore wrote an
/// export made by a newer build and the next connect refused the database it left ("update azctl
/// first") with the data in it. The export's `schema_meta` row, read the way [`found`] reads the
/// table and judged by [`verdict`]: a newer version, a later epoch, or an earlier one (made before
/// a squash, which no migration crosses) is refused before the first write, saying nothing was
/// written. So is an older version: the restore makes the tables of this build, and the rows of an
/// older one do not fit them. So is an export without that row, which every database of ours has:
/// the restored database would not say its version either, and every later command would refuse it.
/// None: it can be restored.
pub fn export_refusal(ex: &Export) -> Option<String> {
    let meta = ex.tables.iter().find(|t| t.name == "schema_meta");
    let Some((table, row)) = meta.and_then(|t| Some((t, t.rows.first()?))) else {
        return Some(
            "the export does not say which schema its tables have (it has no schema_meta row): nothing was written; take another export"
                .to_string(),
        );
    };
    let int = |name: &str| {
        let cell = table
            .cols
            .iter()
            .position(|c| c == name)
            .and_then(|i| row.get(i))?;
        match Value::try_from_json(cell)? {
            Value::Integer(n) => Some(n),
            _ => None,
        }
    };
    let unread = |what: &str| {
        Some(format!(
            "the export's schema_meta row does not read (no integer {what}): nothing was written; take another export"
        ))
    };
    let Some(version) = int("version") else {
        return unread("version");
    };
    // policy: epoch 0's schema_meta had no epoch column, and `found` reads such a row as epoch 0;
    // a column that is there and does not read is a row that does not read, never a 0
    let epoch = if table.cols.iter().any(|c| c == "epoch") {
        let Some(epoch) = int("epoch") else {
            return unread("epoch");
        };
        epoch
    } else {
        0
    };
    match verdict(Found::At { epoch, version }, (EPOCH, VERSION)) {
        Verdict::Newer { epoch, version } => Some(format!(
            "the export was made by a newer AzCtl/azctl (schema version {version}, epoch {epoch}; this one knows version {VERSION}, epoch {EPOCH}): update AzCtl/azctl first; nothing was written"
        )),
        Verdict::BeforeSquash { epoch, version } => Some(format!(
            "the export was made before the control schema was squashed (schema version {version}, epoch {epoch}; this AzCtl/azctl knows epoch {EPOCH}): no migration crosses a squash, so nothing was written; take an export made after it"
        )),
        Verdict::Older(version) => Some(format!(
            "the export was made by an older AzCtl/azctl (schema version {version}; this one makes the tables of version {VERSION}): nothing was written. Restore it with the azctl of that version; this one brings the database up afterwards"
        )),
        Verdict::Go => None,
    }
}

/// The steps a database at `from` runs to reach [`VERSION`], in order; the first one missing is
/// an error that names it.
pub fn steps_after(
    from: i64,
    steps: &[(i64, &'static str)],
    to: i64,
) -> Result<Vec<&'static str>, String> {
    ((from + 1)..=to)
        .map(|n| {
            steps
                .iter()
                .find(|(v, _)| *v == n)
                .map(|(_, sql)| *sql)
                .ok_or_else(|| {
                    format!(
                        "this azctl has no migration from schema version {} to {n} (schema/migrations/{n:03}.sql); nothing was changed: use an azctl that has it",
                        n - 1
                    )
                })
        })
        .collect()
}

/// The statement that records [`EPOCH`] and [`VERSION`] once control.sql applied: never lowers
/// them.
pub fn record_version(now: i64) -> Stmt {
    Stmt::new(
        "insert into schema_meta(id, epoch, version, applied_at) values(1, ?, ?, ?) \
         on conflict(id) do update set epoch = excluded.epoch, version = excluded.version, applied_at = excluded.applied_at \
         where (excluded.epoch, excluded.version) > (schema_meta.epoch, schema_meta.version)",
        azlin_proto::args![EPOCH, VERSION, now],
    )
}

/// What `UPDATE_PINS=1` does with the pin of one schema file: the file hashing to `now` at `ours` (epoch,
/// version), the pin `pinned` made at `at`. `None`: the pin holds. `Some`: the new pin `(ours,
/// now)` - a higher version of the epoch, or a later epoch at any version (a squash). An error:
/// why it cannot be repinned - the file changed and neither moved (bump the version and add
/// its migration first), or they went down.
#[cfg(test)]
pub fn repin(
    at: (i64, i64),
    pinned: &str,
    ours: (i64, i64),
    now: &str,
) -> Result<Option<((i64, i64), String)>, String> {
    if ours == at && pinned == now {
        return Ok(None);
    }
    if ours < at {
        return Err(format!(
            "schema::(EPOCH, VERSION) is {ours:?}, below the {at:?} the schema pins were made at: neither ever goes down"
        ));
    }
    if ours == at {
        let (version, next) = (ours.1, ours.1 + 1);
        return Err(format!(
            "a schema file's statements changed (they hash to {now}), but schema::VERSION is still {version}, the version the pins were made at (SCHEMA_SHA256_AT): bump VERSION to {next}, add schema/migrations/{next:03}.sql (what a database of version {version} needs beyond the schema files' additive apply; a comment when nothing) and its line in STEPS, then regenerate the pins: {}",
            azlin_proto::pins::REGENERATE
        ));
    }
    Ok(Some((ours, now.to_string())))
}

/// SHA-256 of a schema's statements as `schema apply` runs them ([`split_sql`]: `--` comments,
/// line ends and the space around statements left out), hex: a comment changes no version.
#[cfg_attr(not(test), allow(dead_code))]
pub fn schema_hash(sql: &str) -> String {
    azlin_proto::hex(&azlin_proto::sha256(split_sql(sql).join(";\n").as_bytes()))
}

/// The refusal of a database this build must not touch: an error the CLI and AzCtl show as the
/// control database's (`refused`, peer control_db), its message in plain words.
#[derive(Debug)]
pub struct Mismatch(pub String);

impl std::fmt::Display for Mismatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Mismatch {}

/// A trial or live control database without tables: shown as the control database's
/// `not_configured` (AzCtl: "not set up yet", with Setup).
#[derive(Debug)]
pub struct NotSetUp(pub String);

impl std::fmt::Display for NotSetUp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotSetUp {}

/// A Turso error as the refusal an operator acts on when it says the database lacks a table or a
/// column - its schema is behind this build (a table dropped, an older backup restored, a replica
/// that has not caught up): `azctl schema apply` brings it to the schema of this build. Any other
/// error stays what it is. This is the one place a command turns a schema gap into a sentence
/// (X-AR3-N6): a read that took the gap for "no rows" - an empty journal, no keys, no pool, nothing
/// signed - went on to decide over a database that is not whole. The engine's own words come first
/// (they name the table or the column), then `what` says what could not be read; the refusal is
/// `not_configured`, as AzCtl shows a database that lacks tables.
pub fn hint(e: HranaError, what: &str) -> anyhow::Error {
    if !e.is_schema_gap() {
        return e.into();
    }
    // the engine's own words for what is missing, without the statement it ran
    let why = match e.through_partial() {
        HranaError::Stmt(msg, _) => msg.clone(),
        other => other.to_string(),
    };
    super::out::err(
        super::out::NOT_CONFIGURED,
        format!("{why}: {what} (`azctl schema apply`)"),
    )
}

/// The last rebuild or migration of this process, for AzCtl's banner ([`take_notice`]).
static NOTICE: Mutex<Option<Gated>> = Mutex::new(None);

/// The rebuild or migration since the last call (AzCtl shows it once).
pub fn take_notice() -> Option<Gated> {
    NOTICE.lock().unwrap_or_else(|p| p.into_inner()).take()
}

fn notice(text: String, done: &Gated) {
    say!("{text}");
    *NOTICE.lock().unwrap_or_else(|p| p.into_inner()) = Some(done.clone());
}

/// What [`gate`] did.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Gated {
    Ready,
    Migrated { from: i64 },
    Rebuilt { from: i64, kept: PathBuf },
}

// The schema row, read through azlin-proto's typed kit (ARCH31-5, the first reader of the control database
// converted; `planning/architecture.md` section 4.1: `schema_meta` is AzCtl's own row). A value that does not
// read is a FAILED look: the gate used to take a version of "x" for 0 and migrate the database from its first
// step. The row is one, its columns are integers, and nothing here is typed by hand but the names.
const META_ID: Col = Col::new("schema_meta", "id", Kind::Int);
const META_VERSION: Col = Col::new("schema_meta", "version", Kind::Int);
const META_EPOCH: Col = Col::new("schema_meta", "epoch", Kind::Int);
azlin_proto::select!(
    pub(crate) SCHEMA_ROW = Select {
        cols: &[META_VERSION, META_EPOCH],
        from: "schema_meta",
        filter: "id = 1",
        decide_on: &[META_ID],
        order: &[],
        rows: 1,
    }
);
// epoch 0's table (made before the squash of 2026-11-01) had no epoch column: its version alone
azlin_proto::select!(
    pub(crate) SCHEMA_ROW_OF_EPOCH_0 = Select {
        cols: &[META_VERSION],
        from: "schema_meta",
        filter: "id = 1",
        decide_on: &[META_ID],
        order: &[],
        rows: 1,
    }
);
const VERSION_COL: TrustedCol = azlin_proto::trusted_col!(META_VERSION);
const EPOCH_COL: TrustedCol = azlin_proto::trusted_col!(META_EPOCH);

/// The row of `schema_meta` ([`SCHEMA_ROW`]).
struct SchemaRow {
    epoch: i64,
    version: i64,
}

impl FromRow for SchemaRow {
    const SELECT: &'static Checked = &SCHEMA_ROW;

    fn from_row(r: &Strict<'_>) -> Result<SchemaRow, ColumnError> {
        Ok(SchemaRow {
            version: r.trusted(&VERSION_COL)?,
            epoch: r.trusted(&EPOCH_COL)?,
        })
    }
}

/// The row of an epoch 0 `schema_meta` ([`SCHEMA_ROW_OF_EPOCH_0`]).
struct SchemaRowOfEpoch0 {
    version: i64,
}

impl FromRow for SchemaRowOfEpoch0 {
    const SELECT: &'static Checked = &SCHEMA_ROW_OF_EPOCH_0;

    fn from_row(r: &Strict<'_>) -> Result<SchemaRowOfEpoch0, ColumnError> {
        Ok(SchemaRowOfEpoch0 {
            version: r.trusted(&VERSION_COL)?,
        })
    }
}

/// What `ctl`'s database says about its schema. Epoch 0's `schema_meta` had no epoch column:
/// a row without one is epoch 0.
///
/// # Errors
/// The database does not answer, or the row does not read (a version or an epoch that is no integer:
/// never "version 0, from before versions").
pub async fn found(ctl: &Ctl) -> anyhow::Result<Found> {
    match ctl.client.try_one::<SchemaRow>(vec![]).await {
        Ok(Some(row)) => {
            return Ok(Found::At {
                epoch: row.epoch,
                version: row.version,
            })
        }
        Ok(None) => {}
        // the table of epoch 0 has no epoch column: its version alone, epoch 0
        Err(q::Error::Db(e)) if e.kind() == Some(StmtKind::NoSuchColumn) => {
            match ctl.client.try_one::<SchemaRowOfEpoch0>(vec![]).await {
                Ok(Some(row)) => {
                    return Ok(Found::At {
                        epoch: 0,
                        version: row.version,
                    })
                }
                Ok(None) => {}
                Err(q::Error::Db(e)) if e.kind() == Some(StmtKind::NoSuchTable) => {}
                Err(e) => return Err(e.into()),
            }
        }
        // (class B, X-AR3-N6) absent here is a database without `schema_meta`: one made before versions
        // or none at all - the look at `sqlite_master` below says which; it is the gate's own question,
        // asked before a schema exists, never a decision over missing data
        Err(q::Error::Db(e)) if e.kind() == Some(StmtKind::NoSuchTable) => {}
        Err(e) => return Err(e.into()),
    }
    let tables = ctl
        .client
        .query(
            "select count(*) as n from sqlite_master where type = 'table' and name = 'blocks'",
            vec![],
        )
        .await?;
    let n = tables.iter().next().map(|r| r.i64("n")).unwrap_or(0);
    Ok(if n == 0 {
        Found::Empty
    } else {
        Found::At {
            epoch: 0,
            version: 0,
        }
    })
}

/// The check every connect runs (see the module): go on, set up, refuse, migrate or rebuild.
pub async fn gate(ctl: &Ctl) -> anyhow::Result<Gated> {
    gate_with(ctl, false).await
}

/// [`gate`] for `schema apply` (the CLI's, Setup's): a trial or live database without tables
/// goes on, since that is what sets it up.
pub async fn gate_for_apply(ctl: &Ctl) -> anyhow::Result<Gated> {
    gate_with(ctl, true).await
}

/// [`gate`] for `azctl db move`, which finds the address of `db` when another computer has moved it.
pub async fn gate_for_move(ctl: &Ctl, db: Db) -> anyhow::Result<Gated> {
    gate_on(ctl, false, (EPOCH, VERSION), Some(db)).await
}

async fn gate_with(ctl: &Ctl, applying: bool) -> anyhow::Result<Gated> {
    gate_at(ctl, applying, (EPOCH, VERSION)).await
}

/// These databases are not where this computer looks for them, or not all of their rows are there yet. Whoever went on would find no image,
/// or write one where no server reads it, and `schema apply` would make the old tables anew.
fn not_known(moved: &[Elsewhere]) -> anyhow::Error {
    let visible = azlin_proto::scrub::visible;
    let all: Vec<String> = moved
        .iter()
        .map(|m| {
            let (db, url) = (visible(&m.db), visible(&m.url));
            match m.why {
                Why::NotKnown => format!(
                    "{db} lies at {url}, and this computer does not know it: another one has moved it there, or a move was cut off"
                ),
                Why::HalfCopied => format!("{db} moves to {url}, and not all of its rows are there yet"),
            }
        })
        .collect();
    let commands: Vec<String> = moved
        .iter()
        .map(|m| format!("`azctl db move {}`", visible(&m.db)))
        .collect();
    super::out::err(
        super::out::NOT_CONFIGURED,
        format!(
            "{}. Run {} here. No table was read or changed",
            all.join("; "),
            commands.join(", ")
        ),
    )
}

/// [`gate_with`] for a build of schema `ours` (epoch, version): this build's, or in the tests a
/// later epoch's (the squash's path before there is one).
pub(crate) async fn gate_at(ctl: &Ctl, applying: bool, ours: (i64, i64)) -> anyhow::Result<Gated> {
    gate_on(ctl, applying, ours, None).await
}

/// `moves`: the database that this run is about to find the new address of.
async fn gate_on(
    ctl: &Ctl,
    applying: bool,
    ours: (i64, i64),
    moves: Option<Db>,
) -> anyhow::Result<Gated> {
    let found = found(ctl).await?;
    if found != Found::Empty {
        // before a migration: it would make the tables of a moved database at the old address
        let moved = elsewhere(&ctl.client, moves).await?;
        if !moved.is_empty() {
            return Err(not_known(&moved));
        }
    }
    let local = super::env::Env::of(&ctl.env).is_dev();
    if found == Found::Empty {
        if local {
            ctl.apply_schema().await?;
            ctl.apply_migrations().await?;
            say!("the local control database had no tables: set up from control.sql (schema {VERSION})");
            return Ok(Gated::Ready);
        }
        if !applying {
            return Err(anyhow::Error::new(NotSetUp(format!(
                "the control database {} is not set up yet (no tables): Setup's Apply the schema, or `azctl schema apply`, sets it up",
                ctl.url
            ))));
        }
    }
    let (our_epoch, our_version) = ours;
    match verdict(found, ours) {
        Verdict::Go => Ok(Gated::Ready),
        Verdict::Newer { epoch, version } => Err(anyhow::Error::new(Mismatch(format!(
            "this database was made by a newer AzCtl/azctl (schema version {version}, epoch {epoch}; this one knows version {our_version}, epoch {our_epoch}): update AzCtl/azctl first; nothing was read or changed"
        )))),
        Verdict::BeforeSquash { version, .. } if local => rebuild(ctl, version).await,
        Verdict::BeforeSquash { epoch, version } => Err(anyhow::Error::new(Mismatch(format!(
            "this database was made before the control schema was squashed (schema version {version}, epoch {epoch}; this AzCtl/azctl knows epoch {our_epoch}): no migration crosses a squash, so nothing was read or changed. Set it up again: an empty database and `azctl schema apply`"
        )))),
        Verdict::Older(v) if local => rebuild(ctl, v).await,
        Verdict::Older(v) => migrate(ctl, v).await,
    }
}

/// An older trial or live database: the steps after `from` (each in a transaction, after
/// the tables and columns of the schema files, the tax tables among them, so a step may fill a new column or read
/// the books), then the schema files applied whole, which records [`VERSION`]. A failure leaves the
/// version as it was: the next connect runs the steps again (each written so a second run changes
/// nothing).
pub async fn migrate(ctl: &Ctl, from: i64) -> anyhow::Result<Gated> {
    let steps = steps_after(from, STEPS, VERSION).map_err(|e| anyhow::Error::new(Mismatch(e)))?;
    // the schema files' tables, the tax tables among them (a step may read the books: 007 keeps the copy of a
    // payment event the tax journal booked)
    let tables: Vec<Stmt> = split_sql(&ctl.schema_sql())
        .into_iter()
        .filter(|s| table_of(s).is_some())
        .map(|s| Stmt::new(s, vec![]))
        .collect();
    for chunk in tables.chunks(40) {
        ctl.client.execute_many(chunk).await?;
    }
    ctl.client.add_missing_columns(&ctl.schema_sql()).await?;
    for sql in steps {
        let stmts: Vec<Stmt> = split_sql(sql)
            .into_iter()
            .map(|s| Stmt::new(s, vec![]))
            .collect();
        if !stmts.is_empty() {
            ctl.client.transaction(&stmts).await?;
        }
    }
    ctl.apply_schema().await?;
    ctl.apply_migrations().await?;
    let done = Gated::Migrated { from };
    notice(
        format!("the control database's schema went from version {from} to {VERSION}"),
        &done,
    );
    Ok(done)
}

/// Where the rebuild of a local database of version `from` keeps the old one: beside the
/// stack's state (a fresh `dev up` empties `sqld/`, never this), a second one with its time.
pub fn kept_path(state: &std::path::Path, from: i64, now: i64) -> PathBuf {
    let first = state.join(format!("data.sqlite.old-{from}"));
    // in doubt the first name is taken: a copy is never written over one that cannot be looked at
    if !matches!(azinit::util::present::present(&first), Ok(false)) {
        state.join(format!("data.sqlite.old-{from}-{now}"))
    } else {
        first
    }
}

/// A copy of the local stack's database of version `from`, kept at [`kept_path`] (SQLite's
/// `vacuum into`, which the stand-in and sqld both run); where it went.
pub async fn keep_copy(ctl: &Ctl, from: i64) -> anyhow::Result<PathBuf> {
    let kept = kept_path(&super::dev::state_dir(), from, azinit::util::now());
    let path = kept.display().to_string();
    if let Err(e) = ctl
        .client
        .execute("vacuum into ?", azlin_proto::args![path])
        .await
    {
        return Err(anyhow::Error::new(Mismatch(format!(
            "the local control database is from an older AzCtl (schema version {from}; this one knows {VERSION}) and no copy of it could be kept ({e}), so it was left as it is: wipe the local stack and start it again"
        ))));
    }
    Ok(kept)
}

/// An older database of the local stack: a copy kept ([`keep_copy`]), every table dropped,
/// control.sql applied anew. Without a copy nothing is dropped. The stack's own rows go with
/// it: its next start (`stack up`) makes the stack again ([`super::stack::resume`]).
pub async fn rebuild(ctl: &Ctl, from: i64) -> anyhow::Result<Gated> {
    let kept = keep_copy(ctl, from).await?;
    let path = kept.display().to_string();
    let objects = ctl
        .client
        .query(
            "select type, name from sqlite_master where type in ('trigger', 'view', 'table') and name not like 'sqlite_%'",
            vec![],
        )
        .await?;
    let mut drops: Vec<(u8, String)> = objects
        .iter()
        .map(|r| {
            let (kind, name) = (r.str("type"), r.str("name"));
            let order = match kind.as_str() {
                "trigger" => 0,
                "view" => 1,
                _ => 2,
            };
            (
                order,
                format!("drop {kind} if exists \"{}\"", name.replace('"', "\"\"")),
            )
        })
        .collect();
    drops.sort();
    // the foreign keys are checked at the commit, when every table is gone: dropped one by one
    // (by name), a table that rows of another reference refuses to go (SQLite holds the keys)
    let stmts: Vec<Stmt> = std::iter::once("pragma defer_foreign_keys = on".to_string())
        .chain(drops.into_iter().map(|(_, s)| s))
        .map(|s| Stmt::new(s, vec![]))
        .collect();
    if stmts.len() > 1 {
        ctl.client.transaction(&stmts).await?;
    }
    ctl.apply_schema().await?;
    ctl.apply_migrations().await?;
    let done = Gated::Rebuilt { from, kept };
    notice(
        format!(
            "The local database was rebuilt for this version (schema {VERSION}); the old one (schema {from}) is kept as {path}"
        ),
        &done,
    );
    Ok(done)
}

#[cfg(test)]
#[path = "schema_tests.rs"]
pub(crate) mod tests;

/// A database behind the code, as the commands meet it: each refuses with the way out and none
/// reads a missing table as "no rows" (X-AR3-N6).
#[cfg(test)]
#[path = "schema_gap_tests.rs"]
mod gap_tests;
