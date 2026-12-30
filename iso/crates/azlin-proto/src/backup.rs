//! The export of the control database (Turso): every table's rows, typed, at one moment. The
//! server makes it every day and puts it into the off-site copy (`azinit::s3d::turso_export`,
//! B10); the operator's `azctl backup export` makes the same file by hand. Both read it here, so
//! the two are one format, and `azctl backup drill` / `restore` open either.
//!
//! The export is JSON, compressed with brotli and encrypted to the secrets repo's age recipients
//! by its maker; this module holds what both makers share: the format, the reading of the tables,
//! the signature, the file names and which old exports go.
//!
//! An export holds rows and no SQL. It once carried the `create table` statements of its tables, and
//! whoever opened the file ran them. A server that somebody had broken into could put any statement
//! there, one that writes a file on the operator's computer among them. The tables are made from this
//! program's own schema now ([`crate::schema`]).

use serde::{Deserialize, Serialize};

use crate::authority::{home_of, Home};
use crate::hrana::{Client, HranaError, HttpPost, Rows, Value};
use crate::q::Db;
use crate::units::Days;

/// The export's format; a file of another format is refused.
pub const FORMAT: &str = "azlin-turso-export-v2";
/// The largest export this code builds or reads, uncompressed. The control plane holds a few MB
/// at 100 users; an export near this means something else is wrong.
pub const MAX_EXPORT_BYTES: crate::units::ByteSize = crate::units::ByteSize::new(1 << 30);
/// Rows read per query at most; [`PAGE_BYTES`] cuts a page of big rows shorter.
pub const PAGE: usize = 500;
/// What one page may hold, as its values' stored bytes plus [`VALUE_JSON_BYTES`] for each value.
/// Hrana answers in JSON, a blob as base64 (4/3 of its bytes), so a page of this budget stays
/// well under the pinned sqld's answer limit ([`crate::release::SQLD_MAX_RESPONSE_BYTES`],
/// 10 MB); a single row above it is read alone. 500 rows of `release_blobs` (1 MiB each) were
/// 700 MB of JSON: once a release file of 8 MiB was stored, every export failed (K8-1).
pub const PAGE_BYTES: crate::units::ByteSize = crate::units::ByteSize::new(2_500_000);
/// What one value costs in Hrana's JSON besides its bytes (`{"type":"integer","value":"…"}`).
pub const VALUE_JSON_BYTES: crate::units::ByteSize = crate::units::ByteSize::new(64);
/// Where the exports go in the off-site copy, under its base URL.
pub const OFFSITE_DIR: &str = "backups/";

/// One table's rows, in rowid order, each value as hrana's typed JSON (`Value::to_json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableDump {
    pub name: String,
    pub cols: Vec<String>,
    pub rows: Vec<Vec<serde_json::Value>>,
    /// Hex BLAKE3 of the columns and rows as made: the drill compares a reload with it.
    pub blake3: String,
}

impl TableDump {
    pub fn new(name: &str, cols: Vec<String>, rows: &[Vec<Value>]) -> TableDump {
        let rows: Vec<Vec<serde_json::Value>> = rows
            .iter()
            .map(|r| r.iter().map(Value::to_json).collect())
            .collect();
        let blake3 = digest(&cols, &rows);
        TableDump {
            name: name.to_string(),
            cols,
            rows,
            blake3,
        }
    }
}

/// Hex BLAKE3 of a table's columns and rows.
pub fn digest(cols: &[String], rows: &[Vec<serde_json::Value>]) -> String {
    let bytes = serde_json::to_vec(&(cols, rows)).unwrap_or_default();
    crate::hex(blake3::hash(&bytes).as_bytes())
}

/// The whole control plane at one moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Export {
    pub format: String,
    /// The environment it was made from.
    pub env: String,
    /// Unix seconds.
    pub made_at: i64,
    pub tables: Vec<TableDump>,
}

/// `packed`, an export as its maker packed it, with the maker's key and signature in a line before
/// it. This is what gets sealed to the operator's keys: whoever knows those public keys can seal a
/// file of his own, so the seal alone says nothing about who made it.
#[must_use]
pub fn sign(packed: &[u8], key: &ed25519_dalek::SigningKey) -> Vec<u8> {
    let maker = crate::b64(key.verifying_key().as_bytes());
    let sig = crate::keys::ed::sign_b64(key, &signed_text(packed));
    let mut out = format!("{FORMAT} {maker} {sig}\n").into_bytes();
    out.extend_from_slice(packed);
    out
}

/// The public key that made `file` (a file of [`sign`]) and the packed export in it.
///
/// # Errors
/// It is no such file, or the signature does not fit.
pub fn signed_by(file: &[u8]) -> Result<(String, &[u8]), String> {
    let not_ours = || format!("this is no signed backup ({FORMAT})");
    // the line before the export: the format, a key and a signature, 200 bytes at most
    let end = file
        .iter()
        .take(256)
        .position(|b| *b == b'\n')
        .ok_or_else(not_ours)?;
    let (line, packed) = file.split_at(end);
    let packed = packed.get(1..).unwrap_or_default();
    let line = std::str::from_utf8(line).map_err(|_| not_ours())?;
    let mut words = line.split(' ');
    let (Some(FORMAT), Some(maker), Some(sig), None) =
        (words.next(), words.next(), words.next(), words.next())
    else {
        return Err(not_ours());
    };
    crate::keys::ed::verify_b64(maker, &signed_text(packed), sig)
        .map_err(|e| format!("the signature of the backup does not fit: {e}"))?;
    Ok((maker.to_string(), packed))
}

fn signed_text(packed: &[u8]) -> Vec<u8> {
    let mut text = FORMAT.as_bytes().to_vec();
    text.push(0);
    text.extend_from_slice(blake3::hash(packed).as_bytes());
    text
}

/// A table name inside double quotes, any quote in it doubled: a name read from the database
/// never becomes SQL.
pub fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Whether a table belongs in the export: SQLite's and Turso's own tables do not.
pub fn exported(name: &str) -> bool {
    !(name.starts_with("sqlite_") || name.starts_with("_litestream") || name.starts_with("libsql_"))
}

/// An environment's name is a plain word: it goes into file names.
pub fn plain_env(env: &str) -> bool {
    !env.is_empty()
        && env
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Reads every table of our schema at `now`, as made in `env`: those at the address of `db`, and those of
/// each database that has moved to an address of its own. A table that is none of ours stays out
/// ([`strange_tables`] names it): somebody else made it, and a restore could not fill it.
///
/// # Errors
/// A table could not be read, or a whole database is missing. Example: `rel` was moved with another
/// computer, and this one does not know the new address. Its export would have no release in it, and
/// nobody would see that before the day it is needed.
pub async fn read_export<H: HttpPost>(
    db: &Client<H>,
    env: &str,
    now: i64,
) -> Result<Export, HranaError> {
    let ours = crate::schema::tables();
    let mut tables = Vec::new();
    for (place, at) in db.places() {
        // while a database moves, its old rows still lie at the old address
        let here = ours
            .iter()
            .filter(|name| db.moved().of_table(name) == place);
        tables.extend(read_tables(&at, &here.cloned().collect()).await?);
    }
    tables.sort_by(|a, b| a.name.cmp(&b.name));
    has_every_database(&tables)?;
    Ok(Export {
        format: FORMAT.into(),
        env: env.to_string(),
        made_at: now,
        tables,
    })
}

/// Whether `tables` has at least one table of each database. A single table may be missing: it is new
/// in this version, and the next `schema apply` makes it. All tables of a database are never new.
fn has_every_database(tables: &[TableDump]) -> Result<(), HranaError> {
    let there = |db: Db| tables.iter().any(|t| home_of(&t.name) == Home::One(db));
    let missing: Vec<&str> = Db::ALL
        .into_iter()
        .filter(|db| !there(*db))
        .map(Db::name)
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(HranaError::Protocol(format!(
        "the export is not whole: this computer finds no table of {}. When a database was moved with another computer, this one needs its new address too, as a provider of the type turso-database",
        missing.join(", ")
    )))
}

/// The tables of an export: those of `ours` that are in `db`, by name.
pub async fn read_tables<H: HttpPost>(
    db: &Client<H>,
    ours: &std::collections::BTreeSet<String>,
) -> Result<Vec<TableDump>, HranaError> {
    let mut names = table_names(db).await?;
    names.retain(|n| ours.contains(n));
    // Every page is its own request (no stream holds one snapshot), so rows written while the
    // export runs are read in some tables and not in others. The tables are read children first:
    // a parent and its child written between two reads leave the parent in the export and the
    // child out, which names nothing missing. A child read whose parent went before the parent's
    // read (a delete) is read again: the export holds no reference the database did not hold
    // (TESTREVIEW27 backup_tests.rs:372). One the database holds itself stays as it is.
    let keys = foreign_keys(db, &names).await?;
    let order = read_order(&names, &keys);
    let mut before: Option<Vec<String>> = None;
    for _ in 0..EXPORT_TRIES {
        let mut read = std::collections::BTreeMap::new();
        for name in &order {
            read.insert(name.clone(), read_table(db, name).await?);
        }
        let missing = dangling(&keys, &read);
        if !missing.is_empty() && before.as_ref() != Some(&missing) {
            before = Some(missing);
            continue;
        }
        let mut tables = Vec::new();
        for name in &names {
            if let Some((cols, rows)) = read.remove(name) {
                tables.push(TableDump::new(name, cols, &rows));
            }
        }
        return Ok(tables);
    }
    let said = before
        .and_then(|m| m.into_iter().next())
        .unwrap_or_default();
    Err(HranaError::Protocol(format!(
        "the export is not whole: {said}, and it changed with each of {EXPORT_TRIES} reads (rows were written while it was read): run it again"
    )))
}

/// The tables of `db`, and of the databases that have moved, that are none of ours and so stay out of
/// an export, as text that is safe to show: whoever makes the export says so.
pub async fn strange_tables<H: HttpPost>(db: &Client<H>) -> Result<Vec<String>, HranaError> {
    let ours = crate::schema::tables();
    let mut strange = Vec::new();
    for (_, at) in db.places() {
        let names = table_names(&at).await?;
        let theirs = names.iter().filter(|n| exported(n) && !ours.contains(*n));
        strange.extend(theirs.map(|n| crate::scrub::visible(n)));
    }
    Ok(strange)
}

async fn table_names<H: HttpPost>(db: &Client<H>) -> Result<Vec<String>, HranaError> {
    let sql =
        "select name from sqlite_master where type = 'table' and sql is not null order by name";
    let there = db.query(sql, vec![]).await?;
    Ok(there.iter().map(|r| r.str("name")).collect())
}

/// How many times an export is read at most before it is refused for rows written while it was
/// read ([`read_export`]).
pub const EXPORT_TRIES: usize = 3;

/// One foreign key: `table`'s columns `from` name `parent`'s columns `to`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignKey {
    pub table: String,
    pub from: Vec<String>,
    pub parent: String,
    pub to: Vec<String>,
}

/// The foreign keys of `tables`, as the database declares them; one that names its parent's
/// primary key without its columns gets them.
async fn foreign_keys<H: HttpPost>(
    db: &Client<H>,
    tables: &[String],
) -> Result<Vec<ForeignKey>, HranaError> {
    let sql = "select id, \"table\" as parent, \"from\" as src, \"to\" as dst from pragma_foreign_key_list(?) order by id, seq";
    let mut out: Vec<ForeignKey> = Vec::new();
    for t in tables {
        let rows = db.query(sql, vec![Value::Text(t.clone())]).await?;
        let mut current: Option<(i64, ForeignKey)> = None;
        for r in rows.iter() {
            let id = r.i64("id");
            if current.as_ref().map(|(i, _)| *i) != Some(id) {
                out.extend(current.take().map(|(_, k)| k));
                let k = ForeignKey {
                    table: t.clone(),
                    from: Vec::new(),
                    parent: r.str("parent"),
                    to: Vec::new(),
                };
                current = Some((id, k));
            }
            if let Some((_, k)) = current.as_mut() {
                k.from.push(r.str("src"));
                k.to.push(r.opt_str("dst").unwrap_or_default());
            }
        }
        out.extend(current.map(|(_, k)| k));
    }
    for k in out.iter_mut().filter(|k| k.to.iter().any(String::is_empty)) {
        let pk = db
            .query(
                "select name from pragma_table_info(?) where pk > 0 order by pk",
                vec![Value::Text(k.parent.clone())],
            )
            .await?;
        k.to = pk.iter().map(|r| r.str("name")).collect();
    }
    Ok(out)
}

/// The order the export reads `names` in: a table before every table its foreign keys name, so
/// a parent is read after its children. Tables that name each other keep their order after the
/// rest; a table naming itself is one read.
pub fn read_order(names: &[String], keys: &[ForeignKey]) -> Vec<String> {
    let mut left: Vec<String> = names.to_vec();
    let mut out = Vec::with_capacity(left.len());
    while !left.is_empty() {
        // a table no table still to read names
        let named = |t: &String| {
            keys.iter()
                .any(|k| k.parent == *t && k.table != *t && left.contains(&k.table))
        };
        let at = left.iter().position(|t| !named(t)).unwrap_or(0);
        out.push(left.remove(at));
    }
    out
}

/// A value as a foreign key compares it: a number and its digits as text are one value (SQLite
/// compares with the parent column's affinity).
fn key_text(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::Integer(i) => Some(i.to_string()),
        Value::Float(f) if f.fract() == 0.0 && f.abs() < 9.0e15 => Some((*f as i64).to_string()),
        Value::Float(f) => Some(f.to_string()),
        Value::Text(t) => Some(t.clone()),
        Value::Blob(b) => Some(crate::hex(b)),
    }
}

/// Each foreign key of the read tables (`table` -> columns and rows) that names a row the export
/// does not have, said with the values it names, in the keys' order.
pub fn dangling(
    keys: &[ForeignKey],
    read: &std::collections::BTreeMap<String, (Vec<String>, Vec<Vec<Value>>)>,
) -> Vec<String> {
    let mut out = Vec::new();
    for k in keys {
        let (Some((ccols, crows)), Some((pcols, prows))) =
            (read.get(&k.table), read.get(&k.parent))
        else {
            continue;
        };
        let at = |cols: &[String], names: &[String]| -> Option<Vec<usize>> {
            names
                .iter()
                .map(|n| cols.iter().position(|c| c == n))
                .collect()
        };
        let (Some(from), Some(to)) = (at(ccols, &k.from), at(pcols, &k.to)) else {
            continue;
        };
        // a row names its parent only when every column of the key holds a value
        let key = |row: &[Value], idx: &[usize]| -> Option<String> {
            let parts: Option<Vec<String>> =
                idx.iter().map(|i| row.get(*i).and_then(key_text)).collect();
            parts.map(|p| p.join("\u{1f}"))
        };
        let have: std::collections::HashSet<String> =
            prows.iter().filter_map(|r| key(r, &to)).collect();
        for r in crows {
            if let Some(named) = key(r, &from).filter(|n| !have.contains(n)) {
                out.push(format!(
                    "a {} row names {} {} = {} the export does not have",
                    k.table,
                    k.parent,
                    k.to.join(", "),
                    named.replace('\u{1f}', ", ")
                ));
            }
        }
    }
    out
}

/// How many of a page's leading rows (each one's stored bytes, in order) one query reads: as
/// many as fit [`PAGE_BYTES`] with [`VALUE_JSON_BYTES`] for each of their `values`, and at least
/// one.
pub fn rows_in_page(sizes: &[u64], values: usize) -> usize {
    let framing = VALUE_JSON_BYTES.get().saturating_mul(values as u64);
    let mut used = 0u64;
    for (i, size) in sizes.iter().enumerate() {
        used = used.saturating_add(size.saturating_add(framing));
        if used > PAGE_BYTES.get() {
            return i.max(1);
        }
    }
    sizes.len()
}

/// SQL for a row's stored bytes over `cols`: a blob's length (SQLite reads only its header for
/// it), a text's bytes, a number's digits.
fn row_bytes_sql(cols: &[String]) -> String {
    if cols.is_empty() {
        return "0".into();
    }
    cols.iter()
        .map(|c| {
            let c = quote_ident(c);
            format!("coalesce(case typeof({c}) when 'text' then length(cast({c} as blob)) else length({c}) end, 0)")
        })
        .collect::<Vec<_>>()
        .join(" + ")
}

/// One table's columns and rows in rowid order, a page at a time: each page first lists the
/// next [`PAGE`] rows' sizes, then reads as many of them as fit [`PAGE_BYTES`] (K8-1).
async fn read_table<H: HttpPost>(
    db: &Client<H>,
    name: &str,
) -> Result<(Vec<String>, Vec<Vec<Value>>), HranaError> {
    let q = quote_ident(name);
    let info = db
        .query(
            "select name from pragma_table_info(?)",
            vec![Value::Text(name.to_string())],
        )
        .await?;
    let names: Vec<String> = info.iter().map(|r| r.str("name")).collect();
    let size = row_bytes_sql(&names);
    let mut cols: Vec<String> = Vec::new();
    let mut rows: Vec<Vec<Value>> = Vec::new();
    let mut after = i64::MIN;
    loop {
        let listed: Rows = db
            .query(
                &format!(
                    "select rowid, {size} from {q} where rowid > ? order by rowid limit {PAGE}"
                ),
                vec![Value::Integer(after)],
            )
            .await?;
        let sizes: Vec<(i64, u64)> = listed
            .rows
            .iter()
            .filter_map(|r| match (r.first(), r.get(1)) {
                (Some(Value::Integer(id)), Some(Value::Integer(n))) => {
                    Some((*id, u64::try_from(*n).unwrap_or(0)))
                }
                _ => None,
            })
            .collect();
        let bytes: Vec<u64> = sizes.iter().map(|(_, n)| *n).collect();
        let take = rows_in_page(&bytes, names.len().saturating_add(1));
        // the page's last rowid; none listed: an empty read that still names the columns
        let upto = take
            .checked_sub(1)
            .and_then(|i| sizes.get(i))
            .map_or(after, |(id, _)| *id);
        let page: Rows = db
            .query(
                &format!("select rowid as \"_azlin_rowid\", * from {q} where rowid > ? and rowid <= ? order by rowid"),
                vec![Value::Integer(after), Value::Integer(upto)],
            )
            .await?;
        if cols.is_empty() {
            cols = page.cols.iter().skip(1).cloned().collect();
        }
        rows.extend(
            page.rows
                .into_iter()
                .map(|r| r.into_iter().skip(1).collect()),
        );
        // the table's end: nothing more listed, or the last listed rows read
        if take == 0 || (listed.rows.len() < PAGE && take == sizes.len()) {
            return Ok((cols, rows));
        }
        // every row up to `upto` is read (or was deleted between the two queries)
        after = upto;
    }
}

/// `rows` (an export's, in hrana's typed JSON) cut into the transactions a restore writes: at
/// most [`PAGE`] rows and about [`PAGE_BYTES`] of JSON each, and at least one row.
pub fn restore_pages(rows: &[Vec<serde_json::Value>]) -> Vec<&[Vec<serde_json::Value>]> {
    let mut pages = Vec::new();
    let (mut start, mut used) = (0usize, 0u64);
    for (i, r) in rows.iter().enumerate() {
        let size = serde_json::to_vec(r).map_or(0, |b| b.len() as u64);
        if i > start && (i - start >= PAGE || used.saturating_add(size) > PAGE_BYTES.get()) {
            pages.push(&rows[start..i]);
            (start, used) = (i, 0);
        }
        used = used.saturating_add(size);
    }
    if start < rows.len() {
        pages.push(&rows[start..]);
    }
    pages
}

/// The file name of an export made at `now`.
pub fn file_name(env: &str, now: i64) -> String {
    format!("turso-{env}-{}.azlb", crate::time::ymd(now))
}

/// The day (its first second, UTC) an export of `env` named `name` was made; none for any
/// other file.
pub fn export_day(env: &str, name: &str) -> Option<i64> {
    let date = name
        .strip_prefix("turso-")?
        .strip_prefix(env)?
        .strip_prefix('-')?
        .strip_suffix(".azlb")?;
    let mut parts = date.splitn(3, '-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    // within the calendar's range before the arithmetic, which assumes it
    if !(1970..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let day = crate::time::days_from_civil(y, m, d).checked_mul(86_400)?;
    // a date that does not exist (month 13) does not come back as itself
    (crate::time::ymd(day) == date).then_some(day)
}

/// The exports of `env` among `names` older than `keep` at `now`: what a new export deletes after
/// it was put there. The newest export stays whatever its age, so a copy is never left without
/// one; another environment's exports and any other file are not touched.
pub fn expired(env: &str, names: &[String], now: i64, keep: Days) -> Vec<String> {
    let today = crate::time::day_start(now);
    let oldest_kept = today.saturating_sub(keep.secs().to_i64());
    let dated: Vec<(i64, &String)> = names
        .iter()
        .filter_map(|n| export_day(env, n).map(|d| (d, n)))
        .collect();
    let newest = dated.iter().map(|(d, _)| *d).max();
    dated
        .into_iter()
        .filter(|(d, _)| *d < oldest_kept && Some(*d) != newest)
        .map(|(_, n)| n.clone())
        .collect()
}

/// The name an upload of the export `name` goes to before it is renamed into place whole, so a
/// broken upload never stands as an export.
pub fn part_name(name: &str) -> String {
    format!("{name}.part")
}

/// What exports of `env` of a day before `now`'s left unfinished among `names`: an upload to its
/// [`part_name`] a crash or a cut connection stopped before the rename (DURABLE27 round 2: each
/// stayed in the copy for good, since [`expired`] takes exports only), and in a folder a local
/// write's staging file (`<name>.<run>.<n>.new`). What an export deletes with the expired ones;
/// today's stay: another export of today may be writing them.
pub fn stale_parts(env: &str, names: &[String], now: i64) -> Vec<String> {
    let today = crate::time::day_start(now);
    let export_of = |n: &str| -> Option<i64> {
        if let Some(e) = n.strip_suffix(".part") {
            return export_day(env, e);
        }
        let at = n.find(".azlb.")?;
        n.ends_with(".new")
            .then(|| export_day(env, &n[..at + ".azlb".len()]))
            .flatten()
    };
    names
        .iter()
        .filter(|n| export_of(n).is_some_and(|d| d < today))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// DURABLE27 round 2: an upload a crash cut off before its rename stayed in the copy for
    /// good, and a local write's staging file in its folder; an earlier day's of this
    /// environment goes, today's (an export of today may be writing it), another
    /// environment's and the exports themselves stay.
    #[test]
    fn round2_an_earlier_day_s_unfinished_export_upload_is_stale() {
        let now = crate::time::days_from_civil(2026, 10, 29) * 86_400 + 4000;
        let names: Vec<String> = [
            "turso-trial-2026-10-20.azlb.part",
            "turso-trial-2026-10-29.azlb.part",
            "turso-prod-2026-10-20.azlb.part",
            "turso-trial-2026-10-20.azlb",
            "turso-trial-2026-10-21.azlb.0123456789abcdef.0.new",
            "turso-trial-2026-10-29.azlb.0123456789abcdef.1.new",
            "notes.part",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            stale_parts("trial", &names, now),
            vec![
                "turso-trial-2026-10-20.azlb.part".to_string(),
                "turso-trial-2026-10-21.azlb.0123456789abcdef.0.new".to_string(),
            ]
        );
        assert_eq!(part_name("turso-trial-2026-10-29.azlb"), names[1]);
    }

    fn fk(table: &str, parent: &str) -> ForeignKey {
        ForeignKey {
            table: table.into(),
            from: vec!["parent".into()],
            parent: parent.into(),
            to: vec!["id".into()],
        }
    }

    /// TESTREVIEW27 (backup_tests.rs:372): a table is read before the tables its foreign keys
    /// name, so rows written between two reads never leave a read child without its parent; one
    /// naming itself or tables naming each other are read all the same.
    #[test]
    fn the_export_reads_a_table_before_the_tables_its_keys_name() {
        let names: Vec<String> = [
            "buckets",
            "drives",
            "drive_tokens",
            "access_keys",
            "a",
            "b",
            "tree",
        ]
        .iter()
        .map(|n| n.to_string())
        .collect();
        let keys = vec![
            fk("drive_tokens", "drives"),
            fk("access_keys", "buckets"),
            fk("drives", "buckets"),
            fk("a", "b"),
            fk("b", "a"),
            fk("tree", "tree"),
        ];
        let order = read_order(&names, &keys);
        let at = |t: &str| order.iter().position(|o| o == t).unwrap();
        assert_eq!(order.len(), names.len(), "{order:?}");
        assert!(at("drive_tokens") < at("drives"), "{order:?}");
        assert!(
            at("drives") < at("buckets") && at("access_keys") < at("buckets"),
            "{order:?}"
        );
    }

    /// A child naming a parent row the export lacks is said; a key holding a null names nothing;
    /// a number and its digits as text are one value, as SQLite compares them.
    #[test]
    fn a_reference_to_a_row_the_export_lacks_is_said_and_a_null_names_nothing() {
        let keys = vec![fk("child", "parent")];
        let table = |cols: &[&str], rows: Vec<Vec<Value>>| {
            (cols.iter().map(|c| c.to_string()).collect::<Vec<_>>(), rows)
        };
        let mut read = std::collections::BTreeMap::new();
        read.insert(
            "parent".to_string(),
            table(
                &["id"],
                vec![vec![Value::Integer(1)], vec![Value::Text("2".into())]],
            ),
        );
        read.insert(
            "child".to_string(),
            table(
                &["id", "parent"],
                vec![
                    vec![Value::Integer(10), Value::Integer(1)],
                    vec![Value::Integer(20), Value::Integer(2)],
                    vec![Value::Integer(30), Value::Null],
                ],
            ),
        );
        assert!(dangling(&keys, &read).is_empty());
        if let Some((_, rows)) = read.get_mut("child") {
            rows.push(vec![Value::Integer(40), Value::Integer(7)]);
        }
        let said = dangling(&keys, &read);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            said[0].contains("child") && said[0].contains("= 7"),
            "{said:?}"
        );
    }

    /// K8-1: a page of the export is cut by bytes. A page of 1 MiB blob rows (a stored release)
    /// is two rows, which as Hrana JSON (base64) stay well under sqld's 10 MB answer; small rows
    /// still come 500 to a page, a row over the budget comes alone. A restore writes them back
    /// in transactions of the same size.
    #[test]
    fn k8_1_an_export_page_is_cut_by_bytes_under_sqld_s_answer_limit() {
        let blob = crate::release::BLOB_CHUNK as u64;
        let take = rows_in_page(&[blob; PAGE], 5);
        assert_eq!(take, 2);
        let json = take as u64 * (blob.div_ceil(3) * 4 + 5 * VALUE_JSON_BYTES.get()) + 4096;
        assert!(
            json < crate::release::SQLD_MAX_RESPONSE_BYTES.to_usize() as u64 / 2,
            "{json}"
        );
        assert_eq!(rows_in_page(&[100; PAGE], 6), PAGE);
        assert_eq!(
            rows_in_page(&[20_000_000, 1], 2),
            1,
            "a row over the budget"
        );
        assert_eq!(rows_in_page(&[], 2), 0);
        let big = vec![serde_json::json!({"type": "blob", "base64": "A".repeat(1_400_000)})];
        let rows = vec![big; 9];
        let pages: Vec<usize> = restore_pages(&rows).iter().map(|p| p.len()).collect();
        assert!(pages.iter().all(|n| (1..=2).contains(n)), "{pages:?}");
        assert_eq!(pages.iter().sum::<usize>(), 9);
        let small = vec![vec![serde_json::json!({"type": "integer", "value": "1"})]; 1200];
        let pages: Vec<usize> = restore_pages(&small).iter().map(|p| p.len()).collect();
        assert_eq!(pages, [500, 500, 200]);
    }
}
