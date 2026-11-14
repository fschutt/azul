//! The invariants I1-I9 of §16.4, checked after every chaos scenario with evidence.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use azlin_proto::paging::{BlockHealth, NodeHealth};
use azlin_proto::units::{ByteSize, Millis};

use super::dev_helpers::{node_status, DevView};
use super::load::Ledger;
use super::window::{self, Verdict, Window};
use super::{header, proof, send, Suite, Target};

#[derive(Debug, Clone)]
pub struct Expect {
    /// Nodes that were down at the worst moment of the scenario.
    pub nodes_down: usize,
    pub m: usize,
    pub expect_page: bool,
    /// Operations must have succeeded after retries (one failure or less).
    pub expect_serving: bool,
    /// A double fault may legitimately answer `integrity` for some reads.
    pub allow_integrity: bool,
    /// Error classes the scenario may produce besides the always-allowed ones.
    pub allowed_errors: Vec<String>,
    /// On a v1 store, I5 waits until no placement group is below this many shards: 6 when the
    /// store heals completely, 5 when a scenario leaves a disk out on purpose.
    pub heal_to: u8,
    /// Writes may be refused while the fault holds: a v1 store with one of its three servers
    /// (its datacenter) down acks no write at 4 of 6 and waits 5 minutes before it writes 3 + 3
    /// into the other two (planning/architecture.md §2.12), so S3 clients see
    /// `503 SlowDown` meanwhile. Reads go on; I6 then counts failed reads only, I7 takes the
    /// writes' 503s.
    pub writes_wait: bool,
    /// The window of the fault the scenario injected, when writes must go on while it holds
    /// (REVIEW28 C3-2): the invariants then check that the load acknowledged writes INSIDE it, so a
    /// fault that ran over a quiet load (the write budget spent, every write refused) is NOT RUN
    /// instead of judged. None for a scenario whose design refuses writes meanwhile.
    pub fault_window: Option<Window>,
}

impl Default for Expect {
    fn default() -> Self {
        Expect {
            nodes_down: 1,
            m: 1,
            expect_page: false,
            expect_serving: true,
            allow_integrity: false,
            allowed_errors: vec![],
            heal_to: 6,
            writes_wait: false,
            fault_window: None,
        }
    }
}

/// RSS and file descriptors of the node processes, sampled every 10 s (I9), and the block's
/// pages as the paging rules see them at each sample since the scenario began (I8: a page raised
/// during the fault and gone after the heal is seen).
#[derive(Default)]
pub struct Resources {
    pub samples: Mutex<Vec<(String, u64, u64)>>,
    /// The page keys of each sample since [`Resources::begin_scenario`].
    pub pages: Mutex<Vec<Vec<String>>>,
}

impl Resources {
    /// A scenario starts: the page samples of the one before are dropped.
    pub fn begin_scenario(&self) {
        self.pages.lock().expect("lock").clear();
    }

    /// How many page samples the scenario has, and every page key one of them saw.
    pub fn pages_seen(&self) -> (usize, std::collections::BTreeSet<String>) {
        let p = self.pages.lock().expect("lock");
        (p.len(), p.iter().flatten().cloned().collect())
    }

    pub fn sample(&self, dev: &DevView) {
        for (name, pid) in dev.node_pids() {
            // a reading that failed is no sample (it was one of 0 bytes and 0 descriptors)
            if let Some((rss, fds)) = proc_stats(pid) {
                self.samples.lock().expect("lock").push((name, rss, fds));
            }
        }
    }
    pub fn spawn_sampler(self: &Arc<Self>, dev: DevView) -> tokio::task::JoinHandle<()> {
        let me = self.clone();
        tokio::spawn(async move {
            let first = Arc::new(dev);
            loop {
                // the environment's nodes as they are now: a store scenario of stage 1' grows it
                // from one server to three after the sampler started, and I9 then found n2 with
                // no sample (TESTROUND28)
                let dev = DevView::load()
                    .map(Arc::new)
                    .unwrap_or_else(|_| first.clone());
                // the sample runs ps / lsof on macOS: off the runtime's threads
                let (m, d) = (me.clone(), dev.clone());
                let _ = tokio::task::spawn_blocking(move || m.sample(&d)).await;
                // a reading that failed is no sample (I8 needs one)
                if let Ok(pages) = pages_from_turso(&dev).await {
                    let keys = pages.into_iter().map(|p| p.key).collect();
                    me.pages.lock().expect("lock").push(keys);
                }
                tokio::time::sleep(Duration::from_secs(10)).await;
            }
        })
    }
}

/// The resident memory of process `pid` in bytes; None when it cannot be read (no sample, never
/// a 0). It runs `ps` and `lsof` on macOS: call it off the runtime's threads.
pub fn rss_bytes(pid: u32) -> Option<ByteSize> {
    proc_stats(pid).map(|(rss, _)| ByteSize::new(rss))
}

#[cfg(target_os = "linux")]
fn proc_stats(pid: u32) -> Option<(u64, u64)> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let rss_kb: u64 = status
        .lines()
        .find(|l| l.starts_with("VmRSS:"))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|v| v.parse().ok())?;
    let fds = std::fs::read_dir(format!("/proc/{pid}/fd")).ok()?.count() as u64;
    Some((rss_kb * 1024, fds))
}

/// macOS has no /proc: `ps` gives the RSS (KiB) and `lsof` the open descriptors (one `f` line
/// each), so I9 measures the nodes here too instead of passing on zeros.
#[cfg(target_os = "macos")]
fn proc_stats(pid: u32) -> Option<(u64, u64)> {
    let run = |cmd: &str, args: &[&str]| {
        crate::ctx::command(cmd)
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
    };
    let pid = pid.to_string();
    let rss_kb: u64 = run("ps", &["-o", "rss=", "-p", &pid])?
        .trim()
        .parse()
        .ok()?;
    let fds = run("lsof", &["-n", "-P", "-p", &pid, "-Ff"])?
        .lines()
        .filter(|l| l.starts_with('f'))
        .count() as u64;
    Some((rss_kb * 1024, fds))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn proc_stats(_pid: u32) -> Option<(u64, u64)> {
    None
}

fn expect(cond: bool, msg: String) -> Result<(), String> {
    if cond {
        Ok(())
    } else {
        Err(msg)
    }
}

/// Waits until every node reports ready (`/health` 200) or the timeout passes.
pub async fn wait_healthy(dev: &DevView, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let mut all = true;
        for n in &dev.nodes {
            let half = Duration::from_millis(500);
            if !crate::ctl::ops::dev_admin_wait(n, half, true).await {
                all = false;
            }
        }
        if all {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// Waits until every node's `missing_pieces` for its slot is 0 (I5). Returns the last values;
/// a node that does not answer is not repaired (-1).
pub async fn wait_repaired(dev: &DevView, timeout: Duration) -> (bool, Vec<(String, i64)>) {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let mut vals = Vec::new();
        let mut done = !dev.nodes.is_empty();
        for n in &dev.nodes {
            let m = node_status(n).await.map_or(-1, |v| v.missing_pieces);
            if m != 0 {
                done = false;
            }
            vals.push((n.name.clone(), m));
        }
        if done {
            return (true, vals);
        }
        if tokio::time::Instant::now() >= deadline {
            return (false, vals);
        }
        let _ = super::dev_helpers::kick_repair(dev).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

pub async fn check_all(
    t: &Target,
    dev: &DevView,
    ledger: &Ledger,
    exp: &Expect,
    res: &Resources,
    suite: &mut Suite,
) {
    // this ledger is judged from here on: a load whose ledger no `check_all` (or waiver) ran over
    // is an unfinished load, `stop()` or not (REVIEW28 C3-1)
    ledger.judged();
    // the invariants judge what the load did: a load that did nothing makes every one of them
    // pass over nothing (ARCH27 RF11)
    suite
        .run_text("the load ran and acknowledged writes", || async {
            let ops = ledger.ops.load(Ordering::Relaxed);
            let writes = ledger.writes.lock().expect("lock").len();
            expect(ops > 0, "the load ran no operation".into())?;
            proof::seen(writes, "acknowledged writes", format!("{ops} operations"))
        })
        .await;
    // REVIEW28 C3-2: the fault's window held writes, or its invariants judged a quiet store
    if let Some(w) = &exp.fault_window {
        // what the window saw, said whatever the verdict: the writes acknowledged from its opening
        // to the clearing of the fault (or now), and how long it lasted
        let to = w.lifted_at().unwrap_or_else(window::now);
        let wrote = ledger.writes_acked_between(w.from(), to);
        suite.judge(
            "the load wrote through the fault window",
            Instant::now(),
            through_the_window(w, &ledger.acked_stamps()),
            format!(
                "{wrote} PUTs, multiparts and DELETEs acknowledged in the {} s the fault held",
                w.length(window::now()).whole_secs().get()
            ),
        );
    }
    // I1: every acknowledged write reads back with the same bytes
    suite
        .run_text("I1 no acknowledged write is lost", || async {
            let writes: Vec<(String, super::load::Rec)> = ledger
                .writes
                .lock()
                .expect("lock")
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let mut lost = Vec::new();
            let mut wrong = Vec::new();
            let mut checked = 0;
            for (key, rec) in &writes {
                let mut last = 0;
                let mut ok = false;
                for _ in 0..6 {
                    match send(&t.http, t.client.get_object((t.now)(), key, None, vec![])).await {
                        Ok(r) if r.0 == 200 => {
                            if blake3::hash(&r.2).as_bytes() != &rec.blake3 {
                                wrong.push(key.clone());
                            }
                            ok = true;
                            break;
                        }
                        Ok(r) => {
                            last = r.0;
                            if r.0 == 404 {
                                break;
                            }
                        }
                        Err(_) => last = 0,
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
                if !ok {
                    lost.push(format!("{key} ({last})"));
                }
                checked += 1;
            }
            expect(
                lost.is_empty(),
                format!(
                    "{} of {checked} lost: {:?}",
                    lost.len(),
                    lost.iter().take(5).collect::<Vec<_>>()
                ),
            )?;
            expect(
                wrong.is_empty(),
                format!(
                    "{} wrong bytes: {:?}",
                    wrong.len(),
                    wrong.iter().take(5).collect::<Vec<_>>()
                ),
            )?;
            proof::seen(checked, "objects read back", "every one with its bytes")
        })
        .await;

    // I1b: an acknowledged delete stays deleted, through the balancer and through every node: a
    // deleted object that came back after a repair, a restart or a restore passed I1
    // (TESTREVIEW27 i1b_acknowledged_deletes_stay_deleted)
    suite
        .run_text("I1b acknowledged deletes stay deleted", || async {
            let deleted: Vec<String> = {
                let writes = ledger.writes.lock().expect("lock");
                ledger
                    .deleted
                    .lock()
                    .expect("lock")
                    .iter()
                    .filter(|k| !writes.contains_key(*k))
                    .cloned()
                    .collect()
            };
            let mut back = Vec::new();
            let mut asked = 0;
            for key in &deleted {
                let mut clients = vec![("the balancer".to_string(), t.client.clone())];
                clients.extend(t.nodes.iter().map(|n| (n.clone(), t.for_node(n))));
                for (who, c) in &clients {
                    // a 200 is the key back; a 404 is an answer that it is gone; a node that
                    // does not answer (one the scenario left down) serves nothing to count
                    for _ in 0..6 {
                        match send(&t.http, c.head_object((t.now)(), key)).await {
                            Ok(r) if r.0 == 404 => {
                                asked += 1;
                                break;
                            }
                            Ok(r) if r.0 == 200 => {
                                back.push(format!("{key} via {who}: 200, it came back"));
                                break;
                            }
                            _ => tokio::time::sleep(Duration::from_millis(500)).await,
                        }
                    }
                }
            }
            expect(
                back.is_empty(),
                format!(
                    "{} deleted keys came back: {:?}",
                    back.len(),
                    back.iter().take(5).collect::<Vec<_>>()
                ),
            )?;
            proof::seen(asked, "answers that a deleted key is gone", String::new())?;
            proof::seen(
                deleted.len(),
                "deleted objects",
                format!("{asked} answers 404, none came back"),
            )
        })
        .await;

    // I1c: after the fault the store takes a write again and reads it back: a run whose every
    // PUT failed passed I1 over the writes from before the fault (TESTREVIEW27
    // i1_nonempty_and_post_fault)
    suite
        .run_text(
            "I1c a write after the fault is acknowledged and reads back",
            || async {
                let key = format!(
                    "chaos-after/{}",
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_nanos())
                );
                let body = super::super::canary::pattern(&key, ByteSize::of_len(64 * 1024 + 7));
                let wait = if exp.writes_wait { 360 } else { 120 };
                let deadline = Instant::now() + Duration::from_secs(wait);
                loop {
                    let put = send(
                        &t.http,
                        t.client.put_object(
                            (t.now)(),
                            &key,
                            body.clone(),
                            "application/octet-stream",
                            vec![],
                        ),
                    )
                    .await;
                    match put {
                        Ok(r) if r.0 == 200 => break,
                        other if Instant::now() > deadline => {
                            return Err(format!(
                                "no write acknowledged after the fault: {:?}",
                                other.map(|r| r.0).map_err(|e| e.to_string())
                            ))
                        }
                        _ => tokio::time::sleep(Duration::from_secs(2)).await,
                    }
                }
                let got = send(&t.http, t.client.get_object((t.now)(), &key, None, vec![]))
                    .await
                    .map_err(|e| e.to_string())?;
                expect(got.0 == 200, format!("GET {key}: {}", got.0))?;
                expect(got.2 == body, format!("GET {key}: other bytes"))?;
                let _ = send(&t.http, t.client.delete_object((t.now)(), &key)).await;
                Ok(format!("{key} written and read back"))
            },
        )
        .await;

    suite
        .run_text("I2 never wrong bytes during the run", || async {
            let w = ledger.wrong_bytes.load(Ordering::Relaxed);
            let l = ledger.lost_reads.load(Ordering::Relaxed);
            expect(w == 0, format!("{w} reads returned wrong bytes"))?;
            expect(
                l == 0,
                format!("{l} reads of acknowledged keys answered 404"),
            )?;
            Ok(ledger.summary())
        })
        .await;

    suite
        .run_text("I3 hot keys are linearizable (CAS history)", || async {
            let hist = ledger.history.lock().expect("lock").clone();
            let mut total = 0;
            for (key, events) in &hist {
                total += events.len();
                super::linearizability::check(events, None).map_err(|e| format!("{key}: {e}"))?;
            }
            proof::seen(
                total,
                "CAS operations",
                format!("over {} hot keys", hist.len()),
            )
        })
        .await;

    let i4 = "I4 every node agrees on Size, LastModified and ETag";
    if t.nodes.len() < 2 {
        suite.skip_for(
            i4,
            proof::Unrun::OneNode,
            "skipped: one node: nothing to compare across nodes",
        );
    } else {
        suite
            .run_text(i4, || async {
                // every acknowledged key, not 20 of them in hash order (TESTREVIEW27
                // i4_all_keys_all_nodes)
                let keys: Vec<String> = ledger
                    .writes
                    .lock()
                    .expect("lock")
                    .keys()
                    .cloned()
                    .collect();
                // every node answers for every key: a node that does not (an error, a 404, a
                // 503) disagrees, it is not left out of the comparison (ARCH27 K13: only the
                // nodes that answered 200 were compared, so one node answering passed)
                // the nodes as they are now: node-replace's n3r took n3's slot on another port,
                // and the target still named n3's (TESTROUND28)
                let nodes: Vec<String> = DevView::load()
                    .map(|d| {
                        d.nodes
                            .iter()
                            .map(|n| format!("http://127.0.0.1:{}", n.s3))
                            .collect()
                    })
                    .unwrap_or_else(|_| t.nodes.clone());
                let mut disagreements = Vec::new();
                let mut compared = 0;
                for key in &keys {
                    let mut seen: Vec<(String, String, String, String)> = Vec::new();
                    for n in &nodes {
                        let c = t.for_node(n);
                        let answer = match send(&t.http, c.head_object((t.now)(), key)).await {
                            Ok(r) if r.0 == 200 => (
                                header(&r.1, "content-length").unwrap_or("").to_string(),
                                header(&r.1, "last-modified").unwrap_or("").to_string(),
                                header(&r.1, "etag").unwrap_or("").to_string(),
                            ),
                            Ok(r) => (format!("status {}", r.0), String::new(), String::new()),
                            Err(e) => (format!("no answer: {e}"), String::new(), String::new()),
                        };
                        seen.push((n.clone(), answer.0, answer.1, answer.2));
                    }
                    compared += seen.len().saturating_sub(1);
                    if seen
                        .windows(2)
                        .any(|w| (w[0].1 != w[1].1) || (w[0].2 != w[1].2) || (w[0].3 != w[1].3))
                    {
                        disagreements.push(format!("{key}: {seen:?}"));
                    }
                }
                expect(
                    disagreements.is_empty(),
                    format!("{:?}", disagreements.iter().take(3).collect::<Vec<_>>()),
                )?;
                proof::seen(
                    compared,
                    "node pairs compared",
                    format!("{} keys over {} nodes", keys.len(), t.nodes.len()),
                )
            })
            .await;
    }

    // the v1 store heals by placement group, the block store by missing pieces
    // which store the environment runs: a node that does not say is a failed check (it read as
    // the block store before)
    let v1 = match super::store_view::is_v1(dev).await {
        Ok(v) => v,
        Err(e) => {
            suite.add(
                "which store the environment runs",
                std::time::Instant::now(),
                Err(e),
            );
            false
        }
    };
    if v1 {
        let what = format!("I5 it heals: every PG back to {} of 6", exp.heal_to);
        suite
            .run_text(&what, || {
                super::store_view::wait_pgs(dev, exp.heal_to, Duration::from_secs(300))
            })
            .await;
    }
    if !v1 {
        suite
            .run_text("I5 it heals: missing_pieces reaches 0", || async {
                let (ok, vals) = wait_repaired(dev, Duration::from_secs(180)).await;
                expect(ok, format!("missing pieces after 180 s: {vals:?}"))?;
                let mut garbage = Vec::new();
                for n in &dev.nodes {
                    let v = node_status(n).await?;
                    garbage.push(format!(
                        "{}:{}",
                        n.name,
                        v.garbage_bytes
                            .map_or("unread".to_string(), |g| g.get().to_string())
                    ));
                }
                proof::seen(
                    vals.len(),
                    "nodes repaired",
                    format!("garbage {}", garbage.join(" ")),
                )
            })
            .await;
    }

    suite
        .run_text("I6 availability matches the design", || async {
            let failed = ledger.failed_ops.load(Ordering::Relaxed);
            let failed_writes = ledger.failed_writes.load(Ordering::Relaxed);
            let ops = ledger.ops.load(Ordering::Relaxed);
            let max_ms = ledger.max_latency_ms.load(Ordering::Relaxed);
            expect(ops > 0, "no operations ran".into())?;
            if exp.expect_serving {
                let counted = if exp.writes_wait {
                    failed.saturating_sub(failed_writes)
                } else {
                    failed
                };
                expect(
                    counted == 0,
                    format!(
                        "{counted} of {ops} operations failed after retries{} ({})",
                        if exp.writes_wait { " (reads)" } else { "" },
                        ledger.summary()
                    ),
                )?;
            }
            expect(
                max_ms < 60_000,
                format!("an operation hung for {max_ms} ms"),
            )?;
            Ok(format!("{ops} ops, {failed} failed, max {max_ms} ms"))
        })
        .await;

    suite
        .run_text("I7 only the expected error codes", || async {
            let errs = ledger.errors.lock().expect("lock").clone();
            let mut allowed: Vec<String> = vec![
                "503/unavailable".into(),
                "transport".into(),
                "timeout".into(),
                "503/maintenance".into(),
                "get-404".into(),
                "put-412".into(),
            ];
            allowed.extend(exp.allowed_errors.iter().cloned());
            if exp.writes_wait {
                allowed.push("put-503".into());
                allowed.push("delete-503".into());
            }
            // a double fault (more nodes down than parity) may legitimately answer integrity, and
            // a GET of a chunk below 4 shards answers 503 until the off-site copy brings it back
            if exp.allow_integrity || exp.nodes_down > exp.m {
                allowed.push("500/integrity".into());
                allowed.push("get-500".into());
                allowed.push("get-503".into());
            }
            // an allowed class ending in `*` takes every class it starts (`put-50*`)
            let fits = |k: &str, a: &str| match a.strip_suffix('*') {
                Some(prefix) => k.starts_with(prefix),
                None => k == a,
            };
            let unexpected: Vec<String> = errs
                .iter()
                .filter(|(k, _)| !allowed.iter().any(|a| fits(k, a)))
                .map(|(k, v)| format!("{k}:{v}"))
                .collect();
            expect(
                unexpected.is_empty(),
                format!("unexpected errors {unexpected:?}"),
            )?;
            Ok(format!("{:?}", errs))
        })
        .await;

    suite
        .run_text(
            "I8 paging: one failure no page, a second exactly one",
            || async {
                if v1 {
                    // the v1 store pages through the watcher's PG rules, not the block rules
                    if exp.expect_page {
                        let open = super::store_view::open_alerts(dev).await?;
                        let critical = open.iter().any(|id| {
                            azlin_proto::alerts::Class::from_id(id)
                                .map(|c| {
                                    c.rule().severity == azlin_proto::alerts::Severity::Critical
                                })
                                .unwrap_or(false)
                        });
                        expect(critical, format!("expected a page, open: {open:?}"))?;
                        return Ok(format!("paged: {open:?}"));
                    }
                    return super::store_view::expect_no_page(dev).await;
                }
                // TESTREVIEW27 invariants.rs:418 (i8_pages_sampled_at_worst): the pages of every
                // sample since the scenario began, the fault's worst moment among them, and the
                // pages now; a page raised during the fault and resolved by the heal counts
                let now: Vec<String> = pages_from_turso(dev)
                    .await?
                    .into_iter()
                    .map(|p| p.key)
                    .collect();
                let (samples, mut seen) = res.pages_seen();
                proof::seen(samples, "page samples during the scenario", String::new())?;
                seen.extend(now.iter().cloned());
                if exp.expect_page {
                    expect(
                        seen.len() == 1,
                        format!("expected exactly one page, saw {seen:?} over {samples} samples"),
                    )?;
                } else {
                    expect(
                        seen.is_empty(),
                        format!("expected no page, saw {seen:?} over {samples} samples"),
                    )?;
                }
                Ok(format!("{} page(s) over {samples} samples", seen.len()))
            },
        )
        .await;

    suite
        .run_text("I9 resources stay bounded", || async {
            // one sample more as the scenario ends, of the nodes there are now (a node that
            // replaced another, a scenario shorter than two rounds of the sampler: turso-stale
            // ended with one sample; TESTROUND28)
            let now = DevView::load().unwrap_or_else(|_| dev.clone());
            let of_now = now.clone();
            let last = tokio::task::spawn_blocking(move || {
                let r = Resources::default();
                r.sample(&of_now);
                r.samples
                    .into_inner()
                    .map_err(|_| "the last sample's lock was poisoned".to_string())
            })
            .await
            .map_err(|e| format!("the last sample: {e}"))??;
            res.samples.lock().expect("lock").extend(last);
            let samples = res.samples.lock().expect("lock").clone();
            // every node sampled at least twice: a leak shows between two samples (it passed
            // with no sample at all)
            for n in &now.nodes {
                let of = samples.iter().filter(|s| s.0 == n.name).count();
                expect(
                    of >= 2,
                    format!("{}: {of} samples of its RSS and descriptors", n.name),
                )?;
            }
            let max_rss = samples.iter().map(|s| s.1).max().unwrap_or(0);
            let cap = 3u64 * 1024 * 1024 * 1024;
            expect(
                max_rss < cap,
                format!("RSS reached {}", azinit::util::human_bytes(max_rss)),
            )?;
            let mut leak = Vec::new();
            for n in &now.nodes {
                let of: Vec<u64> = samples
                    .iter()
                    .filter(|s| s.0 == n.name)
                    .map(|s| s.2)
                    .collect();
                if let (Some(first), Some(last)) = (of.first(), of.last()) {
                    if *last > first + 300 {
                        leak.push(format!("{}: fds {first} -> {last}", n.name));
                    }
                }
            }
            expect(leak.is_empty(), format!("{leak:?}"))?;
            proof::seen(
                samples.len(),
                "samples",
                format!("max RSS {}", azinit::util::human_bytes(max_rss)),
            )
        })
        .await;
}

/// How long a quiet stretch of a fault window may last before the load counts as not having
/// written through it.
const WRITE_SLICE: Millis = Millis::new(10_000);

/// A fault window wants the load to have WRITTEN through it: an acknowledged PUT, multipart or
/// DELETE in every ten seconds of it. A window with a quiet stretch is NOT RUN: the fault ran
/// without the writes the invariants judge - the load had gone quiet (its write budget spent, or
/// every write refused) - and "it heals" over nothing written is vacuous. (A count alone is no
/// bound: the writes of the first seconds of a long window make it.)
fn through_the_window(w: &Window, acked: &[Millis]) -> Verdict {
    match w.observe_spread(acked, WRITE_SLICE, window::now()) {
        Some(o) => Verdict::Held(o),
        None => Verdict::NotRun(
            "a stretch of the fault window saw no acknowledged write: the load had gone quiet (write budget spent, or every write refused)",
        ),
    }
}

/// The watcher's view: node_status from Turso through the paging rules (§7.8).
pub async fn pages_from_turso(dev: &DevView) -> Result<Vec<azlin_proto::paging::Page>, String> {
    pages_from_turso_with(dev, azlin_proto::paging::HEARTBEAT_DOWN_SECS).await
}

pub async fn pages_from_turso_with(
    dev: &DevView,
    down_secs: azlin_proto::units::Secs,
) -> Result<Vec<azlin_proto::paging::Page>, String> {
    let ctl = dev.ctl();
    let statuses = ctl.statuses().await.map_err(|e| e.to_string())?;
    let nodes = ctl
        .nodes(Some(dev.block_id))
        .await
        .map_err(|e| e.to_string())?;
    let now = azinit::util::now();
    let health = BlockHealth {
        block_id: dev.block_id,
        name: dev.block.clone(),
        k: dev.k,
        m: dev.m,
        nodes: nodes
            .iter()
            .map(|n| {
                let st = statuses.iter().find(|s| s.node_id == n.id);
                NodeHealth {
                    node_id: n.id,
                    name: n.name.clone(),
                    heartbeat_age: st.and_then(|s| s.reported_at).map(|t| now - t),
                    ready: st.map(|s| s.ready).unwrap_or(false),
                    missing_pieces: st.and_then(|s| s.missing_pieces).unwrap_or(0),
                    pg_short_groups: st.and_then(|s| s.pg_short_groups).unwrap_or(0),
                    failed_disks: st
                        .and_then(|s| s.failed_disks.clone())
                        .map(|f| f.split(',').filter(|x| !x.is_empty()).count() as u32)
                        .unwrap_or(0),
                    smart_warning_disks: 0,
                    cert_expired: false,
                    joining: false,
                }
            })
            .collect(),
    };
    Ok(azlin_proto::paging::pages_with(&[health], down_secs))
}

#[cfg(test)]
mod window_tests {
    use super::*;

    fn every(step: u64, from: u64, upto: u64) -> Vec<Millis> {
        (from..upto)
            .step_by(step as usize)
            .map(Millis::new)
            .collect()
    }

    /// REVIEW28 C3-2: the load must write THROUGH a fault window. At HEAD it stopped writing about
    /// 21 s in and nothing asked: the late fault windows of the scenarios ran with no write in
    /// flight, and "it heals" was judged over a quiet store. A window whose load wrote for 21 s and
    /// then went quiet is NOT RUN - also when the writes of those seconds are many; writes before
    /// the window do not count; a write in every ten seconds is held.
    #[test]
    fn c3_2_a_fault_window_the_load_did_not_write_through_is_not_run() {
        let w = Window::in_tests(10_000, 110_000);
        let quiet_after_21_s = every(50, 0, 21_000);
        assert!(matches!(
            through_the_window(&w, &quiet_after_21_s),
            Verdict::NotRun(_)
        ));
        assert!(matches!(
            through_the_window(&w, &every(100, 0, 9_000)),
            Verdict::NotRun(_)
        ));
        let held = through_the_window(&w, &every(4_000, 10_000, 110_001));
        assert!(matches!(held, Verdict::Held(o) if o.n() == 26), "{held:?}");
        // a short window wants one write
        let short = Window::in_tests(0, 4_000);
        assert!(matches!(
            through_the_window(&short, &[Millis::new(5_000)]),
            Verdict::NotRun(_)
        ));
        assert!(matches!(
            through_the_window(&short, &[Millis::new(1)]),
            Verdict::Held(_)
        ));
    }
}
