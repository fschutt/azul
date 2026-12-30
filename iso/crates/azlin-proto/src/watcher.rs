//! The watcher: reads the control database (Turso), runs the
//! alert rules of [`crate::alerts`], keeps one open page per alert in the `pages` table, and builds
//! `status.json`. The Cloudflare Worker runs it every 5 minutes; `azctl watch` runs the same code
//! natively (once, or in a loop) and the chaos suite checks it.
//!
//! Delivery (Discord, the second channel, the healthchecks.io ping) is the host's job: [`run_once`]
//! returns the notices to send, the host sends them and calls [`mark_sent`] with the ones a channel
//! took. A notice no channel took stays due and goes out on a later run.

use std::collections::HashMap;

use azlin_contract::silent;
use serde_json::{json, Value};

use crate::alerts::{self, Alert, Mark, Mute, Notice, PageRow, Problem, Step};
use crate::args;
use crate::control::rows::{row_block, row_node, row_status};
use crate::control::{Block, Count, Node, NodeStatus};
use crate::events::{EventClass, EventKind};
use crate::hrana::{Client, HranaError, HttpPost, Row, Rows, Stmt};
use crate::paging::{self, BlockHealth, HEARTBEAT_DOWN_SECS};

/// Whether a node whose last report is `age` seconds old is silent. The rule is that of the apps, [`azlin_contract::silent`];
/// here the sign of life is the report in the database.
///
/// `None`: it never reported. A negative age: its clock runs ahead of the one that is read here.
#[must_use]
pub fn is_silent(age: Option<i64>, limit: crate::units::Secs) -> bool {
    let limit = std::time::Duration::from_secs(limit.get());
    match silent::voice(silent::LastSign::from_age(age), limit) {
        silent::Voice::Silent => true,
        silent::Voice::Heard => false,
    }
}

/// What one run did and what it wants sent.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    /// The alerts that opened a page in this run.
    pub opened: Vec<Alert>,
    /// The keys of the pages this run resolved.
    pub resolved: Vec<String>,
    /// The alerts whose pages stay open from earlier runs.
    pub open: Vec<Alert>,
    /// What to send now, within the rate limit; the host calls [`mark_sent`] with what went out.
    pub notices: Vec<Notice>,
    /// Notices that wait for a later run (the rate limit).
    pub held: usize,
    /// What the run noticed without stopping: a table or column the database lacks, the marks, the
    /// watcher's own status row (each [`alerts::ProblemKind::Blind`]: a rule could not look), and the
    /// states of nodes and rows that a working cluster is in (each [`alerts::ProblemKind::Note`]: a node
    /// that reports no count, a boot row nothing vouches for). The host logs each; only the blind ones
    /// make the dead-man switch hear "failed" ([`Self::healthy`]).
    pub problems: Vec<Problem>,
    /// The status page's document (`/status.json`).
    pub status: Value,
}

impl Outcome {
    /// Whether the dead-man switch hears "fine" (its ping) rather than "failed" (`/fail`), after
    /// the host delivered `sent` of [`Self::notices`]: every due notice went out and no rule was blind.
    ///
    /// `/fail` means the watcher is blind; a node that is down is a PAGE, never a `/fail`
    /// (X-DELTA-NODE6-1): a `/fail` that stands for as long as one node stays dead is no signal any more
    /// when the watcher dies too (healthchecks.io notifies on the change of state, and the check is down
    /// already). A [`alerts::ProblemKind::Note`] stays on [`Self::problems`] for `azctl watch` and the
    /// Worker's log.
    pub fn healthy(&self, sent: usize) -> bool {
        sent == self.notices.len() && !self.problems.iter().any(Problem::is_blind)
    }
}

/// Resolved pages this recent count for the dedup windows (the longest is a day) and the hourly
/// notice count; a week is read, with room to spare.
const PAGES_LOOKBACK_SECS: i64 = 8 * 86_400;
/// Expired mutes are deleted this long after they ended (AzCtl shows the recent ones).
const MUTES_KEPT_SECS: i64 = 7 * 86_400;

/// The events the rules read, the newest per node and kind of the last day. The index
/// `node_events_kind_at` keeps the rows Turso reads to these kinds. `disk_full` counts only at
/// error level, the metadata disk's (`meta-disk-full`): a data disk's is a warning.
/// Every bucket move's write freeze knob with its bucket's row's block: `bucket, value, block_id`
/// (`move-sweep-pending`, `move-frozen`; the knob is `bucket_move_freeze:<bucket>`).
pub const MOVES_SQL: &str = "select substr(c.key, 20) as bucket, c.value as value, b.block_id as block_id from node_config c join buckets b on b.name = substr(c.key, 20) where c.key like 'bucket_move_freeze:%'";
/// The edge cache's key of a status page request (ENTERPRISE27 n14): its URL without the query
/// and the fragment, so `?x=1` cannot make every hit miss the cache and read Turso.
pub fn status_cache_key(url: &str) -> String {
    let end = url.find(['?', '#']).unwrap_or(url.len());
    url.get(..end).unwrap_or(url).to_string()
}

/// The body of the watcher's token's mint at Turso's Platform API (ARCH27 C41): the watcher's own
/// token reaches the tables [`crate::authority::TABLES`] gives the watcher role and nothing else - its
/// rules' facts, the status page's, the CT check's domains and our certificates to read; its pages
/// and marks, the mutes and silences it ends, its own service row, the CT check's state and findings to
/// write - never the drives' tokens, the payment side's books or the schema. Generated from the
/// matrix since RF19 step 2 (the lists `WATCHER_READS` and `WATCHER_WRITES` it came from are gone: a
/// grant changes in `authority.rs` only). A local environment's seed mints its token with the same
/// rules as a claim, which the local stand-in holds it to.
pub fn watcher_permissions() -> Value {
    crate::authority::watcher_permissions()
}

/// When the newest page of a key (the daily report's) was delivered. Not when it opened: a page
/// that opened and was not delivered (every channel failed) stays wanted until it is, so the day's
/// notice is tried again on every run (REVIEW28 P2-5: the opening made the page unwanted and the next
/// run resolved it unsent).
pub const DAILY_SQL: &str =
    "select max(delivered_at) as at from pages where kind = ? and delivered_at is not null";

/// Each block's S3 samples over the window: requests, server errors, the lowest p99 and how many.
/// A sample stamped later than now plus the clock-ahead bound is no sample of the window: its
/// leader's clock ran ahead, and its errors would stay in the window past the fault by the skew.
/// (Nodes stamp `at` with the control database's clock now; this bound guards the rows of a release
/// before that, and at the time of the read only: REVIEW28 P2-7.)
pub const S3_SQL: &str = "select block_id, sum(requests) as requests, sum(errors) as errors, min(p99_ms) as p99_min, count(p99_ms) as samples from block_stats where at > ? and at <= ? group by block_id";

/// The event kinds a node's facts read (their newest time opens a page): the [`EventKind`]s of
/// class `Paged`, one list for the query that reads them and the facts that take them
/// (TESTREVIEW27 every_event_kind_the_facts_read_is_in_events_sql: two hand-kept lists).
pub fn paged_event_kinds() -> Vec<&'static str> {
    EventKind::of_class(EventClass::Paged)
}

/// When a row a node reported counts as written, for the watcher's windows: the control database's
/// own stamp of it (`received_at`, REVIEW28 B2-7), else the node's `at` for a row from before the
/// column. A node stamps `at` with its own clock, and a clock hours ahead kept a paged event
/// "recent" for the skew and a day beyond the fault, one hours behind hid it; the receipt is on the
/// database's clock whatever the node's says.
///
/// Public, so the readers that age or order what a node reported (azctl's events feed, daily report,
/// disks and trace, the token server's fill trend and its retention) say it the same way, and not by
/// the node's `at` (X-DELTA-SCHEMA-MONEY2-22).
pub const SEEN_AT: &str = "coalesce(received_at, at)";
/// [`SEEN_AT`] of a `node_boot` row, whose node stamp is `updated_at`.
pub const SEEN_UPDATED: &str = "coalesce(received_at, updated_at)";
/// [`SEEN_AT`] of a `node_logs` chunk, whose node stamp is `last_at` (its last line).
pub const SEEN_LAST: &str = "coalesce(received_at, last_at)";

/// The newest event of each [`paged_event_kinds`] kind per node in the window `? < seen <= ?` ([`SEEN_AT`]),
/// and the kinds paged at error level only (the metadata disk's `disk_full`; a data disk's is a
/// warning, no page). A row from a node of a release before the receipts is judged by its own stamp:
/// one stamped later than now plus the clock-ahead bound is from a node whose clock runs ahead, and
/// would keep its page open for the skew and a day beyond the fault, as it kept the S3 samples
/// ([`S3_SQL`], REVIEW28 B2-7); the node whose clock it is has the `time-sync` page.
pub fn events_sql() -> String {
    let quoted = |ks: Vec<&str>| {
        ks.iter()
            .map(|k| format!("'{k}'"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "select node_id, kind, max({SEEN_AT}) as at from node_events where (kind in ({}) or (kind in ({}) and level = 'error')) and {SEEN_AT} > ? and {SEEN_AT} <= ? group by node_id, kind",
        quoted(paged_event_kinds()),
        quoted(EventKind::of_class(EventClass::PagedAtError))
    )
}
/// The newest boot of every node, on the control database's clock (REVIEW28 B2-7): the newest is the
/// one whose row was received last, `updated_at` is the receipt, and `started_at` is the receipt less the
/// span the node's own clock measured between the boot's start and its last update (a node whose clock
/// was set after the boot began has that span wrong, as before; one whose clock runs hours off has
/// it right). A row from before the receipts reads as its node's stamps.
const BOOTS_SQL: &str = "select b.node_id as node_id, b.boot_id as boot_id, coalesce(b.received_at, b.updated_at) - (b.updated_at - b.started_at) as started_at, coalesce(b.received_at, b.updated_at) as updated_at, b.phase as phase, b.release as release, b.upgrade as upgrade, b.clock_ok as clock_ok, b.dropped as dropped from node_boot b join (select node_id, max(coalesce(received_at, updated_at)) as u from node_boot group by node_id) m on m.node_id = b.node_id and m.u = coalesce(b.received_at, b.updated_at)";
/// Per node, the newest boot of the window that rolled its own release back: init writes
/// `rollback:<its own release>` when that release crash-looped.
pub fn crashes_sql() -> String {
    format!(
        "select node_id, max({SEEN_UPDATED}) as at from node_boot where {SEEN_UPDATED} > ? and upgrade = '{}' || release group by node_id",
        crate::upgrade_mark::ROLLBACK
    )
}
/// The pages the alerts look at: the open ones and the recently resolved ones.
const PAGES_SQL: &str = "select * from pages where resolved_at is null or resolved_at > ?";

/// The rows of `sql`, none when the table or a column does not exist yet (an older database).
/// The run goes on, but the rules that read those rows are blind, so `missing` gets a problem about
/// `table` that says so, with SQLite's message (it names the table or column).
async fn rows_or_none<H: HttpPost>(
    db: &Client<H>,
    table: &'static str,
    sql: &str,
    args: Vec<crate::hrana::Value>,
    missing: &mut Vec<Problem>,
) -> Result<Rows, HranaError> {
    match db.query(sql, args).await {
        Ok(r) => Ok(r),
        Err(e) if e.is_schema_gap() => {
            missing.push(Problem::of(
                table,
                format!("{e}: the rules that read it see nothing (`azctl schema apply`)"),
            ));
            Ok(Default::default())
        }
        Err(e) => Err(e),
    }
}

/// [`rows_or_none`] of a COUNT: it answers one row whenever its table reads, so none is a count nobody
/// read - said as a problem of the run, never taken for 0 (X-AR3-ND2: an unread count resolved the
/// pages that stood on it).
async fn count_or_none<H: HttpPost>(
    db: &Client<H>,
    table: &'static str,
    sql: &str,
    args: Vec<crate::hrana::Value>,
    missing: &mut Vec<Problem>,
) -> Result<Rows, HranaError> {
    let before = missing.len();
    let rows = rows_or_none(db, table, sql, args, missing).await?;
    if rows.rows.is_empty() && missing.len() == before {
        missing.push(Problem::of(
            table,
            format!("{table}: a count answered no row: the rule that reads it is blind"),
        ));
    }
    Ok(rows)
}

/// Runs `stmts`; a table or column an older database lacks is a problem to report, not a failed
/// run.
async fn execute_or_note<H: HttpPost>(
    db: &Client<H>,
    stmts: &[Stmt],
    what: &str,
    problems: &mut Vec<Problem>,
) -> Result<(), HranaError> {
    if stmts.is_empty() {
        return Ok(());
    }
    match db.execute_many(stmts).await {
        Ok(_) => Ok(()),
        // the statements are a pipeline: its failure is a `Partial` that `is_schema_gap` sees
        // through (REVIEW28 X-AR3-NA1, X-AR3-NA3)
        Err(e) if e.is_schema_gap() => {
            problems.push(Problem::blind(format!(
                "{what}: {e} (`azctl schema apply`)"
            )));
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// A run that failed after it had noted what it could not look at (X-AR3-ND5): the error, and the
/// problems the run had gathered, which died with the `Err` before. Its `Display` is the error's, then
/// the problems, so the hosts that print the error say both.
#[derive(Debug)]
pub struct RunError {
    /// What failed.
    pub source: HranaError,
    /// What the run had noted before it failed.
    pub problems: Vec<Problem>,
}

impl RunError {
    fn of(source: HranaError, problems: &[Problem]) -> RunError {
        RunError {
            source,
            problems: problems.to_vec(),
        }
    }
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.source)?;
        if !self.problems.is_empty() {
            let texts: Vec<&str> = self.problems.iter().map(|p| p.text.as_str()).collect();
            write!(
                f,
                " (the run had noted {} problem(s): {})",
                texts.len(),
                texts.join("; ")
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for RunError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

// ---- the alerts' view of the control tables -----------------------------------------------------

/// The rows one watcher run reads ([`read_tables`]), each set possibly empty (a table or a column
/// an older database lacks reads as no rows).
#[derive(Debug, Clone, Default)]
pub struct Tables {
    /// `select * from blocks`.
    pub blocks: Rows,
    /// `select * from nodes`.
    pub nodes: Rows,
    /// `select * from node_status`, with the `conditions` column once the schema has it, and the
    /// control database's clock at the read as `db_now` ([`crate::control::DB_NOW_SQL`]): a
    /// heartbeat's age is read on that clock (ARCH27 K8-9).
    pub status: Rows,
    /// `disk_health` rows of the last three hours: `node_id, disk, pending, reallocated`.
    pub smart: Rows,
    /// The newest event per node and kind of the last day, for the kinds the rules read:
    /// `node_id, kind, at`.
    pub events: Rows,
    /// The newest `node_boot` row of every node.
    pub boots: Rows,
    /// Per node, the newest boot of the last day that rolled its own release back: `node_id, at`.
    pub crashes: Rows,
    /// `block_id, not_after` of every block's certificate.
    pub certs: Rows,
    /// `node_id, not_after` of every node's own certificate.
    pub own_certs: Rows,
    /// `node_id, phase, attempts` of every node's renewal order.
    pub renewals: Rows,
    /// `block_id, epoch` of every unexpired sealed block secret (a block without one: a null epoch).
    pub sealed: Rows,
    /// `id, token_until, delivered`: per node, its own report of its token and the newest one
    /// sealed for it.
    pub tokens: Rows,
    /// `n`: the token server's error events of the last hour.
    pub errors: Rows,
    /// `service, reported_at, token_until` of the control plane's services.
    pub service: Rows,
    /// `at, failed_at`: the storage canary's newest round and its newest round with damage.
    pub canary: Rows,
    /// `at, growth, fill, closed` of the token server's capacity status (one row, or none).
    pub capacity: Rows,
    /// `n`: unexpired certificates for our names in the CT logs that are not ours (`ct_certs`).
    pub ct: Rows,
    /// `n`: the SEPA returns and chargebacks of the last 30 days without a decision.
    pub reversals: Rows,
    /// `n, oldest_at, newest`: the late payments no refund or decision has answered, the day the oldest was booked and
    /// the id of the newest ([`crate::payment_events::unhandled_late_stmt`]); one row whenever the table reads, none
    /// when it did not (a problem of the run).
    pub late: Rows,
    /// `at`: the newest daily export of the control database that went off site (an info
    /// `backup_export` event of an export node).
    pub exported: Rows,
    /// `value` of node_config's [`EXPORT_NODES_KEY`]: the nodes that make the export.
    pub export_nodes: Rows,
    /// `at`: the newest [`OPERATOR_CREDENTIAL_EVENT`] of the last hour (azctl made access to a
    /// customer's bucket in live).
    pub credentials: Rows,
    /// `at`: the newest [`RESTORE_UNREPORTED_EVENT`] of the last day (the token server's tick found restore requests nobody reported on).
    pub unreported: Rows,
    /// `bucket, value, block_id`: every bucket move's freeze knob and its bucket row's block.
    pub moves: Rows,
    /// `block_id, requests, errors, p99_min, samples`: each block's `block_stats` samples over
    /// [`alerts::S3_WINDOW_SECS`] (M39).
    pub s3: Rows,
    /// `at`: when the newest `daily-report` page was delivered (n19).
    pub daily: Rows,
    /// The reads that found a table or column missing; [`run_once`] reports them as problems.
    pub missing: Vec<Problem>,
}

/// What the block health and the status page need.
async fn read_health_tables<H: HttpPost>(
    db: &Client<H>,
    now: i64,
    missing: &mut Vec<Problem>,
) -> Result<Tables, HranaError> {
    let events = rows_or_none(
        db,
        "node_events",
        &events_sql(),
        args![
            now - alerts::EVENT_WINDOW_SECS.to_i64(),
            now + alerts::CLOCK_AHEAD_SECS.to_i64()
        ],
        missing,
    )
    .await?;
    Ok(Tables {
        blocks: db.query("select * from blocks order by id", vec![]).await?,
        nodes: db
            .query("select * from nodes order by block_id, slot", vec![])
            .await?,
        status: db
            .query(
                &format!(
                    "select *, {} as db_now from node_status",
                    crate::control::DB_NOW_SQL
                ),
                vec![],
            )
            .await?,
        // SMART warnings: pending or reallocated sectors growing over the last hourly samples
        smart: db
            .query(
                &format!("select node_id, disk, pending, reallocated from disk_health where {SEEN_AT} > ? order by {SEEN_AT}"),
                args![now - 3 * 3600],
            )
            .await?,
        events,
        ..Default::default()
    })
}

/// Everything the rules read at `now`.
pub async fn read_tables<H: HttpPost>(db: &Client<H>, now: i64) -> Result<Tables, HranaError> {
    let mut missing = Vec::new();
    let at = crate::units::UnixSecs::<crate::units::WorkerClock>::new(now);
    let mut t = read_tables_noting(db, at, &mut missing).await?;
    t.missing = missing;
    Ok(t)
}

/// [`read_tables`] that leaves the problems it met in `m`, even when a read fails on the way: a run that
/// fails keeps what it had noted (X-AR3-ND5). The tables it returns carry none themselves.
async fn read_tables_noting<H: HttpPost>(
    db: &Client<H>,
    at: crate::units::UnixSecs<crate::units::WorkerClock>,
    m: &mut Vec<Problem>,
) -> Result<Tables, HranaError> {
    let now = at.get();
    let mut t = read_health_tables(db, now, m).await?;
    t.boots = rows_or_none(db, "node_boot", BOOTS_SQL, vec![], m).await?;
    t.crashes = rows_or_none(
        db,
        "node_boot",
        &crashes_sql(),
        args![now - alerts::EVENT_WINDOW_SECS.to_i64()],
        m,
    )
    .await?;
    let sql = "select block_id, not_after from tls_certs";
    t.certs = rows_or_none(db, "tls_certs", sql, vec![], m).await?;
    let sql = "select node_id, not_after from tls_node_certs";
    t.own_certs = rows_or_none(db, "tls_node_certs", sql, vec![], m).await?;
    let sql = "select node_id, phase, attempts from acme_orders";
    t.renewals = rows_or_none(db, "acme_orders", sql, vec![], m).await?;
    let sql = "select b.id as block_id, s.epoch as epoch from blocks b left join block_secrets s on s.block_id = b.id and s.not_after > ? order by b.id";
    t.sealed = rows_or_none(db, "block_secrets", sql, args![now], m).await?;
    // the node's own report of its token (node_status.token_until), else the newest delivered
    let sql = "select n.id as id, s.token_until as token_until, (select max(t.not_after) from node_tokens t where t.node_id = n.id) as delivered from nodes n left join node_status s on s.node_id = n.id";
    t.tokens = match rows_or_none(db, "node_status", sql, vec![], m).await? {
        r if r.cols.is_empty() => {
            let older = "select n.id as id, (select max(t.not_after) from node_tokens t where t.node_id = n.id) as delivered from nodes n";
            rows_or_none(db, "node_tokens", older, vec![], m).await?
        }
        r => r,
    };
    let sql =
        "select count(*) as n from node_events where node_id = 0 and level = 'error' and at > ?";
    let since = now - alerts::SERVER_ERRORS_SECS.to_i64();
    t.errors = count_or_none(db, "node_events", sql, args![since], m).await?;
    let sql = "select service, reported_at, token_until from service_status";
    t.service = rows_or_none(db, "service_status", sql, vec![], m).await?;
    let sql = format!(
        "select max({SEEN_AT}) as at, max(case when ok = 0 then {SEEN_AT} end) as failed_at from canary_runs"
    );
    t.canary = rows_or_none(db, "canary_runs", &sql, vec![], m).await?;
    // the token server's capacity gate and alerts (its tick writes the one row)
    let sql = "select at, growth, fill, closed from capacity_status where id = 1";
    t.capacity = rows_or_none(db, "capacity_status", sql, vec![], m).await?;
    let sql = "select count(*) as n from ct_certs where known = 0 and not_after > ?";
    t.ct = count_or_none(db, "ct_certs", sql, args![now], m).await?;
    // the payment side's reversals waiting for the operator (`azctl payments accept` / `stop-mandate`)
    let sql = "select count(*) as n from payment_events where kind in ('sepa_return', 'chargeback') and (action is null or action = '') and at >= ?";
    let since = now - alerts::REVERSALS_WINDOW_SECS.to_i64();
    t.reversals = count_or_none(db, "payment_events", sql, args![since], m).await?;
    // money taken for a checkout that cannot be served and not refunded yet (X-AR3-M1)
    let late = crate::payment_events::unhandled_late_stmt();
    t.late = count_or_none(db, "payment_events", &late.sql, late.args, m).await?;
    // the control database's daily export (B10): its newest success, and whether a node makes it
    let sql = format!(
        "select max({SEEN_AT}) as at from node_events where kind = 'backup_export' and level = 'info'"
    );
    debug_assert_eq!(EventKind::BackupExport.as_str(), "backup_export");
    t.exported = rows_or_none(db, "node_events", &sql, vec![], m).await?;
    let sql = "select value from node_config where key = ?";
    t.export_nodes = rows_or_none(db, "node_config", sql, args![EXPORT_NODES_KEY], m).await?;
    // an operator's grant on a customer's bucket in live (azctl's event beside its audit row)
    let sql = "select max(at) as at from node_events where node_id = 0 and kind = ? and at > ?";
    let since = now - alerts::OPERATOR_CREDENTIAL_WINDOW_SECS.to_i64();
    t.credentials = rows_or_none(
        db,
        "node_events",
        sql,
        args![OPERATOR_CREDENTIAL_EVENT, since],
        m,
    )
    .await?;
    // restore requests nobody reported on (the token server's tick: ARCH29 9.11.5, R14)
    let sql = "select max(at) as at from node_events where node_id = 0 and kind = ? and at > ?";
    let since = now.saturating_sub(alerts::RESTORE_UNREPORTED_WINDOW_SECS.to_i64());
    t.unreported = rows_or_none(
        db,
        "node_events",
        sql,
        args![RESTORE_UNREPORTED_EVENT, since],
        m,
    )
    .await?;
    // the bucket moves left unfinished: a sweep pending, a freeze that outlived its move
    t.moves = rows_or_none(db, "node_config", MOVES_SQL, vec![], m).await?;
    // what the blocks' customers saw (M39): the leaders' 5-minute samples of the window
    t.s3 = rows_or_none(
        db,
        "block_stats",
        S3_SQL,
        args![
            now - alerts::S3_WINDOW_SECS.to_i64(),
            now + alerts::CLOCK_AHEAD_SECS.to_i64()
        ],
        m,
    )
    .await?;
    // the watcher's own daily-report notice: once a day (n19)
    let key = alerts::Class::DailyReport.id();
    t.daily = rows_or_none(db, "pages", DAILY_SQL, args![key], m).await?;
    Ok(t)
}

/// When the control database last went off site, as `backup-stale` reads it: none while no node
/// is named to export it (`export_nodes`: node_config's value), else its newest success, 0 when
/// none is on record (the events of the last 3 days are kept).
pub fn turso_export_at(export_nodes: Option<&str>, newest: Option<i64>) -> Option<i64> {
    let named = export_nodes.is_some_and(|v| {
        v.split(',')
            .any(|x| x.trim().parse::<i64>().is_ok_and(|id| id > 0))
    });
    named.then(|| newest.unwrap_or(0))
}

/// The nodes whose reported conditions do not read (K5): each is a NOTE of the run, never a `/fail`. The text is the
/// NODE's: any node token can write any node's row, so a hostile or a broken text must not hold the dead-man switch at
/// `/fail` for as long as it likes, which would announce nothing of a watcher that dies later (X-DELTA-NODE8-3). The
/// node's firewall, time, DNS and control-age rules look at its default conditions meanwhile, as `facts_from` does. A
/// conditions text that is no JSON object or is over its bound is a broken or a hostile row, not a release the watcher
/// is older than: the reader skips unknown fields. Only a table the watcher cannot read is blind.
pub fn conditions_problems(t: &Tables) -> Vec<Problem> {
    t.status
        .iter()
        .filter_map(|r| {
            let text = r.opt_str("conditions")?;
            match alerts::NodeConditions::parse(&text) {
                crate::outcome::Read::Failed(e) => Some(Problem::note(format!(
                    "node {}: its conditions do not read ({e}): its condition rules look at its default conditions",
                    r.i64("node_id")
                ))),
                crate::outcome::Read::Found(_) | crate::outcome::Read::Absent => None,
            }
        })
        .collect()
}

/// The facts of `t` at `now`; `watcher_token_until` is when the watcher's own Turso token ends.
pub fn facts_from(
    t: &Tables,
    now: i64,
    down_secs: crate::units::Secs,
    watcher_token_until: Option<i64>,
) -> alerts::Facts {
    let blocks: Vec<Block> = t.blocks.iter().map(row_block).collect();
    let nodes: Vec<Node> = t.nodes.iter().map(row_node).collect();
    // a disk warns when its pending or reallocated sectors grew over the samples, or any are
    // pending
    let mut warn: HashMap<(i64, String), (i64, i64, bool)> = HashMap::new();
    for r in t.smart.iter() {
        let (p, re) = (
            r.opt_i64("pending").unwrap_or(0),
            r.opt_i64("reallocated").unwrap_or(0),
        );
        let e = warn
            .entry((r.i64("node_id"), r.str("disk")))
            .or_insert((p, re, false));
        if p > e.0 || re > e.1 || p > 0 {
            e.2 = true;
        }
        e.0 = p;
        e.1 = re;
    }
    let event_at = |node: i64, kind: &str| {
        t.events
            .iter()
            .filter(|r| r.i64("node_id") == node && r.str("kind") == kind)
            .filter_map(|r| r.opt_i64("at"))
            .max()
    };
    let newest_boot = |node: i64| {
        t.boots
            .iter()
            .filter(|r| r.i64("node_id") == node)
            .map(|r| alerts::BootFacts {
                boot_id: r.str("boot_id"),
                started_at: r.i64("started_at"),
                updated_at: r.i64("updated_at"),
                phase: r.str("phase"),
                release: r.str("release"),
                upgrade: r.opt_str("upgrade"),
                clock_ok: r.bool("clock_ok"),
                dropped: r.i64("dropped"),
            })
            // two rows of one update time: the boot that started last
            .max_by_key(|b| (b.updated_at, b.started_at))
    };
    let crash_at = |node: i64| {
        t.crashes
            .iter()
            .filter(|r| r.i64("node_id") == node)
            .filter_map(|r| r.opt_i64("at"))
            .max()
    };
    let own_cert_until = |node: i64| {
        t.own_certs
            .iter()
            .find(|r| r.i64("node_id") == node)
            .and_then(|r| r.opt_i64("not_after"))
    };
    let renewal_failing = |node: i64| {
        t.renewals.iter().any(|r| {
            r.i64("node_id") == node
                && (r.str("phase") == "failed"
                    || r.i64("attempts") >= alerts::RENEWAL_FAILING_ATTEMPTS)
        })
    };
    let token_until = |node: i64| {
        t.tokens
            .iter()
            .find(|r| r.i64("id") == node)
            .and_then(|r| r.opt_i64("token_until").or_else(|| r.opt_i64("delivered")))
    };
    let node_facts: Vec<alerts::NodeFacts> = nodes
        .iter()
        .map(|n| {
            let raw = t.status.iter().find(|r| r.i64("node_id") == n.id);
            let st = raw.map(row_status);
            // the heartbeat on the control database's clock (ARCH27 K8-9)
            let heard = raw.and_then(|r| r.opt_i64("db_now")).map(|db_now| {
                crate::control::Heard::new(
                    db_now,
                    st.as_ref().and_then(|s| s.received_at),
                    st.as_ref().and_then(|s| s.reported_at),
                )
            });
            alerts::NodeFacts {
                id: n.id,
                block_id: n.block_id,
                name: n.name.clone(),
                created_at: crate::units::UnixSecs::<crate::units::OperatorClock>::new(
                    n.created_at,
                ),
                reported_at: st.as_ref().and_then(|s| s.reported_at),
                heard_age: heard.and_then(|h| h.age()),
                clock_offset: heard.and_then(|h| h.clock_offset()),
                ready: st.as_ref().is_some_and(|s| s.ready),
                // a count nobody reported or the node could not read is unknown, never 0 missing
                // (X-AR3-ND2): the rules and the run say so
                missing_pieces: st.as_ref().map_or(Count::NotReported, NodeStatus::missing),
                pg_short_groups: st.as_ref().map_or(Count::NotReported, NodeStatus::pg_short),
                failed_disks: st
                    .as_ref()
                    .and_then(|s| s.failed_disks.as_deref())
                    .map(|f| f.split(',').filter(|x| !x.trim().is_empty()).count() as u32)
                    .unwrap_or(0),
                // no list at all is not "no disk failed" (X-AR3-ND2): the run says it
                failed_disks_unreported: st.as_ref().is_some_and(|s| s.failed_disks.is_none()),
                smart_warning_disks: warn
                    .iter()
                    .filter(|((nid, _), v)| *nid == n.id && v.2)
                    .count() as u32,
                placed_storage: raw.and_then(|r| r.opt_str("pg_health")).is_some(),
                // unreadable: none here, and a problem of the run ([`conditions_problems`])
                conditions: match raw.and_then(|r| r.opt_str("conditions")) {
                    Some(c) => match alerts::NodeConditions::parse(&c) {
                        crate::outcome::Read::Found(c) => c,
                        crate::outcome::Read::Absent | crate::outcome::Read::Failed(_) => {
                            alerts::NodeConditions::default()
                        }
                    },
                    None => alerts::NodeConditions::default(),
                },
                token_until: token_until(n.id),
                boot: newest_boot(n.id),
                crash_rollback_at: crash_at(n.id),
                // no `node_boot` row is signed yet: `proofs` stay none, no boot explains a silence (X-AR2-A2)
                tls_expired_at: event_at(n.id, "tls_expired"),
                own_cert_until: own_cert_until(n.id),
                cert_renewal_failing: renewal_failing(n.id),
                piece_lost_at: event_at(n.id, "piece_lost"),
                map_refused_at: event_at(n.id, "map_refused"),
                operator_orders_at: event_at(n.id, "operator_orders"),
                pg_at_risk_at: event_at(n.id, "pg_at_risk"),
                disk_attention_at: event_at(n.id, "disk_attention"),
                disks_server_wide_at: event_at(n.id, "disks_server_wide"),
                disks_missing_at: event_at(n.id, "disks_missing"),
                meta_corrupt_at: event_at(n.id, "meta_corrupt"),
                offsite_lag_at: event_at(n.id, "offsite_lag"),
                offsite_missing_at: event_at(n.id, "offsite_missing"),
                offsite_gap_at: event_at(n.id, "offsite_gap"),
                // `event_at` reads `SEEN_AT`: the control database's receipt of the event
                offsite_unreadable_at: event_at(n.id, "offsite_unreadable")
                    .map(crate::units::UnixSecs::<crate::units::DbClock>::new),
                offsite_purge_burst_at: event_at(n.id, "offsite_purge_burst")
                    .map(crate::units::UnixSecs::<crate::units::DbClock>::new),
                schema_behind_at: event_at(n.id, "schema_behind")
                    .map(crate::units::UnixSecs::<crate::units::DbClock>::new),
                offsite_snapshot_stale_at: event_at(n.id, "offsite_snapshot_stale")
                    .map(crate::units::UnixSecs::<crate::units::DbClock>::new),
                restore_altered_at: event_at(n.id, "restore_altered")
                    .map(crate::units::UnixSecs::<crate::units::DbClock>::new),
                events_dropped_at: event_at(n.id, "events_dropped"),
                tls_pin_at: event_at(n.id, "tls_pin"),
                // events_sql reads disk_full at error level only: the metadata disk's
                meta_disk_full_at: event_at(n.id, "disk_full"),
                ..Default::default()
            }
        })
        .collect();
    // a bucket move's freeze knob, its (source block, freeze time), against its row's block:
    // another block than the source is a switched move whose sweep is pending onto the row's
    // block; the source itself, a move still in its freeze there
    let move_since = |block: i64, pending: bool| {
        t.moves
            .iter()
            .filter_map(|r| {
                let (src, since) = crate::control::parse_bucket_freeze(&r.str("value"))?;
                let row = r.i64("block_id");
                let hit = row == block && (src != row) == pending;
                hit.then_some(since)
            })
            .min()
    };
    let block_facts = blocks
        .iter()
        .map(|b| {
            alerts::BlockFacts {
                id: b.id,
                name: b.name.clone(),
                k: b.k,
                m: b.m,
                cert_not_after: t
                    .certs
                    .iter()
                    .filter(|r| r.i64("block_id") == b.id)
                    .filter_map(|r| r.opt_i64("not_after"))
                    .max(),
                sealed_epochs: t
                    .sealed
                    .iter()
                    .filter(|r| r.i64("block_id") == b.id)
                    .filter_map(|r| r.opt_i64("epoch"))
                    .filter_map(|w| u32::try_from(w).ok())
                    .map(crate::creds::word_epoch)
                    .collect(),
                // what the rows certainly say about losing a datacenter (REVIEW28 P2-2): the slots'
                // datacenters of a laid-out block, every server of a block with no parity
                survives_dc_loss: crate::control::dc_loss_claim(b, &nodes),
                move_sweep_pending_since: move_since(b.id, true),
                move_frozen_since: move_since(b.id, false),
                s3: t
                    .s3
                    .iter()
                    .find(|r| r.i64("block_id") == b.id)
                    .map(|r| alerts::S3Window {
                        requests: r.opt_i64("requests").unwrap_or(0),
                        errors: r.opt_i64("errors").unwrap_or(0),
                        p99_min_ms: r.opt_i64("p99_min").unwrap_or(0),
                        samples: r.i64("samples"),
                    }),
                // the run's probes come in after the facts (run_once_probed)
                probe: None,
                unreachable_since: None,
            }
        })
        .collect();
    let token_server = t
        .service
        .iter()
        .find(|r| r.str("service") == SERVICE_TOKEN_SERVER);
    alerts::Facts {
        now,
        down_secs,
        blocks: block_facts,
        nodes: node_facts,
        service: alerts::ServiceFacts {
            // none when the count did not read: the class is blind then, never "no errors"
            server_errors: t.errors.first().map(|r| r.i64("n")),
            token_server_tick_at: token_server.and_then(|r| r.opt_i64("reported_at")),
            token_server_token_until: token_server.and_then(|r| r.opt_i64("token_until")),
            watcher_token_until,
            canary_at: t.canary.first().and_then(|r| r.opt_i64("at")),
            canary_failed_at: t.canary.first().and_then(|r| r.opt_i64("failed_at")),
            capacity: t.capacity.first().map(|r| alerts::CapacityFacts {
                at: r.i64("at"),
                growth: r.bool("growth"),
                fill: r.bool("fill"),
                closed: r.i64("closed"),
            }),
            ct_unknown: t.ct.first().map(|r| r.i64("n")),
            open_reversals: t.reversals.first().map(|r| r.i64("n")),
            late_payments: t.late.first().map(|r| r.i64("n")),
            // the payment side's own stamp of the day (the Worker's clock) and the newest id (X-DELTA-NODE6-9)
            late_oldest: t
                .late
                .first()
                .and_then(|r| r.opt_i64("oldest_at"))
                .map(crate::units::UnixSecs::<crate::units::WorkerClock>::new),
            late_newest: t.late.first().and_then(|r| r.opt_i64("newest")),
            // `advance_marks` says it, from the mark of the last run
            late_newer: false,
            turso_export_at: turso_export_at(
                t.export_nodes.first().map(|r| r.str("value")).as_deref(),
                t.exported.first().and_then(|r| r.opt_i64("at")),
            ),
            operator_credential_at: t.credentials.first().and_then(|r| r.opt_i64("at")),
            restore_unreported_at: t
                .unreported
                .first()
                .and_then(|r| r.opt_i64("at"))
                .map(crate::units::UnixSecs::new),
            daily_report_at: t.daily.first().and_then(|r| r.opt_i64("at")),
            token_probe: None,
            token_unreachable_since: None,
        },
    }
}

/// The token server's `service_status` row.
pub const SERVICE_TOKEN_SERVER: &str = "token-server";
/// The watcher's own `service_status` row (AzCtl shows when it last ran).
pub const SERVICE_WATCHER: &str = "watcher";
/// node_config's key naming the nodes that export the control database every day (B10); the
/// token server mints their export tokens, the watcher pages `backup-stale` while it names one.
pub const EXPORT_NODES_KEY: &str = "turso_export_nodes";
/// The control plane's info event azctl writes when it makes access to a customer's bucket in
/// live (`creds`, `key create`), beside the audit row: the watcher knows no environment, so the
/// event is written in live only, and `operator-credential` tells the operator about it.
pub const OPERATOR_CREDENTIAL_EVENT: &str = EventKind::OperatorCredential.as_str();
/// The event the token server's tick writes when restore requests older than the reach have nobody's report (ARCH29 9.11.5, R14).
pub const RESTORE_UNREPORTED_EVENT: &str = EventKind::RestoreUnreported.as_str();

/// The `service_status` row of `service` at `now`, with when its Turso token ends.
pub fn service_stmt(service: &str, now: i64, token_until: Option<i64>) -> Stmt {
    Stmt::new(
        "insert or replace into service_status(service, reported_at, token_until) values(?,?,?)",
        args![service, now, token_until],
    )
}

/// The watcher's marks (`alert_marks`: `key, tag, value, at`).
pub fn marks_from(rows: &Rows) -> Vec<Mark> {
    rows.iter()
        .map(|r| Mark {
            key: r.str("key"),
            tag: r.str("tag"),
            value: r.i64("value"),
            at: r.i64("at"),
        })
        .collect()
}

/// The statements that turn the marks `before` into `after`.
fn mark_stmts(before: &[Mark], after: &[Mark]) -> Vec<Stmt> {
    let mut stmts: Vec<Stmt> = after
        .iter()
        .filter(|m| !before.contains(m))
        .map(|m| {
            Stmt::new(
                "insert or replace into alert_marks(key, tag, value, at) values(?,?,?,?)",
                args![m.key.clone(), m.tag.clone(), m.value, m.at],
            )
        })
        .collect();
    stmts.extend(
        before
            .iter()
            .filter(|m| !after.iter().any(|a| a.key == m.key))
            .map(|m| {
                Stmt::new(
                    "delete from alert_marks where key = ?",
                    args![m.key.clone()],
                )
            }),
    );
    stmts
}

/// The `pages` rows as the alerts see them: a row from before the alerts (no `class`) is
/// [`alerts::PageClass::Legacy`], a class this build does not know [`alerts::PageClass::Unknown`].
pub fn page_rows(rows: &Rows) -> Vec<PageRow> {
    rows.iter()
        .map(|r| PageRow {
            id: r.i64("id"),
            key: r.str("kind"),
            class: alerts::PageClass::of_column(r.opt_str("class").as_deref()),
            node: r.opt_i64("node_id"),
            // block 0 is the control plane's
            block: r.opt_i64("block_id").filter(|b| *b != 0),
            opened_at: r.i64("sent_at"),
            delivered_at: r.opt_i64("delivered_at"),
            resolved_at: r.opt_i64("resolved_at"),
            resolved_sent_at: r.opt_i64("resolved_sent_at"),
            clear_since: r.opt_i64("clear_since"),
            tally: None,
            // the words and the weight the opener stored (X-DELTA-NODE6-8): a class this build does not know is
            // told by them
            message: r.opt_str("message"),
            severity: r
                .opt_str("severity")
                .and_then(|s| alerts::Severity::from_text(&s)),
        })
        .collect()
}

/// The statement of the watcher's own step that resolves page `id` at `now` (its clock is the Worker's): the one place
/// the watcher gives a page row its `resolved_at`. It touches only a page that is still open.
pub fn resolve_stmt(id: i64, now: crate::units::UnixSecs<crate::units::WorkerClock>) -> Stmt {
    Stmt::new(
        "update pages set resolved_at = ?, clear_since = null where id = ? and resolved_at is null",
        args![now.get(), id],
    )
}

/// The statement of `azctl alerts resolve`: the operator closes page `id` by hand, a page no rule of the watcher can
/// judge (X-DELTA-NODE6-8). Its `resolved_at` is the control database's clock ([`crate::control::DB_NOW_SQL`]), the
/// one every writer and reader of the row shares - never the operator's computer's, whose clock the Worker's window
/// (`resolved_at > now - 8 days`) and the all-clear age would then judge on its own (X-DELTA-NODE8-6).
pub fn resolve_by_hand_stmt(id: i64) -> Stmt {
    Stmt::new(
        format!(
            "update pages set resolved_at = {}, clear_since = null where id = ? and resolved_at is null",
            crate::control::DB_NOW_SQL
        ),
        args![id],
    )
}

/// The statement that tells page `id` again: its notice is due as it was before it was delivered (a new count of what
/// it stands on, X-DELTA-NODE6-9). Only an open page is touched.
pub fn retell_stmt(id: i64) -> Stmt {
    Stmt::new(
        "update pages set delivered = 0, delivered_at = null where id = ? and resolved_at is null",
        args![id],
    )
}

/// The open pages whose class this build does not know (X-AR3-ND1): each is a problem of the run, so the
/// operator reads that a watcher and an azctl of other builds are at work. They stay open: this build has no
/// rule that could say their condition is gone (`azctl alerts resolve` closes one). A page whose row stores its
/// words is TOLD by them, at its stored severity ([`alerts::Foreign`], X-DELTA-NODE6-8), so it is a
/// [`alerts::ProblemKind::Note`]; one whose words do not read cannot be told by anything and is blind: the
/// dead-man switch hears "failed" for it.
pub fn page_problems(rows: &[PageRow]) -> Vec<Problem> {
    rows.iter()
        .filter(|r| r.resolved_at.is_none())
        .filter_map(|r| match &r.class {
            alerts::PageClass::Unknown(class) => {
                let told =
                    alerts::foreign_text(class, r.message.as_deref()).is_some();
                let what = format!(
                    "page {} is of class `{class}`, which this build does not know: it stays open (a newer watcher or azctl wrote it)",
                    r.key
                );
                Some(if told {
                    Problem::note(format!(
                        "{what} and is told by its own words (`azctl alerts resolve` closes it)"
                    ))
                } else {
                    Problem::blind(format!(
                        "{what}; its words do not read, so nothing tells it"
                    ))
                })
            }
            alerts::PageClass::Known(_)
            | alerts::PageClass::Legacy
            | alerts::PageClass::Retired(_) => None,
        })
        .collect()
}

/// The page row `alert` opens at `now` (its id comes back).
pub fn open_stmt(alert: &Alert, now: i64) -> Stmt {
    Stmt::new(
        "insert into pages(block_id, kind, message, sent_at, class, node_id, severity) values(?,?,?,?,?,?,?) returning id",
        args![
            alert.block.unwrap_or(0),
            alert.key(),
            alert.text(),
            now,
            alert.class.id(),
            alert.node,
            alert.severity().as_str()
        ],
    )
}

/// A mute row, or why this build cannot read it.
fn mute_of(r: &Row<'_>) -> Result<Mute, String> {
    let text = r.str("class");
    let class = alerts::Class::from_id(&text)
        .ok_or_else(|| format!("its class `{text}` is not one this build knows"))?;
    Ok(Mute {
        class,
        node: r.opt_i64("node_id"),
        block: r.opt_i64("block_id"),
        until: r.i64("until"),
    })
}

/// The mutes (`alert_mutes`: `class, node_id, block_id, until`); a class this watcher does not
/// know is skipped, so it mutes nothing rather than everything ([`mute_problems`] says so).
pub fn mutes_from(rows: &Rows) -> Vec<Mute> {
    rows.iter().filter_map(|r| mute_of(&r).ok()).collect()
}

/// The mutes of `rows` this build cannot read, one problem each (X-AR3-ND4: they were skipped without a
/// word, so the page the operator had muted notified and nothing said why).
pub fn mute_problems(rows: &Rows) -> Vec<Problem> {
    rows.iter()
        .filter_map(|r| {
            mute_of(&r).err().map(|why| {
                // the safe side: the pages it would have held back notify, the watcher itself looks at
                // everything (a mute of a newer azctl lasts until it ends: a note, no `/fail`)
                Problem::note(format!(
                    "a mute cannot be read here: {why}: it mutes nothing, its pages notify"
                ))
            })
        })
        .collect()
}

/// A mute of `class` (about `node` / `block` when given) until `until`, replacing one of the same
/// subject; `until <= now` lifts it.
pub fn mute_stmts(
    class: alerts::Class,
    node: Option<i64>,
    block: Option<i64>,
    until: i64,
    now: i64,
) -> Vec<Stmt> {
    let mut v = vec![Stmt::new(
        "delete from alert_mutes where class = ? and node_id is ? and block_id is ?",
        args![class.id(), node, block],
    )];
    if until > now {
        v.push(Stmt::new(
            "insert into alert_mutes(class, node_id, block_id, until, created_at) values(?,?,?,?,?)",
            args![class.id(), node, block, until, now],
        ));
    }
    v
}

/// The silences in force at a run (`alert_silences`), newest first.
pub const SILENCES_SQL: &str = "select id, matchers, starts_at, ends_at, reason, author from alert_silences where ends_at > ? order by id desc";

/// A silence row, or why this build cannot read it.
fn silence_of(r: &Row<'_>) -> Result<alerts::Silence, String> {
    let texts: Vec<String> = serde_json::from_str(&r.str("matchers"))
        .map_err(|e| format!("its matchers are no list of texts ({e})"))?;
    let matchers: Vec<alerts::Matcher> = texts
        .iter()
        .map(|m| alerts::Matcher::parse(m))
        .collect::<Result<_, _>>()?;
    if matchers.is_empty() {
        return Err("it holds no matcher".to_string());
    }
    Ok(alerts::Silence {
        id: r.i64("id"),
        matchers,
        starts_at: r.i64("starts_at"),
        ends_at: r.i64("ends_at"),
        reason: r.str("reason"),
        author: r.str("author"),
    })
}

/// The silences of `rows` (`alert_silences`); a row whose matchers this watcher cannot read (a
/// label of a newer azctl) is skipped, so it silences nothing rather than everything
/// ([`silence_problems`] says so).
pub fn silences_from(rows: &Rows) -> Vec<alerts::Silence> {
    rows.iter().filter_map(|r| silence_of(&r).ok()).collect()
}

/// The silences of `rows` this build cannot read, one problem each (X-AR3-ND4: they were skipped without a
/// word, so the operator saw the silence in `azctl alert silence list` and the page notified all the same).
pub fn silence_problems(rows: &Rows) -> Vec<Problem> {
    rows.iter()
        .filter_map(|r| {
            silence_of(&r).err().map(|why| {
                // as the mutes: the safe side, a note and no `/fail`
                Problem::note(format!(
                    "silence {} cannot be read here: {why}: it silences nothing, its pages notify",
                    r.i64("id")
                ))
            })
        })
        .collect()
}

/// How `alert_silences.matchers` holds a silence's matchers: a JSON list of `label=value`.
pub fn silence_matchers_json(matchers: &[alerts::Matcher]) -> String {
    let texts: Vec<String> = matchers.iter().map(alerts::Matcher::text).collect();
    serde_json::to_string(&texts).unwrap_or_else(|_| "[]".into())
}

/// Stores `s` (a new silence; its id comes from the row).
pub fn silence_insert_stmt(s: &alerts::Silence, now: i64) -> Stmt {
    Stmt::new(
        "insert into alert_silences(matchers, starts_at, ends_at, reason, author, created_at) values(?,?,?,?,?,?) returning id",
        args![
            silence_matchers_json(&s.matchers),
            s.starts_at,
            s.ends_at,
            s.reason.clone(),
            s.author.clone(),
            now
        ],
    )
}

/// Ends silence `id` at `now`: a page it held back pages on the watcher's next run.
pub fn silence_expire_stmt(id: i64, now: i64) -> Stmt {
    Stmt::new(
        "update alert_silences set ends_at = ? where id = ? and ends_at > ?",
        args![now, id, now],
    )
}

/// The site of each node that has one (`select id, site from nodes`), for the `site` matcher.
pub fn sites_from(rows: &Rows) -> std::collections::BTreeMap<i64, String> {
    rows.iter()
        .filter_map(|r| Some((r.i64("id"), r.opt_str("site").filter(|s| !s.is_empty())?)))
        .collect()
}

/// A test page: the watcher sends it on its next run through every channel, the real path.
pub fn test_stmt(now: crate::units::UnixSecs<crate::units::OperatorClock>) -> Stmt {
    open_stmt(&Alert::plain(alerts::Class::Test), now.get())
}

/// The block health view from the control tables (the status page, `azctl status`).
pub async fn health<H: HttpPost>(db: &Client<H>, now: i64) -> Result<Vec<BlockHealth>, HranaError> {
    let t = read_health_tables(db, now, &mut Vec::new()).await?;
    Ok(facts_from(&t, now, HEARTBEAT_DOWN_SECS, None).health())
}

/// The block health view of the PUBLISHED status page (the Worker's `/status.json`): [`health`] with the servers that
/// are still joining listed (`joining: true`, [`alerts::Facts::status_health`]), so that a `server add` does not
/// vanish from the page for the hour (X-AR6-f69c344c-4). `azctl status` keeps [`health`]: its verdicts count no joining
/// server.
pub async fn status_health<H: HttpPost>(
    db: &Client<H>,
    now: crate::units::UnixSecs<crate::units::WorkerClock>,
) -> Result<Vec<BlockHealth>, HranaError> {
    let now = now.get();
    let t = read_health_tables(db, now, &mut Vec::new()).await?;
    Ok(facts_from(&t, now, HEARTBEAT_DOWN_SECS, None).status_health())
}

/// `status.json` for the status page: per block, can it serve and is it degraded; per node, up or down.
pub fn status_json(health: &[BlockHealth], now: i64, down_secs: crate::units::Secs) -> Value {
    let blocks: Vec<Value> = health
        .iter()
        .map(|b| {
            // a server that is still joining is listed, and no member of the verdict (X-AR6-f69c344c-4)
            let v = paging::assess_with(&b.counted(), down_secs);
            json!({
                "block": b.name,
                "layout": format!("{}+{}", b.k, b.m),
                "can_serve": v.can_serve,
                "degraded": v.degraded,
                "failures": v.failures,
                "nodes": b.nodes.iter().map(|n| json!({
                    "name": n.name,
                    "up": !n.is_down_after(down_secs),
                    "ready": n.ready,
                    "heartbeat_age": n.heartbeat_age,
                    "missing_pieces": n.missing_pieces,
                    "pg_short_groups": n.pg_short_groups,
                    "failed_disks": n.failed_disks,
                    "cert_expired": n.cert_expired,
                    "joining": n.joining,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    let all_ok = health
        .iter()
        .all(|b| paging::assess_with(&b.counted(), down_secs).can_serve);
    json!({
        "updated_at": crate::time::rfc3339(now),
        "status": if all_ok { "ok" } else { "degraded" },
        "blocks": blocks,
    })
}

/// One watcher run: read the facts, evaluate the rules, open, clear and resolve pages, and return
/// the notices that are due. A page is recorded even when nothing is sent (a dry run, a mute).
pub async fn run_once<H: HttpPost>(
    db: &Client<H>,
    now: i64,
    down_secs: Option<crate::units::Secs>,
) -> Result<Outcome, RunError> {
    run_once_probed(db, now, down_secs, &Probes::default()).await
}

/// One run's outside-in probes (M40): each block's address (`(block id, answered)`) and the
/// token server's (none: not probed).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Probes {
    pub blocks: Vec<(i64, bool)>,
    pub token_server: Option<bool>,
}

/// The URL the token server's outside-in probe asks: its public tiers (`<TOKEN_URL>/v1/tiers`).
pub fn token_probe_url(token_url: &str) -> String {
    format!("{}/v1/tiers", token_url.trim().trim_end_matches('/'))
}

/// The blocks' addresses the watcher probes from outside (M40): `(block id, endpoint)` of every
/// block with one.
pub async fn probe_targets<H: HttpPost>(db: &Client<H>) -> Result<Vec<(i64, String)>, HranaError> {
    Ok(db
        .query("select id, endpoint from blocks order by id", vec![])
        .await?
        .iter()
        .filter_map(|r| {
            let e = r.opt_str("endpoint")?;
            let e = e.trim().trim_end_matches('/');
            (!e.is_empty()).then(|| (r.i64("id"), e.to_string()))
        })
        .collect())
}

/// The URL a block's outside-in probe asks (`<endpoint>/health`, the S3 port's own check).
pub fn probe_url(endpoint: &str) -> String {
    format!("{}/health", endpoint.trim().trim_end_matches('/'))
}

/// [`run_once`] with this run's outside-in probes (M40): a block's address that did not answer in
/// two runs in a row pages `endpoint-unreachable`, the token server's `token-server-unreachable`.
pub async fn run_once_probed<H: HttpPost>(
    db: &Client<H>,
    now: i64,
    down_secs: Option<crate::units::Secs>,
    probes: &Probes,
) -> Result<Outcome, RunError> {
    let down_secs = down_secs.unwrap_or(HEARTBEAT_DOWN_SECS);
    let mut out = Outcome::default();
    // every read and write below that fails the run carries what the run had noted so far (X-AR3-ND5)
    let at = crate::units::UnixSecs::<crate::units::WorkerClock>::new(now);
    let tables = read_tables_noting(db, at, &mut out.problems)
        .await
        .map_err(|e| RunError::of(e, &out.problems))?;
    out.problems.extend(conditions_problems(&tables));
    let own_token = db.token().as_deref().and_then(crate::hrana::jwt_exp);
    let mut facts = facts_from(&tables, now, down_secs, own_token);
    for b in facts.blocks.iter_mut() {
        b.probe = probes
            .blocks
            .iter()
            .find(|(id, _)| *id == b.id)
            .map(|(_, ok)| *ok);
    }
    facts.service.token_probe = probes.token_server;
    let sql = "select key, tag, value, at from alert_marks";
    let marks = rows_or_none(db, "alert_marks", sql, vec![], &mut out.problems)
        .await
        .map_err(|e| RunError::of(e, &out.problems))?;
    let marks = marks_from(&marks);
    let new_marks = alerts::advance_marks(&mut facts, &marks);
    let evaluation = alerts::evaluate_all(&facts);
    out.problems.extend(evaluation.problems());
    let wanted = evaluation.alerts;
    let mut rows = page_rows(
        &db.query(PAGES_SQL, args![now - PAGES_LOOKBACK_SECS])
            .await
            .map_err(|e| RunError::of(e, &out.problems))?,
    );
    out.problems.extend(page_problems(&rows));
    let was_open: Vec<i64> = rows
        .iter()
        .filter(|r| r.resolved_at.is_none())
        .map(|r| r.id)
        .collect();
    let mut stmts = Vec::new();
    // a late payment booked since the last run tells the page of the class again, though it was told already: a
    // delivered, still-open page never notifies on its own, and the first late payment must not hide the next
    // (X-DELTA-NODE6-9; `advance_marks` says it). The count of the notice is this run's.
    if facts.service.late_newer {
        for r in rows.iter_mut().filter(|r| {
            r.resolved_at.is_none()
                && r.delivered_at.is_some()
                && r.class.known() == Some(alerts::Class::LatePayment)
        }) {
            stmts.push(retell_stmt(r.id));
            r.delivered_at = None;
        }
    }
    // a class this run could not look at keeps its open page (X-AR3-M1)
    let steps = alerts::keep_unread(
        alerts::reconcile(&rows, &wanted, now),
        &rows,
        &facts.blind(),
    );
    for step in steps {
        match step {
            Step::Open(a) => {
                let r = db
                    .execute_many(&[open_stmt(&a, now)])
                    .await
                    .map_err(|e| RunError::of(e, &out.problems))?;
                let id = r
                    .first()
                    .and_then(|r| r.first())
                    .map(|r| r.i64("id"))
                    .unwrap_or(0);
                rows.push(PageRow {
                    id,
                    key: a.key(),
                    class: alerts::PageClass::Known(a.class),
                    node: a.node,
                    block: a.block,
                    opened_at: now,
                    ..Default::default()
                });
                out.opened.push(a);
            }
            Step::Clearing { id, since } => {
                stmts.push(Stmt::new(
                    "update pages set clear_since = ? where id = ?",
                    args![since, id],
                ));
                if let Some(r) = rows.iter_mut().find(|r| r.id == id) {
                    r.clear_since = since;
                }
            }
            Step::Resolve { id } => {
                stmts.push(resolve_stmt(
                    id,
                    crate::units::UnixSecs::<crate::units::WorkerClock>::new(now),
                ));
                if let Some(r) = rows.iter_mut().find(|r| r.id == id) {
                    r.resolved_at = Some(now);
                    out.resolved.push(r.key.clone());
                }
            }
        }
    }
    if !stmts.is_empty() {
        db.execute_many(&stmts)
            .await
            .map_err(|e| RunError::of(e, &out.problems))?;
    }
    out.open = rows
        .iter()
        .filter(|r| r.resolved_at.is_none() && was_open.contains(&r.id))
        .filter_map(|r| {
            Some(Alert {
                class: r.class.known()?,
                node: r.node,
                block: r.block,
            })
        })
        .collect();
    let sql = "select class, node_id, block_id, until from alert_mutes where until > ?";
    let mute_rows = rows_or_none(db, "alert_mutes", sql, args![now], &mut out.problems)
        .await
        .map_err(|e| RunError::of(e, &out.problems))?;
    out.problems.extend(mute_problems(&mute_rows));
    let mutes = mutes_from(&mute_rows);
    let silence_rows = rows_or_none(
        db,
        "alert_silences",
        SILENCES_SQL,
        args![now],
        &mut out.problems,
    )
    .await
    .map_err(|e| RunError::of(e, &out.problems))?;
    out.problems.extend(silence_problems(&silence_rows));
    let mut silences = silences_from(&silence_rows);
    silences.extend(mutes.iter().map(alerts::Silence::from));
    let sql = "select id, site from nodes";
    let site_rows = rows_or_none(db, "nodes", sql, vec![], &mut out.problems)
        .await
        .map_err(|e| RunError::of(e, &out.problems))?;
    let sites = sites_from(&site_rows);
    let last_more = marks
        .iter()
        .find(|m| m.key == alerts::MORE_MARK)
        .map(|m| m.at);
    // what the notice of a class that counts says besides its ids is this run's count (X-DELTA-NODE6-9)
    for r in rows.iter_mut() {
        r.tally = r.class.known().and_then(|c| alerts::tally_of(c, &facts));
    }
    let due = alerts::due_notices_with(&rows, &silences, &sites, now, last_more);
    out.notices = due.notices;
    out.held = due.held;
    // the watcher's memory and its own row: a failure here costs two rules and a line in AzCtl,
    // not the run
    let mut upkeep = mark_stmts(&marks, &new_marks);
    upkeep.push(Stmt::new(
        "delete from alert_mutes where until < ?",
        args![now - MUTES_KEPT_SECS],
    ));
    // the clean-up of `alert_silences` is left out when that table is the one that did not read (a typed
    // fact of the problem, X-AR3-ND4: it was a search for the table's name in the problems' words)
    if !silences.is_empty()
        || out
            .problems
            .iter()
            .all(|p| p.table != Some("alert_silences"))
    {
        upkeep.push(Stmt::new(
            "delete from alert_silences where ends_at < ?",
            args![now - MUTES_KEPT_SECS],
        ));
    }
    upkeep.push(service_stmt(SERVICE_WATCHER, now, own_token));
    // the notices are decided and the page rows written: a bookkeeping batch that fails costs the marks
    // and the watcher's own row (a problem of the run: the dead-man switch hears /fail), never this
    // run's notices (REVIEW28 P2-4: `?` threw them away on a "database is locked")
    if let Err(e) = execute_or_note(db, &upkeep, "watcher upkeep", &mut out.problems).await {
        out.problems
            .push(Problem::blind(format!("watcher upkeep: {e}")));
    }
    out.status = status_json(&facts.status_health(), now, down_secs);
    Ok(out)
}

/// Records that `sent` went out at `now`: an opening sets `delivered_at`, an all-clear
/// `resolved_sent_at`, the rate limit's summary its mark.
pub async fn mark_sent<H: HttpPost>(
    db: &Client<H>,
    sent: &[Notice],
    now: i64,
) -> Result<(), HranaError> {
    let stmts: Vec<Stmt> = sent
        .iter()
        .map(|n| match (n.page, n.resolved) {
            (Some(id), false) => Stmt::new(
                "update pages set delivered = 1, delivered_at = ? where id = ?",
                args![now, id],
            ),
            (Some(id), true) => Stmt::new(
                "update pages set resolved_sent_at = ? where id = ?",
                args![now, id],
            ),
            (None, _) => Stmt::new(
                "insert or replace into alert_marks(key, tag, value, at) values(?, '', 0, ?)",
                args![alerts::MORE_MARK, now],
            ),
        })
        .collect();
    if stmts.is_empty() {
        return Ok(());
    }
    db.execute_many(&stmts).await.map(|_| ())
}

/// How long a cron run gives the daily CT check (crt.sh, every domain): a source that hangs is
/// dropped then, and tried again next day.
pub const CT_DEADLINE_SECS: crate::units::Secs = crate::units::Secs::new(60);

/// `work`, unless `timer` ends first: then None (the work is dropped).
pub async fn before<T>(
    work: impl std::future::Future<Output = T>,
    timer: impl std::future::Future<Output = ()>,
) -> Option<T> {
    use std::task::Poll;
    let mut work = std::pin::pin!(work);
    let mut timer = std::pin::pin!(timer);
    std::future::poll_fn(|cx| {
        if let Poll::Ready(v) = work.as_mut().poll(cx) {
            return Poll::Ready(Some(v));
        }
        if timer.as_mut().poll(cx).is_ready() {
            return Poll::Ready(None);
        }
        Poll::Pending
    })
    .await
}

/// One cron run of a watcher host, in the order that keeps the pages and the dead-man switch
/// independent of crt.sh (ARCH27 K7-9: the CT check ran first, without a deadline, so a crt.sh
/// that hung held the rules and the ping until the runtime killed the run, and healthchecks.io
/// paged "watcher dead" while real pages waited): the rules and their notices (`rules`, whether
/// the run was healthy), then the ping with that outcome, then the daily CT check, which `timer`
/// bounds. The CT check's outcome, None when the timer ended it. A certificate it finds pages
/// through the rules on the next run.
pub async fn scheduled_run<T, P: std::future::Future<Output = ()>>(
    rules: impl std::future::Future<Output = bool>,
    ping: impl FnOnce(bool) -> P,
    ct: impl std::future::Future<Output = T>,
    timer: impl std::future::Future<Output = ()>,
) -> Option<T> {
    let ok = rules.await;
    ping(ok).await;
    before(ct, timer).await
}

/// How long one exchange of a watcher host may take, its answer's body included: a Turso call,
/// a webhook, a probe, the ping, one crt.sh query (ARCH27 K7-9: none had a deadline, and a
/// webhook that hung held every rule after it until the runtime killed the run).
pub const FETCH_SECS: crate::units::Secs = crate::units::Secs::new(20);

/// The longest answer a watcher host reads (K7-9: `bytes()` took whatever came).
pub const MAX_REPLY_BYTES: crate::units::ByteSize = crate::units::ByteSize::mib(8);

/// An answer's body as it comes, piece by piece (a host's fetch stream).
pub trait BodyPieces {
    fn next_piece(&mut self) -> impl std::future::Future<Output = Option<Result<Vec<u8>, String>>>;
}

/// The body of `pieces`, refused as soon as it passes `cap` bytes (the rest is never read).
pub async fn read_capped(pieces: &mut impl BodyPieces, cap: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    while let Some(piece) = pieces.next_piece().await {
        let piece = piece?;
        if out.len().saturating_add(piece.len()) > cap {
            return Err(format!("an answer longer than {cap} bytes"));
        }
        out.extend_from_slice(&piece);
    }
    Ok(out)
}

/// Whether a declared `content-length` is over `cap`: refused before the body is read.
pub fn declared_over(content_length: Option<&str>, cap: usize) -> bool {
    content_length
        .and_then(|n| n.trim().parse::<u64>().ok())
        .is_some_and(|n| n > cap as u64)
}

#[cfg(test)]
#[path = "tests/watcher_rows_tests.rs"]
mod rows_tests;

#[cfg(test)]
#[path = "tests/watcher_run_tests.rs"]
mod run_tests;

#[cfg(test)]
#[path = "tests/watcher_alerts_tests.rs"]
mod alerts_run_tests;
