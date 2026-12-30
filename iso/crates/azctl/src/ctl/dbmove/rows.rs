//! The rows of a database on their way to an address of its own.
//!
//! The order keeps every write. Example: `rel` gets its own address.
//!
//! 1. The tables of `rel` at the address of `ctl` are closed: whoever writes there hears that `rel` has moved. The servers only read them,
//!    so they go on. The table `moved_databases` says the same, and an azctl on another computer reads it before it does anything.
//! 2. Every row is copied. No row can change in the meantime.
//! 3. `moved_databases` says that the copy is complete. From here on azctl writes at the new address.
//! 4. When every server has left the old address, the tables there are deleted.
//!
//! A run that was cut off goes on at the step that is not done yet.

use std::collections::BTreeSet;

use azlin_proto::args;
use azlin_proto::hrana::{normalize_url, Client, HttpPost, Row, Stmt, StmtKind, Value};
use azlin_proto::q::Db;

use azinit::util::now;

use super::super::{out, schema};

/// So many rows are copied at a time. A part of a release has about a megabyte, and a request takes some dozens.
const ROWS_AT_A_TIME: u32 = 20;

const SAID: &str = "select url, copied_at from moved_databases where db = ?";
const CLOSED: &str = "insert or ignore into moved_databases (db, url, closed_at) values (?, ?, ?)";
const COPIED: &str = "update moved_databases set copied_at = ? where db = ? and url = ?";

/// Where the rows of a database are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rows {
    /// At the address of `ctl`, where they are written.
    AtCtl,
    /// The old tables are closed, and the copy is not complete.
    Closed,
    /// All of them are at the new address.
    Copied,
}

/// Where the rows of `db` are, as the database at `old` says.
///
/// # Errors
/// It does not answer.
pub async fn where_are<H: HttpPost>(old: &Client<H>, db: Db) -> anyhow::Result<Rows> {
    Ok(begun(old, db)
        .await?
        .map_or(Rows::AtCtl, |begun| begun.rows))
}

/// A move that has begun.
struct Begun {
    /// The address to which it leads.
    url: String,
    rows: Rows,
}

/// The move of `db`, or none when it has not begun.
async fn begun<H: HttpPost>(old: &Client<H>, db: Db) -> anyhow::Result<Option<Begun>> {
    let said = old.query(SAID, args![db.name()]).await;
    let said = said.map_err(|e| schema::hint(e, "the databases that have moved"))?;
    let Some(row) = said.first() else {
        return Ok(None);
    };
    Ok(Some(Begun {
        url: row.text("url")?,
        rows: rows_of(&row),
    }))
}

/// What a row of `moved_databases` says about the copy.
fn rows_of(row: &Row<'_>) -> Rows {
    match row.get("copied_at") {
        Value::Integer(_) => Rows::Copied,
        Value::Null | Value::Float(_) | Value::Text(_) | Value::Blob(_) => Rows::Closed,
    }
}

fn same(a: &str, b: &str) -> bool {
    normalize_url(a) == normalize_url(b)
}

/// Closes the tables of `db` at `old` and copies every row to `new`, which lies at `url`. The answer: how many rows were copied.
///
/// # Errors
/// `new` has rows, and they are not from a run of this. Or the move leads to another address. Or one of the databases does not answer: what
/// was copied stays, and another run copies the rest.
pub async fn bring_over<A: HttpPost, B: HttpPost>(
    old: &Client<A>,
    new: &Client<B>,
    db: Db,
    url: &str,
) -> anyhow::Result<u64> {
    let begun = match begun(old, db).await? {
        Some(begun) => begun,
        None => {
            has_no_row(new, db, url).await?;
            close(old, db, url).await?;
            // read again: somebody else may have begun in the same moment, with another address
            let begun = begun(old, db).await?;
            begun.ok_or_else(|| anyhow::anyhow!("moved_databases has no row of {}", db.name()))?
        }
    };
    if !same(&begun.url, url) {
        return Err(out::err(
            out::REFUSED,
            format!(
                "{0} has moved to {1}, and this computer has the address {2} for it. No row was changed. Write the first address into ctl.toml for {0}",
                db.name(),
                azlin_proto::scrub::visible(&begun.url),
                azlin_proto::scrub::visible(url)
            ),
        ));
    }
    match begun.rows {
        Rows::Copied => return Ok(0),
        Rows::Closed | Rows::AtCtl => {}
    }
    let rows = copy_rows(old, new, db).await?;
    let said = args![now(), db.name(), begun.url];
    match old.execute(COPIED, said).await? {
        0 => Err(out::err(
            out::REFUSED,
            format!(
                "the row of {} in moved_databases was changed while its rows were copied: run the command again",
                db.name()
            ),
        )),
        _ => Ok(rows),
    }
}

/// A database that has rows of its own is not taken: nobody could say whether its row or the one at `ctl` is the right one.
async fn has_no_row<H: HttpPost>(new: &Client<H>, db: Db, url: &str) -> anyhow::Result<()> {
    for table in tables(db) {
        let rows = count_of(new, &table).await?;
        if rows > 0 {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "{table} at {url} has {rows} rows, and {} was never moved there. No row was changed. Delete that database at the provider, or give it another name",
                    db.name()
                ),
            ));
        }
    }
    Ok(())
}

/// From now on the tables of `db` at `old` take no write, and every azctl that does not know `url` stops before it does anything.
async fn close<H: HttpPost>(old: &Client<H>, db: Db, url: &str) -> anyhow::Result<()> {
    let name = db.name();
    let there = tables_in(old).await?;
    let mut all = vec![Stmt::new(CLOSED, args![name, url, now()])];
    for table in tables(db).into_iter().filter(|t| there.contains(t)) {
        for change in ["insert", "update", "delete"] {
            let sql = format!(
                "create trigger if not exists moved_{table}_{change} before {change} on {table} begin select raise(abort, '{name} has moved to an address of its own'); end"
            );
            all.push(Stmt::new(sql, vec![]));
        }
    }
    old.transaction(&all).await?;
    Ok(())
}

/// Copies every row of the tables of `db`. A row that is there already is from a run that was cut off.
///
/// Two people may run the command at the same time. When the other one is done first, this one stops: a row that he deletes at the new
/// address does not come back.
async fn copy_rows<A: HttpPost, B: HttpPost>(
    from: &Client<A>,
    to: &Client<B>,
    db: Db,
) -> anyhow::Result<u64> {
    let mut copied = 0;
    let there = tables_in(from).await?;
    for table in tables(db).into_iter().filter(|t| there.contains(t)) {
        let read = format!(
            "select rowid as copied_rowid, * from {table} where rowid > ? order by rowid limit ?"
        );
        let mut last = i64::MIN;
        loop {
            let page = from
                .query(&read, args![last, ROWS_AT_A_TIME])
                .await
                .map_err(|e| schema::hint(e, &table))?;
            let mut rows = Vec::new();
            for row in page.iter() {
                last = row.int("copied_rowid")?;
                rows.push(insert(&table, row.cols, row.values)?);
            }
            if rows.is_empty() {
                break;
            }
            if where_are(from, db).await? == Rows::Copied {
                return Ok(copied);
            }
            let written = to.transaction(&rows).await?;
            copied += written.iter().map(|w| w.affected_rows).sum::<u64>();
        }
    }
    Ok(copied)
}

/// The statement that puts one row of a page into the other database. The first column of the page is the number of the row, which is only
/// for the order.
fn insert(table: &str, cols: &[String], values: &[Value]) -> anyhow::Result<Stmt> {
    let (Some((_, cols)), Some((_, values))) = (cols.split_first(), values.split_first()) else {
        anyhow::bail!("{table}: a row without columns");
    };
    let names: Vec<String> = cols.iter().map(|col| format!("\"{col}\"")).collect();
    let places = vec!["?"; values.len()].join(", ");
    let sql = format!(
        "insert or ignore into {table} ({}) values ({places})",
        names.join(", ")
    );
    Ok(Stmt::new(sql, values.to_vec()))
}

/// What was deleted at the old place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Dropped {
    /// None, when a run before has deleted them.
    pub tables: usize,
    pub rows: i64,
}

/// Deletes the tables of `db` in `old`.
///
/// The tables go and not only their rows: a program that still asks at the old place hears "no such table", and not that there is no
/// release.
///
/// # Errors
/// The copy is not complete: the tables stay.
pub async fn drop_tables<H: HttpPost>(old: &Client<H>, db: Db) -> anyhow::Result<Dropped> {
    match where_are(old, db).await? {
        Rows::Copied => {}
        Rows::AtCtl | Rows::Closed => {
            return Err(out::err(
                out::REFUSED,
                format!(
                    "the rows of {} are not all at the new address: the tables at the address of ctl stay",
                    db.name()
                ),
            ));
        }
    }
    let mut dropped = Dropped::default();
    let there = tables_in(old).await?;
    // the rows that name others go before the ones that they name
    for table in tables(db).into_iter().rev().filter(|t| there.contains(t)) {
        dropped.rows += count_of(old, &table).await?;
        old.execute(&format!("drop table {table}"), vec![]).await?;
        dropped.tables += 1;
    }
    Ok(dropped)
}

/// The tables of `db`, and those that name rows of others last: `images` comes before `image_sigs`.
fn tables(db: Db) -> Vec<String> {
    azlin_proto::hrana::split_sql(azlin_proto::schema::own_sql(db))
        .iter()
        .filter_map(|statement| azlin_proto::hrana::table_of(statement))
        .collect()
}

/// The names of the tables that `client` has. A run that was cut off has deleted some already.
async fn tables_in<H: HttpPost>(client: &Client<H>) -> anyhow::Result<BTreeSet<String>> {
    let sql = "select name from sqlite_master where type = 'table'";
    let rows = client.query(sql, vec![]).await?;
    let names: Result<_, _> = rows.iter().map(|row| row.text("name")).collect();
    Ok(names?)
}

async fn count_of<H: HttpPost>(client: &Client<H>, table: &str) -> anyhow::Result<i64> {
    let sql = format!("select count(*) as n from {table}");
    let rows = client.query(&sql, vec![]).await;
    let rows = rows.map_err(|e| schema::hint(e, table))?;
    let first = rows
        .first()
        .ok_or_else(|| anyhow::anyhow!("a count without a row"))?;
    Ok(first.int("n")?)
}

/// Why an azctl does not use a database that was moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// It looks at another address.
    NotKnown,
    /// It has the address, and only a part of the rows is there. *Example:* somebody has written the address into ctl.toml by hand, and the
    /// move was cut off.
    HalfCopied,
}

/// A database that was moved, and that the asking azctl does not use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Elsewhere {
    /// Its name as the row has it: a later azctl may have moved a database that this one does not know.
    pub db: String,
    pub url: String,
    pub why: Why,
}

/// The databases that were moved and that `client` looks for at another address, for example because another computer has moved them, or
/// that are not all there yet. `but`: the one that the caller is about to move or to find.
///
/// # Errors
/// The database does not answer.
pub async fn elsewhere<H: HttpPost>(
    client: &Client<H>,
    but: Option<Db>,
) -> Result<Vec<Elsewhere>, azlin_proto::hrana::HranaError> {
    let sql = "select db, url, copied_at from moved_databases order by db limit 20";
    let rows = match client.query(sql, vec![]).await {
        Ok(rows) => rows,
        // the move makes this table before it does anything else, so without the table there was no move
        Err(e) if e.kind() == Some(StmtKind::NoSuchTable) => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut found = Vec::new();
    for row in rows.iter() {
        let (name, url) = (row.str("db"), row.str("url"));
        let db = Db::ALL.into_iter().find(|db| db.name() == name);
        if db.is_some() && db == but {
            continue;
        }
        let place = db.and_then(|db| client.moved().get(db));
        let why = match (
            place.is_some_and(|place| same(place.url(), &url)),
            rows_of(&row),
        ) {
            (true, Rows::Copied) => continue,
            (true, Rows::Closed | Rows::AtCtl) => Why::HalfCopied,
            (false, Rows::Copied | Rows::Closed | Rows::AtCtl) => Why::NotKnown,
        };
        found.push(Elsewhere { db: name, url, why });
    }
    Ok(found)
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
