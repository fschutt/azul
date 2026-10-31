//! The export of the control database (Turso): every table's rows, typed, at one moment. The
//! server makes it every day and puts it into the off-site copy (`azinit::s3d::turso_export`,
//! B10); the operator's `azctl backup export` makes the same file by hand. Both read it here, so
//! the two are one format, and `azctl backup drill` / `restore` open either.
//!
//! The export is JSON, compressed with brotli and encrypted to the secrets repo's age recipients
//! by its maker; this module holds what both makers share: the format, the reading of the tables,
//! the file names and which old exports go.

use serde::{Deserialize, Serialize};

use crate::hrana::{Client, HranaError, HttpPost, Rows, Value};

/// The export's format; a file of another format is refused.
pub const FORMAT: &str = "azlin-turso-export-v1";
/// The largest export this code builds or reads, uncompressed. The control plane holds a few MB
/// at 100 users; an export near this means something else is wrong.
pub const MAX_EXPORT_BYTES: u64 = 1 << 30;
/// Rows read per query at most; [`PAGE_BYTES`] cuts a page of big rows shorter.
pub const PAGE: usize = 500;
/// What one page may hold, as its values' stored bytes plus [`VALUE_JSON_BYTES`] for each value.
/// Hrana answers in JSON, a blob as base64 (4/3 of its bytes), so a page of this budget stays
/// well under the pinned sqld's answer limit ([`crate::release::SQLD_MAX_RESPONSE_BYTES`],
/// 10 MB); a single row above it is read alone. 500 rows of `release_blobs` (1 MiB each) were
/// 700 MB of JSON: once a release file of 8 MiB was stored, every export failed (K8-1).
pub const PAGE_BYTES: u64 = 2_500_000;
/// What one value costs in Hrana's JSON besides its bytes (`{"type":"integer","value":"…"}`).
pub const VALUE_JSON_BYTES: u64 = 64;
/// Where the exports go in the off-site copy, under its base URL.
pub const OFFSITE_DIR: &str = "backups/";

/// One `sqlite_master` row: a table's or an index's `create` statement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaRow {
    /// `table`, `index`, `view` or `trigger`.
    pub kind: String,
    pub name: String,
    pub sql: String,
}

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
    pub schema: Vec<SchemaRow>,
    pub tables: Vec<TableDump>,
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

/// Reads every exported table of the control database `db` at `now`, as made in `env`.
pub async fn read_export<H: HttpPost>(
    db: &Client<H>,
    env: &str,
    now: i64,
) -> Result<Export, HranaError> {
    let master = db
        .query(
            "select type, name, sql from sqlite_master where sql is not null order by case type when 'table' then 0 else 1 end, name",
            vec![],
        )
        .await?;
    let mut schema = Vec::new();
    for r in master.iter() {
        let name = r.str("name");
        let table_of = r.str("type") != "table";
        if !exported(&name) || (table_of && name.starts_with("sqlite_")) {
            continue;
        }
        schema.push(SchemaRow {
            kind: r.str("type"),
            name,
            sql: r.str("sql"),
        });
    }
    let mut tables = Vec::new();
    for s in schema.iter().filter(|s| s.kind == "table") {
        let (cols, rows) = read_table(db, &s.name).await?;
        tables.push(TableDump::new(&s.name, cols, &rows));
    }
    Ok(Export {
        format: FORMAT.into(),
        env: env.to_string(),
        made_at: now,
        schema,
        tables,
    })
}

/// How many of a page's leading rows (each one's stored bytes, in order) one query reads: as
/// many as fit [`PAGE_BYTES`] with [`VALUE_JSON_BYTES`] for each of their `values`, and at least
/// one.
pub fn rows_in_page(sizes: &[u64], values: usize) -> usize {
    let framing = VALUE_JSON_BYTES.saturating_mul(values as u64);
    let mut used = 0u64;
    for (i, size) in sizes.iter().enumerate() {
        used = used.saturating_add(size.saturating_add(framing));
        if used > PAGE_BYTES {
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
        if i > start && (i - start >= PAGE || used.saturating_add(size) > PAGE_BYTES) {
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

/// The exports of `env` among `names` older than `keep_days` at `now`: what a new export deletes
/// after it was put there. The newest export stays whatever its age, so a copy is never left
/// without one; another environment's exports and any other file are not touched.
pub fn expired(env: &str, names: &[String], now: i64, keep_days: u32) -> Vec<String> {
    let today = crate::time::day_start(now);
    let oldest_kept = today.saturating_sub(i64::from(keep_days).saturating_mul(86_400));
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

#[cfg(test)]
mod tests {
    use super::*;

    /// K8-1: a page of the export is cut by bytes. A page of 1 MiB blob rows (a stored release)
    /// is two rows, which as Hrana JSON (base64) stay well under sqld's 10 MB answer; small rows
    /// still come 500 to a page, a row over the budget comes alone. A restore writes them back
    /// in transactions of the same size.
    #[test]
    fn k8_1_an_export_page_is_cut_by_bytes_under_sqld_s_answer_limit() {
        let blob = crate::release::BLOB_CHUNK as u64;
        let take = rows_in_page(&[blob; PAGE], 5);
        assert_eq!(take, 2);
        let json = take as u64 * (blob.div_ceil(3) * 4 + 5 * VALUE_JSON_BYTES) + 4096;
        assert!(
            json < crate::release::SQLD_MAX_RESPONSE_BYTES as u64 / 2,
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
