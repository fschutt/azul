//! `azctl test soak --minutes N --seed S`: hours of random faults against a running environment
//! while a checker writes, reads back and verifies. A chaos monkey picks faults from a seeded
//! schedule (disk faults through `/admin/fault`, killed, frozen and power-cut nodes, clock jumps, a
//! stopped control plane, lossy links when the fault proxy runs), one at a time, each healed after
//! its time. The checker is the load generator, run in windows of a few minutes with keys of their
//! own, so each window's compare-and-swap history is checked for linearizability on its own; every
//! object a window had acknowledged is re-read in samples during the run and all of them at the
//! end. Every fault that should leave an event in Turso is checked for it.
//!
//! The report (`--report <file>`, JSON) says what ran, what was injected, what was lost, wrong,
//! not linearizable or silent, and the verdict; the drills in `local/drills/` read its verdict.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::json;

use super::super::dev::{self, DevNode};
use super::dev_helpers::{self as dh, DevView, Proxy};
use super::invariants::Resources;
use super::load::{LoadGen, LoadOpts};
use super::proof::{self, Unrun};
use super::store_view::{self as sv, kind as k};
use super::{send, Suite, Target};

#[derive(Debug, Clone)]
pub struct SoakOpts {
    pub minutes: u64,
    pub seed: u64,
    /// Minutes per checker window: each has its own keys and its own CAS history.
    pub window_minutes: u64,
    /// The chaos monkey runs (off: a plain soak under load).
    pub faults: bool,
    /// Faults per hour (on average; the schedule is seeded).
    pub faults_per_hour: u64,
    /// More workers, more small objects: the load the OOM drill wants.
    pub heavy: bool,
    /// Bytes the checker writes at most over the whole run (the dev disks are a laptop's).
    pub budget_bytes: u64,
}

impl Default for SoakOpts {
    fn default() -> Self {
        SoakOpts {
            minutes: 60,
            seed: 1,
            window_minutes: 10,
            faults: true,
            faults_per_hour: 20,
            heavy: false,
            budget_bytes: 2 << 30,
        }
    }
}

/// One fault the monkey injected.
#[derive(Debug, Clone, Serialize)]
pub struct FaultRec {
    /// Unix seconds when it began.
    pub at: i64,
    pub what: String,
    pub node: String,
    pub secs: u64,
    /// The `node_events` kinds it must leave in Turso.
    pub events: Vec<&'static str>,
    /// It did leave them (filled in at the end).
    pub reported: bool,
    /// The injection took (a disk fault the node accepted, a kill that found its process).
    pub injected: bool,
    /// What proves it changed something (a disk fault's changed I/Os, a process gone, a proxy
    /// rule's hits); None when nothing shows that it did.
    pub fired: Option<String>,
}

/// What a soak found.
#[derive(Debug, Default, Serialize)]
pub struct SoakReport {
    pub seed: u64,
    pub minutes: u64,
    pub windows: u64,
    pub ops: u64,
    pub failed_ops: u64,
    /// Objects acknowledged and still expected (not deleted afterwards).
    pub acked: u64,
    /// Re-reads of acknowledged objects during and after the run.
    pub reverified: u64,
    pub lost: Vec<String>,
    pub wrong: Vec<String>,
    pub not_linearizable: Vec<String>,
    pub faults: Vec<FaultRec>,
    /// Faults that left none of their events.
    pub silent: Vec<String>,
    pub max_rss: u64,
    /// Resource samples taken (none: the memory check had nothing to judge).
    pub rss_samples: u64,
    /// Compare-and-swaps that applied, over every window's history (none: the linearizability
    /// check judged an empty history).
    pub cas_applied: u64,
    pub fd_growth: Vec<String>,
    /// "ok" or "failed".
    pub verdict: String,
}

/// splitmix64: the monkey's schedule, the same for the same seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

/// The faults the monkey picks from, with the events each must leave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Monkey {
    DiskLatency,
    DiskEio,
    DiskRemoved,
    DiskFull,
    DiskBitflipReads,
    KillNode,
    FreezeNode,
    PowerCut,
    ClockJump,
    SqldDown,
    LossyLinks,
}

const MENU: [Monkey; 11] = [
    Monkey::DiskLatency,
    Monkey::DiskEio,
    Monkey::DiskRemoved,
    Monkey::DiskFull,
    Monkey::DiskBitflipReads,
    Monkey::KillNode,
    Monkey::FreezeNode,
    Monkey::PowerCut,
    Monkey::ClockJump,
    Monkey::SqldDown,
    Monkey::LossyLinks,
];

impl Monkey {
    fn events(self) -> Vec<&'static str> {
        match self {
            Monkey::DiskRemoved => vec![k::DISK_FAILED],
            Monkey::DiskFull => vec![k::DISK_FULL],
            _ => Vec::new(),
        }
    }
}

/// The monkey: one fault at a time from a seeded schedule until `stop`.
async fn monkey(
    dev: DevView,
    proxy: Option<Arc<Proxy>>,
    seed: u64,
    per_hour: u64,
    stop: Arc<AtomicBool>,
    log: Arc<Mutex<Vec<FaultRec>>>,
) {
    let mut rng = Rng(seed ^ 0x6D6F_6E6B_6579);
    let mean_secs = 3600 / per_hour.max(1);
    while !stop.load(Ordering::Relaxed) {
        // the gaps are exponential-ish: the minimum of two uniform draws, then the fault
        let gap = rng
            .below(mean_secs * 2)
            .min(rng.below(mean_secs * 2))
            .max(10);
        if sleep_or_stop(Duration::from_secs(gap), &stop).await {
            return;
        }
        let Some(node) = dev
            .nodes
            .get(rng.below(dev.nodes.len() as u64) as usize)
            .cloned()
        else {
            return;
        };
        // a data disk besides the first; none when the node does not say (a disk fault then is
        // not injected, not one on a made-up label)
        let target_disk = match sv::disk_labels(&node).await {
            Ok(disks) => disks
                .get(1 + rng.below(disks.len().saturating_sub(1) as u64) as usize)
                .cloned(),
            Err(e) => {
                say!("  soak: the disks of {}: {e}", node.name);
                None
            }
        };
        let disk = target_disk.clone().unwrap_or_else(|| "no disk".into());
        let pick = MENU[rng.below(MENU.len() as u64) as usize];
        let secs = 30 + rng.below(240);
        let mut rec = FaultRec {
            at: azinit::util::now(),
            what: format!("{pick:?}"),
            node: node.name.clone(),
            secs,
            events: pick.events(),
            reported: false,
            injected: false,
            fired: None,
        };
        let fault_disk = |f: serde_json::Value| {
            let (node, d) = (&node, target_disk.clone());
            async move {
                match d {
                    Some(d) => sv::disk_fault(node, &d, f).await,
                    None => Err("no data disk to fault".to_string()),
                }
            }
        };
        let result: Result<(), String> = match pick {
            Monkey::DiskLatency => {
                rec.what = format!("{disk}: latency");
                fault_disk(json!({"latency": {"base_ms": 20, "jitter_ms": 200, "spike_per_million": 20000, "spike_ms": 2000}, "seed": rng.next()})).await
            }
            Monkey::DiskEio => {
                rec.what = format!("{disk}: 1 % EIO");
                fault_disk(json!({"read_eio": {"per_million": 10000}, "write_eio": {"per_million": 10000}, "seed": rng.next()})).await
            }
            Monkey::DiskRemoved => {
                rec.what = format!("{disk}: pulled");
                fault_disk(json!({"removed": true})).await
            }
            Monkey::DiskFull => {
                rec.what = format!("{disk}: full");
                fault_disk(json!({"enospc": true})).await
            }
            Monkey::DiskBitflipReads => {
                rec.what = format!("{disk}: 5 bit flips on read");
                fault_disk(json!({"bitflip_reads": 5})).await
            }
            Monkey::KillNode => dh::kill_node(&node, true).map(|_| ()),
            Monkey::FreezeNode => {
                rec.secs = 5 + rng.below(10);
                dh::signal_node(&node, "STOP").map(|_| ())
            }
            Monkey::PowerCut => {
                // without tracking the cut takes only what lying disks wrote; it still cuts
                if let Err(e) = dh::set_fault(&node, json!({"track_unsynced": true})).await {
                    say!("  soak: tracking unsynced writes on {}: {e}", node.name);
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
                // the node dies without answering: a transport error is the expected reply, and
                // its process gone is the proof
                let _ = dh::set_fault(
                    &node,
                    json!({"power_cut": {"torn_tail": rng.below(2) == 0, "seed": rng.next()}}),
                )
                .await;
                wait_gone(&node, Duration::from_secs(30)).await
            }
            Monkey::ClockJump => {
                let by = if rng.below(2) == 0 { 300 } else { -300 };
                rec.what = format!("clock {by:+} s");
                dh::set_fault(&node, json!({"clock_offset": by})).await
            }
            Monkey::SqldDown => {
                rec.node = "control plane".into();
                dh::stop_sqld().map(|_| ())
            }
            Monkey::LossyLinks => match &proxy {
                Some(p) => {
                    rec.what = "5 % of cluster transfers reset".into();
                    let mut r = Ok(());
                    for n in &dev.nodes {
                        if let Some(port) = n.proxy_port {
                            r = r.and(p.rule(port, json!({"loss_pct": 5, "latency_ms": 20})).await);
                        }
                    }
                    r
                }
                None => {
                    rec.what = "lossy links (skipped: no fault proxy)".into();
                    Ok(())
                }
            },
        };
        rec.injected = result.is_ok();
        if let Err(e) = &result {
            rec.what = format!("{} (not injected: {e})", rec.what);
            rec.events.clear();
        }
        say!("  soak: {} on {} for {} s", rec.what, rec.node, rec.secs);
        let stopped = sleep_or_stop(Duration::from_secs(rec.secs), &stop).await;
        if rec.injected {
            rec.fired = fired(&node, target_disk.as_deref(), pick, proxy.as_deref()).await;
        }
        log.lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(rec.clone());
        heal(&dev, &node, pick, proxy.as_deref()).await;
        if stopped {
            return;
        }
    }
}

/// Waits until `node`'s process is gone, at most `limit`: a power cut's proof.
async fn wait_gone(node: &DevNode, limit: Duration) -> Result<(), String> {
    let pid = dh::node_pid(node).ok_or_else(|| format!("{}: no pid file", node.name))?;
    let until = Instant::now() + limit;
    while dev::pid_alive(pid) {
        if Instant::now() > until {
            return Err(format!(
                "{} still runs {} s after the cut",
                node.name,
                limit.as_secs()
            ));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    Ok(())
}

/// What shows that an injected fault changed something, read before it is healed: the disk
/// fault's changed I/Os, the proxy rules' hits; a kill, a cut, a freeze and a stopped control
/// plane proved themselves when they were injected.
async fn fired(
    node: &DevNode,
    disk: Option<&str>,
    pick: Monkey,
    proxy: Option<&Proxy>,
) -> Option<String> {
    match pick {
        Monkey::DiskLatency
        | Monkey::DiskEio
        | Monkey::DiskRemoved
        | Monkey::DiskFull
        | Monkey::DiskBitflipReads => {
            let disk = disk?;
            let st = dh::node_status(node).await.ok()?;
            let hits = st.fault_state.disks.get(disk)?.hits;
            (hits > 0).then(|| format!("{hits} I/Os of {disk} changed"))
        }
        Monkey::KillNode | Monkey::PowerCut => Some("its process was gone".into()),
        Monkey::FreezeNode => Some("SIGSTOP reached its process".into()),
        Monkey::SqldDown => Some("sqld was stopped".into()),
        Monkey::ClockJump => Some("the node took the offset".into()),
        Monkey::LossyLinks => {
            let hits: u64 = proxy?.status().await.ok()?.hits.values().sum();
            (hits > 0).then(|| format!("{hits} connections shaped"))
        }
    }
}

/// Sleeps, or returns early with true once `stop` is set.
async fn sleep_or_stop(d: Duration, stop: &AtomicBool) -> bool {
    let until = Instant::now() + d;
    while Instant::now() < until {
        if stop.load(Ordering::Relaxed) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    stop.load(Ordering::Relaxed)
}

/// Undoes one fault: faults cleared, a stopped node restarted, a frozen one thawed, the control
/// plane started, the proxy cleared.
async fn heal(dev: &DevView, node: &DevNode, pick: Monkey, proxy: Option<&Proxy>) {
    match pick {
        Monkey::KillNode | Monkey::PowerCut => {
            if let Err(e) = dh::restart_node(dev, node) {
                say!("  soak: restarting {}: {e:#}", node.name);
            }
        }
        Monkey::FreezeNode => {
            if let Err(e) = dh::signal_node(node, "CONT") {
                say!("  soak: thawing {}: {e}", node.name);
            }
        }
        Monkey::SqldDown => {
            if let Err(e) = dh::start_sqld() {
                say!("  soak: starting sqld: {e:#}");
            }
        }
        Monkey::LossyLinks => {
            if let Some(p) = proxy {
                if let Err(e) = p.clear().await {
                    say!("  soak: clearing the proxy: {e}");
                }
            }
        }
        _ => {}
    }
    if let Err(e) = dh::set_fault(node, json!({"clear": true})).await {
        // a node that is still coming back takes the clear on its next start (faults live in
        // its memory only), so a failed clear here loses nothing
        say!("  soak: clearing {}: {e}", node.name);
    }
}

/// Reads one acknowledged object back, with retries while a fault may still hold: Ok(true) when
/// its bytes match, Ok(false) when they differ, Err when it cannot be read at all.
async fn read_back(t: &Target, key: &str, hash: &[u8; 32]) -> Result<bool, String> {
    let mut last = String::new();
    for attempt in 0..12 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
        match send(&t.http, t.client.get_object((t.now)(), key, None, vec![])).await {
            Ok(r) if r.0 == 200 => return Ok(blake3::hash(&r.2).as_bytes() == hash),
            Ok(r) => last = format!("{}", r.0),
            Err(e) => last = format!("{e:#}"),
        }
    }
    Err(last)
}

pub async fn run(
    dev: &DevView,
    target: &Target,
    proxy: Option<Proxy>,
    res: Arc<Resources>,
    o: &SoakOpts,
) -> (Suite, SoakReport) {
    let mut suite = Suite::new(&format!("soak/seed-{}", o.seed));
    let mut report = SoakReport {
        seed: o.seed,
        minutes: o.minutes,
        ..Default::default()
    };
    let started = Instant::now();
    // where the nodes' logs end as the soak begins: the lines after are the soak's
    let logs = proof::log_ends(&dev.nodes);
    let deadline = started + Duration::from_secs(o.minutes * 60);
    let proxy = proxy.map(Arc::new);
    let stop = Arc::new(AtomicBool::new(false));
    let faults = Arc::new(Mutex::new(Vec::new()));
    let monkey_task = o.faults.then(|| {
        tokio::spawn(monkey(
            dev.clone(),
            proxy.clone(),
            o.seed,
            o.faults_per_hour,
            stop.clone(),
            faults.clone(),
        ))
    });
    let sampler = res.spawn_sampler(dev.clone());
    // every object a window acknowledged and did not delete afterwards: key -> BLAKE3
    let mut acked: BTreeMap<String, [u8; 32]> = BTreeMap::new();
    let mut rng = Rng(o.seed ^ 0x736F_616B);
    let mut written = 0u64;
    let mut window = 0u64;
    while Instant::now() < deadline {
        let left = deadline.saturating_duration_since(Instant::now());
        let span = left.min(Duration::from_secs(o.window_minutes.max(1) * 60));
        let mut opts = LoadOpts {
            seed: o.seed.wrapping_mul(1000).wrapping_add(window),
            write_budget_bytes: azlin_proto::units::ByteSize::new(
                o.budget_bytes.saturating_sub(written).max(1),
            ),
            ..LoadOpts::default()
        };
        if o.heavy {
            opts.workers = 16;
            opts.small_max = 16 * 1024;
            opts.write_rate_bytes = 24 * 1024 * 1024;
        }
        let load = LoadGen::start(target.clone(), opts, &format!("soak/{}/{window}/", o.seed));
        tokio::time::sleep(span).await;
        let ledger = load.stop().await;
        // not `check_all`: the soak judges each window itself, from the ledger's counters, the
        // hot keys' histories and a sampled read-back (REVIEW28 C3-1)
        ledger.waive("the soak judges each window itself: wrong reads, lost reads, linearizability and a sampled read-back");
        window += 1;
        report.windows = window;
        report.ops += ledger.ops.load(Ordering::Relaxed);
        report.failed_ops += ledger.failed_ops.load(Ordering::Relaxed);
        written += ledger.bytes_written.load(Ordering::Relaxed);
        let wrong_reads = ledger.wrong_bytes.load(Ordering::Relaxed);
        if wrong_reads > 0 {
            report.wrong.push(format!(
                "window {window}: {wrong_reads} reads returned wrong bytes"
            ));
        }
        let lost_reads = ledger.lost_reads.load(Ordering::Relaxed);
        if lost_reads > 0 {
            report.lost.push(format!(
                "window {window}: {lost_reads} reads of acknowledged keys answered 404"
            ));
        }
        let histories = ledger
            .history
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        report.cas_applied += histories
            .values()
            .flatten()
            .filter(|e| {
                matches!(e.op, super::linearizability::Op::Cas { .. })
                    && matches!(e.outcome, super::linearizability::Outcome::Ok(_))
            })
            .count() as u64;
        for (key, events) in &histories {
            if let Err(e) = super::linearizability::check(events, None) {
                report
                    .not_linearizable
                    .push(format!("window {window} {key}: {e}"));
            }
        }
        {
            let deleted = ledger
                .deleted
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            let writes = ledger.writes.lock().unwrap_or_else(|p| p.into_inner());
            for (key, rec) in writes.iter() {
                if !deleted.contains(key) {
                    acked.insert(key.clone(), rec.blake3);
                }
            }
        }
        // a sample of everything acknowledged so far: a loss shows long after its write
        let keys: Vec<(String, [u8; 32])> = acked.iter().map(|(k, v)| (k.clone(), *v)).collect();
        for _ in 0..keys.len().min(100) {
            let Some((key, hash)) = keys.get(rng.below(keys.len() as u64) as usize) else {
                continue;
            };
            report.reverified += 1;
            match read_back(target, key, hash).await {
                Ok(true) => {}
                Ok(false) => report
                    .wrong
                    .push(format!("{key}: wrong bytes in window {window}")),
                // a node may be down right now: the final pass decides whether it is lost
                Err(_) => {}
            }
        }
        say!(
            "  soak window {window}: {} ops, {} acknowledged so far, {} faults",
            ledger.ops.load(Ordering::Relaxed),
            acked.len(),
            faults.lock().unwrap_or_else(|p| p.into_inner()).len()
        );
    }
    stop.store(true, Ordering::Relaxed);
    if let Some(t) = monkey_task {
        if let Err(e) = t.await {
            suite.add(
                "the chaos monkey ran to its end",
                started,
                Err(e.to_string()),
            );
        }
    }
    let cleared = dh::clear_faults(dev).await;
    suite.add("the monkey's faults are cleared", started, cleared);
    let healthy = super::invariants::wait_healthy(dev, Duration::from_secs(300)).await;
    suite.add(
        "every node healthy after the monkey stopped",
        started,
        if healthy {
            Ok("healthy".into())
        } else {
            Err("a node did not come back".into())
        },
    );
    // the final pass: every acknowledged object, read back whole
    for (key, hash) in &acked {
        report.reverified += 1;
        match read_back(target, key, hash).await {
            Ok(true) => {}
            Ok(false) => report.wrong.push(format!("{key}: wrong bytes at the end")),
            Err(e) => report.lost.push(format!("{key}: {e}")),
        }
    }
    report.acked = acked.len() as u64;
    // no silent failure: every fault left its events
    let mut recs = faults.lock().unwrap_or_else(|p| p.into_inner()).clone();
    for rec in recs.iter_mut() {
        if rec.events.is_empty() {
            rec.reported = true;
            continue;
        }
        rec.reported = sv::expect_events(dev, rec.at, &rec.events, Duration::from_secs(5))
            .await
            .is_ok();
        if !rec.reported {
            report.silent.push(format!(
                "{} on {} at {}: no {}",
                rec.what,
                rec.node,
                rec.at,
                rec.events.join(", ")
            ));
        }
    }
    report.faults = recs;
    sampler.abort();
    let samples = res
        .samples
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    report.max_rss = samples.iter().map(|s| s.1).max().unwrap_or(0);
    report.rss_samples = samples.len() as u64;
    for n in &dev.nodes {
        let fds: Vec<u64> = samples
            .iter()
            .filter(|s| s.0 == n.name)
            .map(|s| s.2)
            .collect();
        if let (Some(first), Some(last)) = (fds.first(), fds.last()) {
            if *last > first + 300 {
                report
                    .fd_growth
                    .push(format!("{}: {first} -> {last}", n.name));
            }
        }
    }
    let checks: [(&str, &Vec<String>); 5] = [
        ("nothing acknowledged was lost", &report.lost),
        ("never wrong bytes", &report.wrong),
        (
            "every CAS history is linearizable",
            &report.not_linearizable,
        ),
        (
            "every injected fault left its events (no silent failure)",
            &report.silent,
        ),
        ("file descriptors stayed bounded", &report.fd_growth),
    ];
    for (what, problems) in checks {
        suite.add(
            what,
            started,
            if problems.is_empty() {
                Ok(format!(
                    "{} acknowledged, {} re-reads",
                    report.acked, report.reverified
                ))
            } else {
                Err(format!(
                    "{}: {:?}",
                    problems.len(),
                    problems.iter().take(5).collect::<Vec<_>>()
                ))
            },
        );
    }
    for (what, verdict) in judged(&report, o.faults) {
        suite.add(what, started, verdict);
    }
    // a node that panicked and was started again by init passed a whole soak, its crash in a log
    // nobody read (REVIEW28 C3-TS11)
    let name = "no node log shows a panic during the soak";
    if dev.dev.mode == "vms" {
        suite.skip_for(
            name,
            Unrun::VmMode,
            "the nodes' logs live inside the guest in VM mode",
        );
    } else {
        suite
            .run(name, || async { proof::no_panic_since(&dev.nodes, &logs) })
            .await;
    }
    report.verdict = if suite.failed() == 0 { "ok" } else { "failed" }.into();
    (suite, report)
}

/// The checks a soak's report must pass besides its problem lists: something was acknowledged
/// and re-read, few operations failed, a compare-and-swap applied, memory was sampled and stayed
/// bounded, and with the monkey on at least one fault an hour proved it fired. Each fails on an
/// empty observation (TESTREVIEW27 a_soak_with_nothing_acknowledged_or_injected_fails).
fn judged(r: &SoakReport, faults: bool) -> Vec<(&'static str, Result<String, String>)> {
    let mut out = Vec::new();
    out.push((
        "objects were acknowledged and read back",
        if r.acked > 0 && r.reverified > 0 {
            Ok(format!(
                "{} acknowledged, {} re-reads",
                r.acked, r.reverified
            ))
        } else {
            Err(format!(
                "{} acknowledged, {} re-reads",
                r.acked, r.reverified
            ))
        },
    ));
    out.push((
        "fewer than 5 % of the operations failed",
        if r.ops > 0 && r.failed_ops.saturating_mul(20) < r.ops {
            Ok(format!("{} of {} failed", r.failed_ops, r.ops))
        } else {
            Err(format!("{} of {} failed", r.failed_ops, r.ops))
        },
    ));
    out.push((
        "the CAS histories hold applied swaps",
        if r.cas_applied > 0 {
            Ok(format!("{} applied", r.cas_applied))
        } else {
            Err("no compare-and-swap applied: the linearizability check judged nothing".into())
        },
    ));
    let rss_cap = 3u64 << 30;
    out.push((
        "memory stayed bounded",
        if r.rss_samples == 0 {
            Err("no resource sample was taken".into())
        } else if r.max_rss < rss_cap {
            Ok(format!(
                "{} at most over {} samples",
                azinit::util::human_bytes(r.max_rss),
                r.rss_samples
            ))
        } else {
            Err(format!(
                "RSS reached {}",
                azinit::util::human_bytes(r.max_rss)
            ))
        },
    ));
    if faults {
        let hours = (r.minutes / 60).max(1);
        let proved = r.faults.iter().filter(|f| f.fired.is_some()).count() as u64;
        out.push((
            "the monkey's faults fired, at least one an hour",
            if proved >= hours {
                Ok(format!("{proved} of {} proved", r.faults.len()))
            } else {
                Err(format!(
                    "{proved} of {} faults proved they fired over {} min",
                    r.faults.len(),
                    r.minutes
                ))
            },
        ));
    }
    out
}

/// The report as a person reads it.
pub fn text(r: &SoakReport) -> String {
    let mut s = format!(
        "soak seed {}: {} min, {} windows, {} ops ({} failed after retries), {} acknowledged, {} re-reads, {} faults\n",
        r.seed,
        r.minutes,
        r.windows,
        r.ops,
        r.failed_ops,
        r.acked,
        r.reverified,
        r.faults.len()
    );
    for (what, v) in [
        ("LOST", &r.lost),
        ("WRONG BYTES", &r.wrong),
        ("not linearizable", &r.not_linearizable),
        ("silent faults", &r.silent),
        ("fd growth", &r.fd_growth),
    ] {
        if !v.is_empty() {
            s.push_str(&format!("{what}: {}\n", v.len()));
            for x in v.iter().take(10) {
                s.push_str(&format!("  {x}\n"));
            }
        }
    }
    s.push_str(&format!(
        "max RSS {}; verdict: {}\n",
        azinit::util::human_bytes(r.max_rss),
        r.verdict
    ));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_monkey_menu_names_the_events_a_fault_must_leave() {
        assert_eq!(Monkey::DiskRemoved.events(), vec![k::DISK_FAILED]);
        assert_eq!(Monkey::DiskFull.events(), vec![k::DISK_FULL]);
        assert!(
            Monkey::KillNode.events().is_empty(),
            "a kill leaves no event of its own"
        );
    }

    /// TESTREVIEW27 soak.rs:532: a soak where nothing was acknowledged, nothing applied, nothing
    /// was sampled or no fault fired was "ok".
    #[test]
    fn a_soak_with_nothing_acknowledged_or_injected_fails() {
        let empty = SoakReport {
            minutes: 60,
            ..Default::default()
        };
        let verdicts = judged(&empty, true);
        assert_eq!(verdicts.len(), 5);
        for (what, v) in &verdicts {
            assert!(v.is_err(), "{what} passed on an empty soak: {v:?}");
        }
        let fault = |fired: Option<&str>| FaultRec {
            at: 0,
            what: "kill".into(),
            node: "n1".into(),
            secs: 30,
            events: Vec::new(),
            reported: true,
            injected: true,
            fired: fired.map(String::from),
        };
        let full = SoakReport {
            minutes: 60,
            ops: 1000,
            failed_ops: 10,
            acked: 50,
            reverified: 60,
            cas_applied: 3,
            rss_samples: 12,
            max_rss: 1 << 20,
            faults: vec![fault(None), fault(Some("its process was gone"))],
            ..Default::default()
        };
        for (what, v) in judged(&full, true) {
            assert!(v.is_ok(), "{what}: {v:?}");
        }
        // a fault injected but never shown to fire does not count
        let unproved = SoakReport {
            faults: vec![fault(None)],
            ..full
        };
        let faults = judged(&unproved, true);
        assert!(faults
            .iter()
            .any(|(w, v)| w.contains("fired") && v.is_err()));
    }

    #[test]
    fn a_report_without_problems_reads_as_ok() {
        let r = SoakReport {
            seed: 3,
            minutes: 10,
            verdict: "ok".into(),
            ..Default::default()
        };
        let t = text(&r);
        assert!(t.contains("verdict: ok"), "{t}");
        assert!(!t.contains("LOST"), "{t}");
    }
}
