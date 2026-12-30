//! Retention and compaction of the reporting tables in Turso. The Raft leader of each block runs it
//! once a day for its own nodes. Raw rows stay [`RAW_DAYS`]. Then `node_events` fold into
//! `event_rollups` (kept a year) and a brotli NDJSON archive in the ops bucket, `block_stats`
//! become hourly (90 days) and daily (forever) rollups, and `disk_health` becomes one row per disk
//! and day. Nothing is deleted sooner than that, and a day's raw events leave Turso only after
//! their archive is stored.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

use azlin_proto::args;
use azlin_proto::creds::{self, Perms};
use azlin_proto::hrana::{Client, HttpPost, Row, Stmt};
use azlin_proto::s3req::S3Client;
use azlin_proto::time::{day_start, ymd};

use super::Node;
use crate::util::exclusive::Running;
use crate::util::now;

/// Raw rows are kept this many days.
pub const RAW_DAYS: azlin_proto::units::Days = azlin_proto::units::Days::new(3);
/// Hourly `block_stats` rollups are kept this many days.
pub const HOURLY_DAYS: azlin_proto::units::Days = azlin_proto::units::Days::new(90);
/// Event rollups and archives are kept this many days.
pub const ROLLUP_DAYS: azlin_proto::units::Days = azlin_proto::units::Days::new(365);
const DAY: i64 = 86_400;
/// Raw events read at once: with each message at most [`azlin_proto::stmts::EVENT_MESSAGE_MAX`],
/// a page stays under sqld's 10 MB answer (it was 4,000 rows of any size).
pub(super) const BATCH: i64 = 1000;

/// The key under which a pass of the rows' compaction is single flight
/// ([`super::leader_jobs::LeaderJobs::begin`]): the daily loop and `POST /admin/compact` take it,
/// and [`compact`] takes the guard as the proof that one of them did (REVIEW28 B3-9).
pub const ROWS: &str = "rows_compaction";

/// Writes the statements of one fold - the rollups, the archive row and the delete of the raw rows
/// they replace - as ONE transaction (ARCH28 RF23, REVIEW28 B3-9). They were an `execute_many`,
/// "each independently (no transaction)": a timeout or an sqld restart between the upserts
/// (`count = count + excluded.count`) and the delete left the raw rows to be folded again, and
/// the day's `event_rollups.count` and `stats_rollups.requests/errors` doubled for them. Now the
/// fold happens whole or not at all, and the next pass finds the rows it left.
async fn commit_fold<H: HttpPost>(client: &Client<H>, stmts: &[Stmt]) -> Result<(), String> {
    client
        .transaction(stmts)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// What one compaction pass did. The daily loop logs it, and `POST /admin/compact` returns it:
/// the shared type the harness reads (ARCH27 RF1).
pub use azlin_proto::admin_doc::CompactionOutcome as Outcome;

fn ids_list(ids: &[i64]) -> String {
    ids.iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",")
}

/// The ops bucket of this block, if it exists here: `node_config.ops_bucket`, default `azlin-ops`.
fn ops_bucket(node: &Node) -> Option<String> {
    let st = node.control.get();
    let name = st
        .config("ops_bucket")
        .map(String::from)
        .unwrap_or_else(|| "azlin-ops".into());
    if name.is_empty() {
        return None;
    }
    let block = st.block()?.id;
    st.snap
        .buckets
        .iter()
        .find(|b| b.name == name && b.block_id == block && b.deleted_at.is_none())
        .map(|b| b.name.clone())
}

/// Stores one archive object through this node's own S3 port with self-issued credentials.
async fn put_archive(node: &Node, bucket: &str, key: &str, body: Vec<u8>) -> Result<(), String> {
    let st = node.control.get();
    let block = st.block().ok_or("no block")?.id as u32;
    let t = now();
    let es = st.current_epoch_secret(t).ok_or("no epoch secret")?;
    let principal = creds::new_principal(
        block,
        t,
        "d_ops",
        bucket,
        Perms::Rw,
        None,
        Some("leader".into()),
    )
    .with_gen(es.gen());
    let c = creds::issue(es.secret.expose(), &principal);
    // Its own S3 port on the loopback, so no DNS lookup is needed.
    let (url, http) = node.self_target();
    let client = S3Client::new(&url, bucket, &c);
    let req = client.put_object(t, key, body, "application/x-ndjson", vec![]);
    let (status, _, out) = crate::util::http::send_signed(&http, req).await?;
    if status != 200 {
        return Err(format!(
            "archive put {status}: {}",
            String::from_utf8_lossy(&out)
                .chars()
                .take(200)
                .collect::<String>()
        ));
    }
    Ok(())
}

async fn delete_archive(node: &Node, bucket: &str, key: &str) -> Result<(), String> {
    let st = node.control.get();
    let block = st.block().ok_or("no block")?.id as u32;
    let t = now();
    let es = st.current_epoch_secret(t).ok_or("no epoch secret")?;
    let principal = creds::new_principal(
        block,
        t,
        "d_ops",
        bucket,
        Perms::Rw,
        None,
        Some("leader".into()),
    )
    .with_gen(es.gen());
    let c = creds::issue(es.secret.expose(), &principal);
    let (url, http) = node.self_target();
    let client = S3Client::new(&url, bucket, &c);
    let (status, _, _) =
        crate::util::http::send_signed(&http, client.delete_object(t, key)).await?;
    if status != 204 && status != 404 {
        return Err(format!("archive delete {status}"));
    }
    Ok(())
}

/// Whether a batch's events of `day` are folded now. Not when the batch was full and `day` is its
/// last day, because the day continues in the next batch. But if that is the batch's only day, it
/// is folded in parts: one busy day must not stop all event compaction. The `{day}-{first id}`
/// archive keys allow several archives a day.
pub fn fold_day_now(day: &str, last_day: &str, batch_full: bool, days_in_batch: usize) -> bool {
    !batch_full || day != last_day || days_in_batch <= 1
}

/// Rows of `block_stats` / `disk_health` read at once.
pub(super) const PAGE: i64 = 4000;

/// One compaction pass. `raw_window` overrides the 3-day raw window (test hooks only). `_run` is
/// the proof that this pass holds the rows' compaction ([`ROWS`]): the daily loop and an admin
/// call used to run it at the same time over the same raw rows.
pub async fn compact(
    node: &Node,
    raw_window: Option<azlin_proto::units::Secs>,
    _run: &Running<&'static str>,
) -> Result<Outcome, String> {
    let raw_secs = raw_window.map(azlin_proto::units::Secs::to_i64);
    let client = node.control.client().ok_or("no control plane")?;
    let st = node.control.get();
    let block_id = st.block().ok_or("no block")?.id;
    let my_nodes: Vec<i64> = st.snap.nodes.iter().map(|n| n.id).collect();
    if my_nodes.is_empty() {
        return Err("no nodes in the block".into());
    }
    let t = now();
    let raw = raw_secs.unwrap_or(RAW_DAYS.to_i64() * DAY);
    // whole days only: a day is compacted once all of it is older than the raw window
    let cutoff = if raw_secs.is_some() {
        t - raw
    } else {
        day_start(t - raw)
    };
    let mut out = Outcome::default();
    let ops = ops_bucket(node);
    if ops.is_none() {
        // The raw events go into the rollups only, without an archive.
        log::warn!(target: "azlin::compaction", "compaction: no ops bucket on this block (node_config ops_bucket): raw events are folded into the rollups without an archive");
    }
    let nodes_sql = ids_list(&my_nodes);

    // 1. events: fold per day, archive, delete
    loop {
        let rows = client
            .query(
                &format!("select id, node_id, at, level, kind, message, count from node_events where node_id in ({nodes_sql}) and at < ? order by at, id limit {BATCH}"),
                args![cutoff],
            )
            .await
            .map_err(|e| e.to_string())?;
        if rows.is_empty() {
            break;
        }
        let events: Vec<(i64, i64, i64, String, String, String, i64)> = rows
            .iter()
            .map(|r: Row<'_>| {
                (
                    r.i64("id"),
                    r.i64("node_id"),
                    r.i64("at"),
                    r.str("level"),
                    r.str("kind"),
                    r.str("message"),
                    r.opt_i64("count").unwrap_or(1),
                )
            })
            .collect();
        // group by day; only days that are complete in this batch or entirely older than the cutoff
        let mut by_day: BTreeMap<String, Vec<&(i64, i64, i64, String, String, String, i64)>> =
            BTreeMap::new();
        for e in &events {
            by_day.entry(ymd(e.2)).or_default().push(e);
        }
        let last_at = events.last().map(|e| e.2).unwrap_or(0);
        let batch_full = events.len() as i64 == BATCH;
        let last_day = ymd(last_at);
        let days_in_batch = by_day.len();
        let mut stmts = Vec::new();
        let mut ids_done: Vec<i64> = Vec::new();
        for (day, evs) in by_day {
            // A day that continues beyond this batch is finished in the next pass, unless the
            // batch holds nothing else; then it is folded in parts.
            if !fold_day_now(&day, &last_day, batch_full, days_in_batch) {
                continue;
            }
            if let Some(bucket) = &ops {
                let mut nd = Vec::new();
                for e in &evs {
                    nd.extend_from_slice(
                        serde_json::json!({"id": e.0, "node_id": e.1, "at": e.2, "level": e.3, "kind": e.4, "message": e.5, "count": e.6})
                            .to_string()
                            .as_bytes(),
                    );
                    nd.push(b'\n');
                }
                let mut compressed = Vec::new();
                {
                    let mut w = brotli::CompressorWriter::new(&mut compressed, 4096, 9, 22);
                    std::io::Write::write_all(&mut w, &nd).map_err(|e| e.to_string())?;
                }
                let first = evs.first().map(|e| e.0).unwrap_or(0);
                let key = format!("events/{}/{day}-{first}.ndjson.br", block_id);
                if let Err(e) = put_archive(node, bucket, &key, compressed.clone()).await {
                    out.skipped.push(format!("{day}: {e}"));
                    continue;
                }
                stmts.push(Stmt::new(
                    "insert or replace into event_archives(block_id, day, object_key, bytes, events) values(?,?,?,?,?)",
                    args![block_id, day.clone(), key.clone(), compressed.len() as i64, evs.len() as i64],
                ));
                out.archives.push(key);
                out.events_archived += evs.len() as u64;
            }
            let mut groups: BTreeMap<(i64, String, String), (i64, i64, i64, String)> =
                BTreeMap::new();
            for e in &evs {
                let g = groups.entry((e.1, e.3.clone(), e.4.clone())).or_insert((
                    0,
                    e.2,
                    e.2,
                    e.5.clone(),
                ));
                g.0 += e.6;
                g.1 = g.1.min(e.2);
                g.2 = g.2.max(e.2);
            }
            for ((node_id, level, kind), (count, first, last, sample)) in groups {
                stmts.push(Stmt::new(
                    "insert into event_rollups(day, node_id, level, kind, count, first_at, last_at, sample) values(?,?,?,?,?,?,?,?) \
                     on conflict(day, node_id, level, kind) do update set count = count + excluded.count, first_at = min(first_at, excluded.first_at), last_at = max(last_at, excluded.last_at)",
                    args![day.clone(), node_id, level, kind, count, first, last, sample],
                ));
                out.events_folded += count as u64;
            }
            ids_done.extend(evs.iter().map(|e| e.0));
        }
        if ids_done.is_empty() {
            break;
        }
        stmts.push(Stmt::new(
            format!(
                "delete from node_events where id in ({})",
                ids_list(&ids_done)
            ),
            vec![],
        ));
        out.deleted_rows += ids_done.len() as u64;
        commit_fold(client, &stmts).await?;
        if !batch_full {
            break;
        }
    }

    // 2. block stats: hourly and daily rollups, a page at a time, for every block the group's
    // leader writes them for (its own and the cluster's others, ARCH27 K1-9)
    let stats_blocks: Vec<i64> = std::iter::once(block_id)
        .chain(st.snap.cluster_blocks.iter().map(|c| c.block.id))
        .collect();
    for block_id in stats_blocks {
        let mut after = i64::MIN;
        loop {
            let rows = client
                .query(
                    &format!("select at, stored_bytes, objects, garbage_bytes, requests, errors, p99_ms from block_stats where block_id = ? and at < ? and at > ? order by at limit {PAGE}"),
                    args![block_id, cutoff, after],
                )
                .await
                .map_err(|e| e.to_string())?;
            let stats: Vec<(i64, i64, i64, i64, i64, i64, i64)> = rows
                .iter()
                .map(|r: Row<'_>| {
                    (
                        r.i64("at"),
                        r.i64("stored_bytes"),
                        r.i64("objects"),
                        r.i64("garbage_bytes"),
                        r.i64("requests"),
                        r.i64("errors"),
                        r.i64("p99_ms"),
                    )
                })
                .collect();
            let Some(page_last) = stats.last().map(|s| s.0) else {
                break;
            };
            let mut stmts = Vec::new();
            for (period, bucket_secs) in [("hour", 3600i64), ("day", DAY)] {
                let mut groups: BTreeMap<i64, Vec<&(i64, i64, i64, i64, i64, i64, i64)>> =
                    BTreeMap::new();
                for s in &stats {
                    groups
                        .entry(s.0 - s.0.rem_euclid(bucket_secs))
                        .or_default()
                        .push(s);
                }
                for (at, g) in groups {
                    let n = (g.len() as i64).max(1);
                    let avg = |f: fn(&(i64, i64, i64, i64, i64, i64, i64)) -> i64| {
                        g.iter().map(|s| f(s)).sum::<i64>() / n
                    };
                    stmts.push(Stmt::new(
                        "insert into stats_rollups(block_id, period, at, stored_bytes, objects, garbage_bytes, requests, errors, p99_ms_max) values(?,?,?,?,?,?,?,?,?) \
                         on conflict(block_id, period, at) do update set stored_bytes = (stored_bytes + excluded.stored_bytes) / 2, objects = (objects + excluded.objects) / 2, \
                         garbage_bytes = (garbage_bytes + excluded.garbage_bytes) / 2, requests = requests + excluded.requests, errors = errors + excluded.errors, p99_ms_max = max(p99_ms_max, excluded.p99_ms_max)",
                        args![
                            block_id,
                            period,
                            at,
                            avg(|s| s.1),
                            avg(|s| s.2),
                            avg(|s| s.3),
                            g.iter().map(|s| s.4).sum::<i64>(),
                            g.iter().map(|s| s.5).sum::<i64>(),
                            g.iter().map(|s| s.6).max().unwrap_or(0)
                        ],
                    ));
                    if period == "hour" {
                        out.stats_hourly += 1;
                    } else {
                        out.stats_daily += 1;
                    }
                }
            }
            stmts.push(Stmt::new(
                "delete from block_stats where block_id = ? and at < ? and at <= ?",
                args![block_id, cutoff, page_last],
            ));
            out.deleted_rows += stats.len() as u64;
            commit_fold(client, &stmts).await?;
            if (stats.len() as i64) < PAGE {
                break;
            }
            after = page_last;
        }
        commit_fold(
            client,
            &[Stmt::new(
                "delete from stats_rollups where block_id = ? and period = 'hour' and at < ?",
                args![block_id, t - HOURLY_DAYS.to_i64() * DAY],
            )],
        )
        .await?;
    }

    // 3. disk health: one row per disk and day, a page at a time. A day split over two pages
    // folds into one row, the worst of both.
    let mut after_rowid = 0i64;
    loop {
        let rows = client
            .query(
                &format!("select rowid as rid, node_id, disk, at, healthy, reallocated, pending, temp_c, power_on_hours, io_errors from disk_health where node_id in ({nodes_sql}) and at < ? and rowid > ? order by rowid limit {PAGE}"),
                args![cutoff, after_rowid],
            )
            .await
            .map_err(|e| e.to_string())?;
        let disks: Vec<Row<'_>> = rows.iter().collect();
        let Some(page_last) = disks.last().map(|r| r.i64("rid")) else {
            break;
        };
        let mut groups: BTreeMap<(String, i64, String), (bool, i64, i64, i64, i64, i64)> =
            BTreeMap::new();
        for r in &disks {
            let g = groups
                .entry((ymd(r.i64("at")), r.i64("node_id"), r.str("disk")))
                .or_insert((true, 0, 0, 0, 0, 0));
            g.0 &= r.bool("healthy");
            g.1 = g.1.max(r.opt_i64("reallocated").unwrap_or(0));
            g.2 = g.2.max(r.opt_i64("pending").unwrap_or(0));
            g.3 = g.3.max(r.opt_i64("temp_c").unwrap_or(0));
            g.4 = g.4.max(r.opt_i64("power_on_hours").unwrap_or(0));
            g.5 = g.5.max(r.opt_i64("io_errors").unwrap_or(0));
        }
        let mut stmts = Vec::new();
        for ((day, node_id, disk), g) in groups {
            stmts.push(Stmt::new(
                "insert into disk_health_daily(day, node_id, disk, healthy, reallocated, pending, temp_c_max, power_on_hours, io_errors) values(?,?,?,?,?,?,?,?,?) \
                 on conflict(day, node_id, disk) do update set healthy = min(healthy, excluded.healthy), reallocated = max(reallocated, excluded.reallocated), pending = max(pending, excluded.pending), \
                 temp_c_max = max(temp_c_max, excluded.temp_c_max), power_on_hours = max(power_on_hours, excluded.power_on_hours), io_errors = max(io_errors, excluded.io_errors)",
                args![day, node_id, disk, g.0, g.1, g.2, g.3, g.4, g.5],
            ));
            out.disks_daily += 1;
        }
        stmts.push(Stmt::new(
            format!(
                "delete from disk_health where node_id in ({nodes_sql}) and at < ? and rowid <= ?"
            ),
            args![cutoff, page_last],
        ));
        out.deleted_rows += disks.len() as u64;
        commit_fold(client, &stmts).await?;
        if (disks.len() as i64) < PAGE {
            break;
        }
        after_rowid = page_last;
    }

    // 4. a year: rollups and archives
    let old_day = ymd(t - ROLLUP_DAYS.to_i64() * DAY);
    let old = client
        .query(
            "select object_key from event_archives where block_id = ? and day < ?",
            args![block_id, old_day.clone()],
        )
        .await
        .map_err(|e| e.to_string())?;
    let old_keys: Vec<String> = old.iter().map(|r: Row<'_>| r.str("object_key")).collect();
    if let Some(bucket) = &ops {
        for k in &old_keys {
            if let Err(e) = delete_archive(node, bucket, k).await {
                out.skipped.push(format!("{k}: {e}"));
            }
        }
    }
    let stmts = vec![
        Stmt::new(
            format!("delete from event_rollups where node_id in ({nodes_sql}) and day < ?"),
            args![old_day.clone()],
        ),
        Stmt::new(
            "delete from event_archives where block_id = ? and day < ?",
            args![block_id, old_day],
        ),
    ];
    commit_fold(client, &stmts).await?;
    Ok(out)
}

/// Once a day (`node_config.compaction_interval_secs`), the leader compacts its block's rows: by
/// when it last ran here ([`super::leader_jobs`]), not by the process's start.
pub async fn compaction_loop(node: std::sync::Arc<Node>) {
    const JOB: &str = ROWS;
    loop {
        tokio::time::sleep(super::leader_jobs::look_every(&node.intervals())).await;
        let interval = node
            .control
            .get()
            .config("compaction_interval_secs")
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(86_400);
        let t = crate::util::now();
        if !node.jobs.due(JOB, interval, t)
            || !node.raft.is_leader().await
            || node.draining.load(Ordering::Relaxed)
        {
            continue;
        }
        // an admin call running the pass now holds it: this look is skipped, the next finds the
        // job still due (or done) by the clock
        let Ok(run) = node.jobs.begin(ROWS, "the daily loop") else {
            continue;
        };
        match compact(&node, None, &run).await {
            Ok(o) => {
                if o.deleted_rows > 0 {
                    log::info!(
                        target: "azlin::compaction",
                        "compaction: {} events folded, {} archived, {} hourly, {} daily, {} disk rows, {} deleted",
                        o.events_folded, o.events_archived, o.stats_hourly, o.stats_daily, o.disks_daily, o.deleted_rows
                    );
                }
                node.jobs.ran(JOB, t);
            }
            Err(e) => {
                log::warn!(target: "azlin::compaction", "compaction: {e}");
                node.jobs.failed(JOB, interval, t);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// A control database that records the requests it gets and answers every statement of a
    /// transaction ok; `fail_at` makes the statement at that index of a transaction fail.
    struct Recorder {
        requests: Arc<Mutex<Vec<serde_json::Value>>>,
        fail_at: Option<usize>,
    }

    impl HttpPost for Recorder {
        fn post_json<'a>(
            &'a self,
            _url: &'a str,
            _bearer: Option<&'a str>,
            body: Vec<u8>,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<(u16, Vec<u8>), String>> + Send + 'a>,
        > {
            let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let steps = request["requests"][0]["batch"]["steps"]
                .as_array()
                .map_or(0, Vec::len);
            self.requests.lock().unwrap().push(request);
            // BEGIN, n statements, COMMIT, ROLLBACK: a step's result, or its error
            let ok = serde_json::json!({"cols": [], "rows": [], "affected_row_count": 1});
            let mut results = vec![ok; steps];
            let mut errors = vec![serde_json::Value::Null; steps];
            if let Some(i) = self.fail_at {
                // step 0 is BEGIN
                errors[i + 1] = serde_json::json!({"message": "disk I/O error"});
                results[i + 1] = serde_json::Value::Null;
            }
            if let Some(last) = results.last_mut() {
                // ROLLBACK runs only when something failed
                *last = serde_json::Value::Null;
            }
            let answer = serde_json::json!({"results": [
                {"type": "ok", "response": {"type": "batch", "result": {
                    "step_results": results, "step_errors": errors}}},
                {"type": "ok", "response": {"type": "close"}},
            ]});
            Box::pin(async move { Ok((200, serde_json::to_vec(&answer).unwrap())) })
        }
    }

    fn recorder(fail_at: Option<usize>) -> (Client<Recorder>, Arc<Mutex<Vec<serde_json::Value>>>) {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let db = Recorder {
            requests: requests.clone(),
            fail_at,
        };
        (Client::new(db, "libsql://db.example", None), requests)
    }

    /// REVIEW28 B3-9: a fold - the rollups' upserts and the delete of the raw rows they replace -
    /// was an `execute_many`, each statement on its own: a failure between the upserts
    /// (`count = count + excluded.count`) and the delete folded the same rows again and doubled
    /// the counts. `commit_fold` sends them as one transaction (BEGIN, the statements in order,
    /// COMMIT, and a ROLLBACK for when that fails) in one request, and a statement that fails
    /// fails the fold. RED by reasoning: `execute_many` sends one `execute` per statement and no
    /// BEGIN, so the first assertion on the request's kind fails.
    #[tokio::test]
    async fn b3_9_a_fold_is_one_transaction_that_a_failing_statement_fails_whole() {
        let fold = vec![
            Stmt::new(
                "insert into event_rollups(day) values(?)",
                args!["2026-11-01"],
            ),
            Stmt::new(
                "insert into event_rollups(day) values(?)",
                args!["2026-11-02"],
            ),
            Stmt::new("delete from node_events where id in (1,2,3)", vec![]),
        ];
        let (client, requests) = recorder(None);
        commit_fold(&client, &fold).await.unwrap();
        {
            // the guard lives in this block, not across the await below
            let sent = requests.lock().unwrap();
            assert_eq!(sent.len(), 1, "one request for the whole fold");
            let batch = &sent[0]["requests"][0];
            assert_eq!(
                batch["type"], "batch",
                "a transaction, not one execute per statement"
            );
            let sql: Vec<&str> = batch["batch"]["steps"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s["stmt"]["sql"].as_str().unwrap())
                .collect();
            assert!(sql[0].starts_with("BEGIN"), "{sql:?}");
            assert_eq!(
                &sql[1..4],
                [
                    "insert into event_rollups(day) values(?)",
                    "insert into event_rollups(day) values(?)",
                    "delete from node_events where id in (1,2,3)",
                ]
            );
            assert_eq!(&sql[4..], ["COMMIT", "ROLLBACK"], "{sql:?}");
        }
        // the delete fails: the fold fails, and its upserts are not left to be counted twice
        let (client, _) = recorder(Some(2));
        let failed = commit_fold(&client, &fold).await;
        assert!(
            failed.as_ref().is_err_and(|e| e.contains("disk I/O error")),
            "{failed:?}"
        );
    }

    #[test]
    fn a_day_with_more_events_than_a_batch_is_folded_in_parts_not_skipped_for_ever() {
        // A full batch of one day is folded now. If it waited as "continuing beyond this batch",
        // the next pass would read the same rows, and one busy day would stop all compaction.
        assert!(fold_day_now("2026-10-09", "2026-10-09", true, 1));
        // a batch that ends inside its last day leaves that day for the next pass
        assert!(!fold_day_now("2026-10-10", "2026-10-10", true, 2));
        assert!(fold_day_now("2026-10-09", "2026-10-10", true, 2));
        // a batch that is not full holds whole days
        assert!(fold_day_now("2026-10-10", "2026-10-10", false, 2));
    }
}
