//! `azctl trial report` (§7.13, D46): the exit checklist the trial must prove before going live, read
//! from what the fleet recorded (rollout_log, pages, events, lockdown_log, restore_requests).
//!
//! An item holds only on positive evidence: a row that says it went well, over something that was
//! looked at. No row, a row that cannot be read, a run over no object, a failed run and a query
//! that failed are each told apart, and none of them ticks (REVIEW28 C6-7, X-AR3-NE7).
//!
//! The suites (`azctl test ..`) run on the local stack and record their outcome there, never in the
//! trial's or the live database. Item 1 of the report of another environment reads the suites'
//! rows from the local stack and says so (REVIEW28-delta X-DELTA-MONEY-APPS-9).

use azlin_proto::args;
use azlin_proto::time::{rfc3339, ymd};
use serde::Serialize;

use super::control::Ctl;
use super::{overflow, verify};

/// The checklist: each item with its evidence, and whether every one holds.
#[derive(Debug, Clone, Serialize)]
pub struct TrialDoc {
    pub ready: bool,
    pub items: Vec<TrialItem>,
}

/// Whether an item holds. `Unread`: its evidence could not be read, which is neither a yes nor a
/// no (a failed query used to read as "0 restores done").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Held,
    NotHeld,
    Unread,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrialItem {
    /// `state == held`.
    pub ok: bool,
    pub state: State,
    pub what: String,
    pub evidence: String,
}

pub fn report_text(d: &TrialDoc) -> String {
    let mut out = String::from("Trial exit checklist (§7.13)\n\n");
    for i in &d.items {
        let mark = match i.state {
            State::Held => "x",
            State::NotHeld => " ",
            State::Unread => "?",
        };
        out.push_str(&format!("[{mark}] {}\n      {}\n", i.what, i.evidence));
    }
    out.push_str(&format!("\n{}\n", if d.ready { "READY: every item holds; create the 4+2 live blocks (ctl block order --layout 4+2) and move testers with bucket move" } else { "NOT READY: the unchecked items above are what the trial still has to show; a ? is an item whose evidence could not be read" }));
    out
}

const DAY: i64 = 86_400;

/// The word a suite's audit row ends with when it passed, and when it did not.
pub const SUITE_OK: &str = "ok";
pub const SUITE_FAILED: &str = "FAILED";

/// The `rollout_log` detail of a suite run: `<what>: ok` or `<what>: FAILED`. `azctl test ..` writes
/// it ([`suite_detail`]) and the report reads it ([`suite_passed`]) through these two functions.
#[must_use]
pub fn suite_detail(what: &str, exit_code: i32) -> String {
    let word = if exit_code == 0 {
        SUITE_OK
    } else {
        SUITE_FAILED
    };
    format!("{what}: {word}")
}

/// Whether the suite row `detail` says the run passed; none for a row that says neither.
#[must_use]
pub fn suite_passed(detail: &str) -> Option<bool> {
    match detail.rsplit_once(": ")?.1 {
        SUITE_OK => Some(true),
        SUITE_FAILED => Some(false),
        _ => None,
    }
}

/// The control plane the suites' outcomes are recorded in and the report reads them from: the
/// local stack's. A suite runs on that stack, so the trial's and the live database never receive a
/// row; the report of those environments reads the rows here, as the report of the stack itself
/// reads its own.
///
/// # Errors
/// No local stack is set up: `azctl dev up` was not run, or `azctl dev down` took it away.
pub fn local_stack() -> anyhow::Result<Ctl> {
    Ok(super::dev::dev_ctl(&super::dev::load_dev()?))
}

/// The outcome of a suite, `exit_code` 0 being a pass, as a row of the local stack's `rollout_log`
/// ([`suite_detail`] is what the report reads back).
///
/// # Errors
/// There is no local stack, or it did not take the row.
pub async fn record_suite(action: &str, what: &str, exit_code: i32) -> anyhow::Result<()> {
    local_stack()?
        .rollout_log("ctl", action, Some(&suite_detail(what, exit_code)))
        .await
}

fn item(state: State, what: &str, evidence: String) -> TrialItem {
    TrialItem {
        ok: state == State::Held,
        state,
        what: what.to_string(),
        evidence,
    }
}

fn held(ok: bool) -> State {
    if ok {
        State::Held
    } else {
        State::NotHeld
    }
}

/// An item whose evidence could not be read.
fn unread(what: &str, why: &str) -> TrialItem {
    item(State::Unread, what, format!("could not read: {why}"))
}

type Rows = Vec<std::collections::BTreeMap<String, String>>;

async fn rows(ctl: &Ctl, sql: &str, a: Vec<azlin_proto::hrana::Value>) -> Result<Rows, String> {
    ctl.rows(sql, a).await.map_err(|e| format!("{e:#}"))
}

/// `select count(*) as n ...`, a number or why it could not be read.
async fn count(ctl: &Ctl, sql: &str, a: Vec<azlin_proto::hrana::Value>) -> Result<i64, String> {
    let rows = rows(ctl, sql, a).await?;
    let n = rows
        .first()
        .and_then(|r| r.get("n"))
        .ok_or_else(|| "the count answered no row".to_string())?;
    n.parse()
        .map_err(|_| format!("the count {n:?} is no number"))
}

/// `select min(..) as n ...`: the number, or none when the table holds nothing.
async fn oldest(ctl: &Ctl, sql: &str) -> Result<Option<i64>, String> {
    let rows = rows(ctl, sql, vec![]).await?;
    let n = rows
        .first()
        .and_then(|r| r.get("n"))
        .ok_or_else(|| "the query answered no row".to_string())?;
    if n.is_empty() {
        return Ok(None);
    }
    n.parse().map(Some).map_err(|_| format!("{n:?} is no time"))
}

const ITEM1: &str =
    "0 lost acknowledged writes and 0 wrong bytes (D49: verify, chaos, differential)";
const ITEM2: &str = "repair after a real disk pull, time measured and fed into the risk model";
const ITEM3: &str =
    "a full overflow drill on the object storage (write, read, delete through the overflow block)";
const ITEM4: &str = "a rolling upgrade (ctl rollout, M7)";
const ITEM5: &str = "the restore and lockdown flows exercised";
const ITEM6: &str = "30 days of daily reports without a false page";

/// What an older azctl wrote as a verify run's audit row, when it found something.
fn legacy_row_found_nothing(detail: &str) -> bool {
    detail.contains(" 0 wrong, 0 unreadable, 0 missing")
}

/// Where the suites' rows of item 1 were read from; the evidence says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuitesFrom {
    /// The report's own database: the report is of the local stack.
    Here,
    /// The local stack's, the report being of another environment ([`local_stack`]).
    LocalStack,
}

/// Item 1 over the audit rows of the verify runs and of the chaos, differential and e2e suites
/// (`rollout_log` details, newest first). It holds when at least one verify run read the whole of a
/// bucket that held objects and found nothing, at least one suite ran and passed, and none of the
/// rows says otherwise. Rows that cannot say (an older azctl's text, a run over no object, a run
/// that stopped at its limit) neither help nor hurt, except an older row that found something.
#[must_use]
pub fn verify_item(
    verifies: &[String],
    suites: &[String],
    suites_from: SuitesFrom,
) -> (State, String) {
    let (mut clean, mut findings, mut thin, mut old, mut with_records) = (0, 0, 0, 0, 0);
    for d in verifies {
        match verify::read_audit(d) {
            Some(r) if !r.ok || r.has_findings() => findings += 1,
            Some(r) if r.is_clean() => {
                clean += 1;
                if r.records > 0 {
                    with_records += 1;
                }
            }
            Some(_) => thin += 1,
            None if legacy_row_found_nothing(d) => old += 1,
            None => findings += 1,
        }
    }
    let (mut passed, mut failed, mut unsaid) = (0, 0, 0);
    for d in suites {
        match suite_passed(d) {
            Some(true) => passed += 1,
            Some(false) => failed += 1,
            None => unsaid += 1,
        }
    }
    let state = held(clean > 0 && findings == 0 && passed > 0 && failed == 0);
    let of = match suites_from {
        SuitesFrom::Here => "",
        SuitesFrom::LocalStack => " of the local stack",
    };
    let evidence = format!(
        "{} verify runs ({findings} with findings, {clean} clean over a whole bucket, {with_records} of them against recorded hashes, {thin} over no object or cut short, {old} older rows that cannot say); {} suite runs{of} ({passed} passed, {failed} failed, {unsaid} unread)",
        verifies.len(),
        suites.len()
    );
    (state, evidence)
}

/// Item 1: the verify runs from the report's database, the suites' rows from the same one when the
/// report is of the local stack and from `stack` (the local stack, or why there is none) when it
/// is of another environment.
async fn item1(ctl: &Ctl, stack: Option<&anyhow::Result<Ctl>>) -> TrialItem {
    // the details of the last 50 runs of each kind
    let verifies = rows(
        ctl,
        "select detail from rollout_log where action = 'verify' order by at desc limit 50",
        vec![],
    )
    .await;
    let suite_rows = "select detail from rollout_log where action in ('test-chaos', 'test-differential', 'test-e2e') order by at desc limit 50";
    let kept_in_the_stack =
        |why: String| format!("the suite runs are kept in the local stack: {why}");
    let (suites, suites_from) = match stack {
        None => (rows(ctl, suite_rows, vec![]).await, SuitesFrom::Here),
        Some(Ok(local)) => (
            rows(local, suite_rows, vec![])
                .await
                .map_err(kept_in_the_stack),
            SuitesFrom::LocalStack,
        ),
        Some(Err(e)) => (
            Err(kept_in_the_stack(format!("{e:#}"))),
            SuitesFrom::LocalStack,
        ),
    };
    match (verifies, suites) {
        (Ok(v), Ok(s)) => {
            let details = |list: Rows| -> Vec<String> {
                list.into_iter()
                    .map(|r| r.get("detail").cloned().unwrap_or_default())
                    .collect()
            };
            let (state, evidence) = verify_item(&details(v), &details(s), suites_from);
            item(state, ITEM1, evidence)
        }
        (Err(e), _) | (_, Err(e)) => unread(ITEM1, &e),
    }
}

async fn item2(ctl: &Ctl) -> TrialItem {
    let repairs = rows(ctl, "select e1.at as started, min(e2.at) as finished from node_events e1 join node_events e2 on e2.kind = 'repair_finished' and e2.node_id = e1.node_id and e2.at > e1.at where e1.kind = 'repair_started' group by e1.id order by e1.at desc limit 20", vec![]).await;
    let raw = count(
        ctl,
        "select count(*) as n from node_events where kind = 'disk_failed'",
        vec![],
    )
    .await;
    let rolled = count(
        ctl,
        "select coalesce(sum(count),0) as n from event_rollups where kind = 'disk_failed'",
        vec![],
    )
    .await;
    let (repairs, raw, rolled) = match (repairs, raw, rolled) {
        (Ok(a), Ok(b), Ok(c)) => (a, b, c),
        (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => return unread(ITEM2, &e),
    };
    let disk_pulls = raw + rolled;
    let durations: Vec<i64> = repairs
        .iter()
        .filter_map(|r| {
            Some(r.get("finished")?.parse::<i64>().ok()? - r.get("started")?.parse::<i64>().ok()?)
        })
        .collect();
    item(
        held(disk_pulls > 0 && !durations.is_empty()),
        ITEM2,
        format!(
            "{disk_pulls} disk failures seen; {} repairs measured, longest {}",
            durations.len(),
            durations
                .iter()
                .max()
                .map(|d| azinit::util::human_secs(*d))
                .unwrap_or_else(|| "-".into())
        ),
    )
}

/// Item 3 over the overflow drill rows (`(at, detail)`, newest first): the newest drill must have
/// gone well. A row that is a failed drill, or says nothing a drill says, does not tick it.
#[must_use]
pub fn drill_item(drills: &[(i64, String)]) -> (State, String) {
    let Some((at, detail)) = drills.first() else {
        return (
            State::NotHeld,
            "none recorded (azctl overflow drill, or azctl test overflow)".into(),
        );
    };
    let when = rfc3339(*at);
    match overflow::read_drill(detail) {
        Some(row) => (
            held(row.ok),
            format!(
                "last {when}: {} ({} drill(s) recorded)",
                row.detail,
                drills.len()
            ),
        ),
        None => (
            State::NotHeld,
            format!("last {when}: {detail:?} does not read as a drill's outcome"),
        ),
    }
}

async fn item3(ctl: &Ctl) -> TrialItem {
    let found = rows(
        ctl,
        &format!(
            "select at, detail from rollout_log where action = '{}' order by at desc limit 5",
            overflow::DRILL_ACTION
        ),
        vec![],
    )
    .await;
    match found {
        Ok(rows) => {
            let drills: Vec<(i64, String)> = rows
                .iter()
                .map(|d| {
                    let at = d.get("at").and_then(|a| a.parse().ok()).unwrap_or(0);
                    (at, d.get("detail").cloned().unwrap_or_default())
                })
                .collect();
            let (state, evidence) = drill_item(&drills);
            item(state, ITEM3, evidence)
        }
        Err(e) => unread(ITEM3, &e),
    }
}

async fn item4(ctl: &Ctl) -> TrialItem {
    match count(
        ctl,
        "select count(*) as n from rollout_log where action = 'rollout'",
        vec![],
    )
    .await
    {
        Ok(n) => item(held(n > 0), ITEM4, format!("{n} rollout steps logged")),
        Err(e) => unread(ITEM4, &e),
    }
}

/// The newest rows of `restore_requests` that say `done`: what a node token can write (Turso grants a node's token its verbs per table), so they
/// are only COUNTED, to say how many do not stand behind a latch (X-DELTA-OFFSITE4-6). The columns the check needs, typed and bounded in SQL, and only
/// rows whose stamp is an integer (the order means something): a row a node token filled with a megabyte or a BLOB reads as `altered`, it never makes
/// the item unread (X-DELTA-OFFSITE5-2).
fn item5_restores_sql() -> String {
    format!(
        "select {} from restore_requests r where r.status = 'done' and {} order by r.requested_at desc limit 200",
        azlin_proto::restore_status::leader_columns_sql("r"),
        azlin_proto::restore_status::int_shape_sql("r.requested_at")
    )
}

/// The newest `done` rows of the token server's latch, each with its request: what item 5 counts (ARCH29 9.11, X-DELTA-OFFSITE6-1). A restore ran when the
/// token server latched a node's signed report of it under a token master's signature, for a request the token server signed; the word of a request's
/// own row is a node's and proves nothing.
fn item5_latch_sql() -> String {
    format!(
        "select {}, {} from restore_outcomes o join restore_requests r on r.id = o.request_id where o.status = 'done' and {} order by o.latched_at desc limit 200",
        azlin_proto::restore_status::leader_columns_sql("r"),
        azlin_proto::restore_latch::outcome_columns_sql("o", "o_"),
        azlin_proto::restore_status::int_shape_sql("r.requested_at")
    )
}

async fn item5(ctl: &Ctl) -> TrialItem {
    let restores = super::incident::restores_read(ctl, &item5_restores_sql(), vec![])
        .await
        .map_err(|e| format!("{e:#}"));
    // a database without the latch table has no latch: no restore is counted (the token server makes the table with its first tick)
    let latched = super::incident::restores_read(ctl, &item5_latch_sql(), vec![])
        .await
        .map_err(|e| format!("{e:#}"));
    let lockdowns = count(ctl, "select count(*) as n from lockdown_log", vec![]).await;
    match (restores, latched, lockdowns) {
        (Ok((_, said_standing)), Ok((latched, latch_standing)), Ok(l)) => {
            // a request nobody could check is no evidence either way: the item is unread
            if let Some(super::incident::Standing::Unchecked(why)) = said_standing
                .iter()
                .chain(&latch_standing)
                .find(|s| matches!(s, super::incident::Standing::Unchecked(_)))
            {
                return unread(ITEM5, why);
            }
            let held_masters = match ctl.token_masters() {
                Ok(m) => m,
                Err(e) => return unread(ITEM5, &format!("{e:#}")),
            };
            let signed = latched
                .iter()
                .filter(|r| super::incident::latched_end_verifies(&held_masters, r))
                .count();
            // the rows that say `done` and stand behind no verified latch: a node's word, told and not counted
            let said = said_standing.len();
            let altered = said.saturating_sub(signed);
            let note = if altered > 0 {
                format!("; {altered} row(s) say done and no verified latch covers them (altered or not latched: not counted)")
            } else {
                String::new()
            };
            item(
                held(signed > 0 && l > 0),
                ITEM5,
                format!("{signed} restores done, {l} lockdown events{note}"),
            )
        }
        (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => unread(ITEM5, &e),
    }
}

/// When the fleet first reported: the oldest block statistics row, raw (3 days) or rolled up
/// (hourly 90 days, daily for good). `node_status` is one row per node that every heartbeat
/// overwrites, so its oldest `reported_at` is seconds old on a healthy fleet and the item could
/// never tick (REVIEW28 X-AR3-NE7).
const FIRST_HEARTBEAT_SQL: &str = "select min(oldest_at) as n from (select min(at) as oldest_at from block_stats union all select min(at) as oldest_at from stats_rollups)";

/// Item 6 from the time of the first heartbeat (none: nothing was reported yet), now, and the
/// pages of the last 30 days (`(kind, sent_at)`, oldest first).
#[must_use]
pub fn daily_item(
    first: Option<i64>,
    now: azlin_proto::units::UnixSecs,
    pages: &[(String, i64)],
) -> (State, String) {
    let days = first.map_or(0, |f| (now.get() - f).max(0) / DAY);
    let first_page = pages
        .first()
        .map(|(kind, at)| format!(" (first: {kind} at {})", ymd(*at)))
        .unwrap_or_default();
    let seen = match first {
        Some(_) => format!("{days} days since the first heartbeat"),
        None => "no heartbeat recorded yet".to_string(),
    };
    (
        held(first.is_some() && days >= 30 && pages.is_empty()),
        format!(
            "{seen}; {} page(s) in the last 30 days{first_page}",
            pages.len()
        ),
    )
}

async fn item6(ctl: &Ctl, t: i64) -> TrialItem {
    let since = t - 30 * DAY;
    let pages = rows(
        ctl,
        "select kind, message, sent_at, resolved_at from pages where sent_at > ? order by sent_at",
        args![since],
    )
    .await;
    let first = oldest(ctl, FIRST_HEARTBEAT_SQL).await;
    match (pages, first) {
        (Ok(pages), Ok(first)) => {
            let pages: Vec<(String, i64)> = pages
                .iter()
                .map(|p| {
                    let kind = p.get("kind").cloned().unwrap_or_default();
                    (
                        kind,
                        p.get("sent_at").and_then(|a| a.parse().ok()).unwrap_or(0),
                    )
                })
                .collect();
            let (state, evidence) = daily_item(first, azlin_proto::units::UnixSecs::new(t), &pages);
            item(state, ITEM6, evidence)
        }
        (Err(e), _) | (_, Err(e)) => unread(ITEM6, &e),
    }
}

pub async fn report(ctl: &Ctl) -> anyhow::Result<TrialDoc> {
    let t = azinit::util::now();
    // the suites record in the local stack: the report of another environment reads them there
    let stack = (!super::env::Env::of(&ctl.env).is_dev()).then(local_stack);
    let items = vec![
        // 1. 0 lost writes and 0 wrong bytes by the D49 checks (verify runs and chaos/differential results)
        item1(ctl, stack.as_ref()).await,
        // 2. repair after a real disk pull, time measured
        item2(ctl).await,
        // 3. a full overflow drill on the object-storage provider
        item3(ctl).await,
        // 4. a rolling upgrade
        item4(ctl).await,
        // 5. the restore and lockdown flows
        item5(ctl).await,
        // 6. 30 days of daily reports without false pages
        item6(ctl, t).await,
    ];
    Ok(TrialDoc {
        ready: items.iter().all(|i| i.state == State::Held),
        items,
    })
}

#[cfg(test)]
#[path = "trial_report_tests.rs"]
mod tests;
