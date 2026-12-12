//! The move of the asset files of the old ERP into the database (design sections 8 and 14.6), and
//! the sample register through the same insertion.
//!
//! The old app keeps its five record kinds as one JSON file per record. [`migrate_assets`] reads
//! them ([`records`]), and, when the database holds no asset yet, writes them as rows of the asset
//! tables in ONE transaction through the registered statements. A record is keyed by its uuid: a
//! row that is there already is left alone, so a second run does nothing. The files are never
//! deleted (they are the backup, and the app keeps them in step until the change log lands).
//!
//! [`load_sample`] puts the asset part of a fixture (Mustermann GmbH) into a database that holds
//! no asset. Both go through [`insert_rows`]: the rows of a scene's tables in, by statement.
//!
//! lane L4: owns this file. It keeps the signature of [`migrate_assets`] and the names below.

use std::fmt;

use azul_erp_core::db::{DbError, ErpDb, Val};
use azul_erp_core::error::ErpError;
use azul_erp_core::TableMap;

pub mod records;

pub use records::{parse_key, Kind};

/// The key of the note the migration leaves in the data tree.
pub const MARKER_KEY: &str = "erp/migrated-to-db.json";

/// How many records of each kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KindCounts {
    /// Categories.
    pub categories: usize,
    /// Locations.
    pub locations: usize,
    /// Assets.
    pub assets: usize,
    /// Maintenance entries.
    pub maintenance: usize,
    /// Check-outs.
    pub checkouts: usize,
}

impl KindCounts {
    /// The count of `kind`.
    #[must_use]
    pub fn get(&self, kind: Kind) -> usize {
        match kind {
            Kind::Category => self.categories,
            Kind::Location => self.locations,
            Kind::Asset => self.assets,
            Kind::Maintenance => self.maintenance,
            Kind::Checkout => self.checkouts,
        }
    }

    fn slot(&mut self, kind: Kind) -> &mut usize {
        match kind {
            Kind::Category => &mut self.categories,
            Kind::Location => &mut self.locations,
            Kind::Asset => &mut self.assets,
            Kind::Maintenance => &mut self.maintenance,
            Kind::Checkout => &mut self.checkouts,
        }
    }

    /// All kinds together.
    #[must_use]
    pub fn total(&self) -> usize {
        Kind::ALL.iter().map(|k| self.get(*k)).sum()
    }

    /// `12 assets, 5 categories, 3 locations, 22 maintenance entries, 7 check-outs`: the kinds that
    /// have a record, in the order the app lists them; `no records` when there is none.
    #[must_use]
    pub fn sentence(&self) -> String {
        let order = [Kind::Asset, Kind::Category, Kind::Location, Kind::Maintenance, Kind::Checkout];
        let parts: Vec<String> =
            order.iter().filter(|k| self.get(**k) > 0).map(|k| format!("{} {}", self.get(*k), k.noun(self.get(*k)))).collect();
        if parts.is_empty() {
            "no records".to_string()
        } else {
            parts.join(", ")
        }
    }
}

/// What a migration did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MigrationReport {
    /// How many records were written into the database.
    pub migrated: usize,
    /// The files that were left out: the name and the reason.
    pub skipped: Vec<(String, String)>,
    /// What was written, by kind.
    pub counts: KindCounts,
    /// Records whose id the database holds already: left as they are.
    pub already: usize,
    /// What was changed to make a record fit (a reference to a record that is not there), one
    /// sentence each.
    pub notes: Vec<String>,
    /// `false`: the database holds an asset already, so nothing was read and nothing was written.
    pub ran: bool,
}

impl MigrationReport {
    /// The report in words: the counts per kind and `0 skipped`, or each skipped file with its
    /// reason on a line of its own.
    #[must_use]
    pub fn text(&self) -> String {
        if !self.ran {
            return "the database holds assets already; no file was read".to_string();
        }
        let mut text = format!("{} imported; {} skipped", self.counts.sentence(), self.skipped.len());
        for (file, why) in &self.skipped {
            text.push_str(&format!("\n  {file}: {why}"));
        }
        for note in &self.notes {
            text.push_str(&format!("\n  {note}"));
        }
        text
    }
}

/// What a sample load did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SampleReport {
    /// What was written, by kind.
    pub counts: KindCounts,
    /// `false`: the database holds an asset already, so nothing was written.
    pub ran: bool,
}

/// Why a migration stopped.
#[derive(Clone, Debug, PartialEq)]
pub enum MigrateError {
    /// The function is not built yet.
    NotBuilt(ErpError),
    /// The database failed.
    Db(DbError),
    /// A file is not what a migration reads: its name and why.
    Format {
        /// The name of the file.
        file: String,
        /// What is wrong with it.
        why: String,
    },
}

impl fmt::Display for MigrateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotBuilt(error) => write!(f, "{error}"),
            Self::Db(error) => write!(f, "{error}"),
            Self::Format { file, why } => write!(f, "the file {file} cannot be migrated: {why}"),
        }
    }
}

impl std::error::Error for MigrateError {}

impl From<ErpError> for MigrateError {
    fn from(error: ErpError) -> Self {
        Self::NotBuilt(error)
    }
}

impl From<DbError> for MigrateError {
    fn from(error: DbError) -> Self {
        Self::Db(error)
    }
}

/// How many rows the database holds in the table of `kind`.
fn rows_of(db: &dyn ErpDb, kind: Kind) -> Result<usize, MigrateError> {
    let answer = db.run(&format!("{}__count", kind.table()), &[])?;
    match answer.get(0, "total") {
        Some(Val::Int(n)) => Ok(usize::try_from(*n).unwrap_or(usize::MAX)),
        _ => Err(MigrateError::Format { file: kind.table().to_string(), why: "the count is not a number".to_string() }),
    }
}

/// Writes the rows of `tables` (the five asset tables, in the form of a scene's tables) in ONE
/// transaction through the registered statements `<table>__exists` and `<table>__insert`. A row
/// whose `id` is in the table already is left alone (so a second run writes nothing). Returns what
/// was written and how many rows were there already.
///
/// # Errors
///
/// [`MigrateError::Format`] for a table that is no asset table or a value the database cannot
/// hold, [`MigrateError::Db`] for what the database says (the transaction is rolled back).
pub fn insert_rows(db: &dyn ErpDb, tables: &TableMap) -> Result<(KindCounts, usize), MigrateError> {
    let mut plan: Vec<(Kind, String, Vec<(String, Val)>)> = Vec::new();
    for table in tables.keys() {
        if !Kind::ALL.iter().any(|k| k.table() == table) {
            return Err(MigrateError::Format { file: table.clone(), why: "it is no asset table".to_string() });
        }
    }
    for kind in Kind::ALL {
        for (at, row) in tables.get(kind.table()).into_iter().flatten().enumerate() {
            let mut args: Vec<(String, Val)> = Vec::with_capacity(row.len());
            for (column, value) in row {
                let val = Val::from_json(value)
                    .map_err(|why| MigrateError::Format { file: format!("{}, row {at}", kind.table()), why: format!("{column}: {why}") })?;
                args.push((column.clone(), val));
            }
            let id = match row.get("id").and_then(serde_json::Value::as_str) {
                Some(id) => id.to_string(),
                None => {
                    return Err(MigrateError::Format {
                        file: format!("{}, row {at}", kind.table()),
                        why: "the row has no id".to_string(),
                    })
                }
            };
            plan.push((kind, id, args));
        }
    }

    let mut counts = KindCounts::default();
    let mut already = 0_usize;
    db.transaction(&mut |tx| {
        counts = KindCounts::default();
        already = 0;
        for (kind, id, args) in &plan {
            let found = tx.run(&format!("{}__exists", kind.table()), &[("id", Val::Text(id.clone()))])?;
            if !found.rows.is_empty() {
                already += 1;
                continue;
            }
            let args: Vec<(&str, Val)> = args.iter().map(|(column, val)| (column.as_str(), val.clone())).collect();
            tx.run(&format!("{}__insert", kind.table()), &args)?;
            *counts.slot(*kind) += 1;
        }
        Ok(())
    })?;
    Ok((counts, already))
}

/// Moves the asset files `files` (name and bytes) into the database.
///
/// When the database holds an asset already, nothing is read and nothing is written
/// ([`MigrationReport::ran`] is `false`). Otherwise every record file is read (a file that cannot
/// be read is reported with its reason and left out), and the records are written in one
/// transaction; a record whose id is in the database is left as it is. The files are not touched.
///
/// lane L4
///
/// # Errors
///
/// A [`MigrateError`]: the database failed, or a file is not what the migration reads.
pub fn migrate_assets(db: &dyn ErpDb, files: &[(String, Vec<u8>)]) -> Result<MigrationReport, MigrateError> {
    if rows_of(db, Kind::Asset)? > 0 {
        return Ok(MigrationReport::default());
    }
    let records = records::read_files(files);
    let mut tables = TableMap::new();
    for kind in Kind::ALL {
        let rows: Vec<_> = records.of(kind).iter().map(|r| r.row.clone()).collect();
        if !rows.is_empty() {
            tables.insert(kind.table().to_string(), rows);
        }
    }
    let (counts, already) = insert_rows(db, &tables)?;
    Ok(MigrationReport {
        migrated: counts.total(),
        skipped: records.skipped,
        counts,
        already,
        notes: records.notes,
        ran: true,
    })
}

/// The columns of an asset that name rows of the ledger. A sample database has no ledger, and the
/// columns are empty until a depreciation run posts.
static LEDGER_COLUMNS: [&str; 4] =
    ["asset_account_id", "depreciation_account_id", "accumulated_depreciation_account_id", "cost_center_id"];

/// Puts the asset part of the fixture `json` (a map of tables, the form of `fixtures/*.json`) into
/// the database, when it holds no asset. Only the five asset tables are taken; the rows of the
/// ledger and the people stay out, so that the first-run set-up still comes first. A row whose id
/// is in the database already is left alone.
///
/// # Errors
///
/// [`MigrateError::Format`] when the text is no table map, [`MigrateError::Db`] for what the
/// database says.
pub fn load_sample(db: &dyn ErpDb, json: &str) -> Result<SampleReport, MigrateError> {
    if rows_of(db, Kind::Asset)? > 0 {
        return Ok(SampleReport::default());
    }
    let all: TableMap =
        serde_json::from_str(json).map_err(|e| MigrateError::Format { file: "the sample".to_string(), why: e.to_string() })?;
    let mut tables = TableMap::new();
    for kind in Kind::ALL {
        let mut rows = all.get(kind.table()).cloned().unwrap_or_default();
        if kind == Kind::Asset {
            for row in &mut rows {
                for column in LEDGER_COLUMNS {
                    row.remove(column);
                }
            }
        }
        if !rows.is_empty() {
            tables.insert(kind.table().to_string(), rows);
        }
    }
    let (counts, _) = insert_rows(db, &tables)?;
    Ok(SampleReport { counts, ran: true })
}

/// The note the migration leaves in the data tree: its key and its file. It says what was
/// imported, on which device and on which day (`YYYY-MM-DD`). The app writes it through its own
/// queue; the record files are not touched.
#[must_use]
pub fn marker(report: &MigrationReport, device: &str, date: &str) -> (String, Vec<u8>) {
    let counts = &report.counts;
    let note = serde_json::json!({
        "format": "azerp.migrated-to-db",
        "version": 1,
        "device": device,
        "date": date,
        "assets": counts.assets,
        "categories": counts.categories,
        "locations": counts.locations,
        "maintenance": counts.maintenance,
        "checkouts": counts.checkouts,
        "already": report.already,
        "skipped": report.skipped.len(),
    });
    let mut text = serde_json::to_string_pretty(&note).unwrap_or_default();
    text.push('\n');
    (MARKER_KEY.to_string(), text.into_bytes())
}

#[cfg(test)]
#[path = "migrate_test.rs"]
mod migrate_test;
