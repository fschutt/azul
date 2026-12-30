//! `azctl test chaos` (§16.4, D44): the fault catalogue in process mode, each scenario under the AzDrive
//! load, each ending with the invariant table I1-I9. `--random --minutes N --seed S` lets a nemesis pick
//! faults from the catalogue; `--replay S` reruns a schedule.

use std::sync::Arc;
use std::time::Duration;

use azlin_proto::outcome::Evidence;
use azlin_proto::s3req::S3Client;
use serde_json::json;

use super::dev_helpers::{self as dh, DevView, Proxy};
use super::invariants::{self, Expect, Resources};
use super::load::{Ledger, LoadGen, LoadOpts};
use super::proof::Unrun;
use super::{send, send_paced, window, Suite, Target};

pub struct Ctx {
    pub dev: DevView,
    pub target: Target,
    pub res: Arc<Resources>,
    pub quick: bool,
    pub proxy: Option<Proxy>,
    /// The v1 store (`--store`): a body reused from the block catalogue keeps the v1 design,
    /// whose writes wait while one of three servers is down.
    pub v1: bool,
}

impl Ctx {
    pub(super) fn hold(&self, span: azlin_proto::units::Secs) -> Duration {
        let secs = span.get();
        Duration::from_secs(if self.quick { secs.clamp(3, 8) } else { secs })
    }
    pub(super) fn load(&self, name: &str) -> LoadGen {
        LoadGen::start(
            self.target.clone(),
            self.load_opts(),
            &format!("chaos/{name}/"),
        )
    }

    /// The generator's options for a chaos scenario.
    pub(super) fn load_opts(&self) -> LoadOpts {
        let mut opts = LoadOpts::default();
        // a small host disk: every write stays on it (nothing collects garbage yet), so
        // AZLIN_CHAOS_WRITE_MBPS can lower the rate (12 MB/s by default)
        if let Some(mbps) = crate::ctx::var("AZLIN_CHAOS_WRITE_MBPS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            opts.write_rate_bytes = mbps.max(1) * 1024 * 1024;
        }
        // the write budget is spent in about 21 s: past it the load keeps a trickle of tiny PUTs
        // going, so the fault windows of the minutes after it still have writes in flight, and
        // writes to repair (REVIEW28 C3-2; the soak's load keeps "writes stop")
        opts.trickle_after_budget = true;
        opts
    }
}

/// Waits until every node says its last control fetch failed (`control_error`), at most
/// `limit`: the proof that the control plane is down for the nodes, not only stopped on paper.
async fn control_fetch_fails(dev: &DevView, limit: Duration) -> Result<String, String> {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        let mut fetching = Vec::new();
        for n in &dev.nodes {
            match dh::node_status(n).await {
                Ok(st) if st.control_error.is_some() => {}
                Ok(_) => fetching.push(format!("{}: its fetches still work", n.name)),
                Err(e) => fetching.push(e),
            }
        }
        if fetching.is_empty() && !dev.nodes.is_empty() {
            return Ok(format!("{} nodes fail to fetch", dev.nodes.len()));
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(format!(
                "after {} s: {}",
                limit.as_secs(),
                fetching.join("; ")
            ));
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// The node whose `/admin/status` says it is the Raft leader.
async fn leader_node(dev: &DevView) -> Option<super::super::dev::DevNode> {
    for n in &dev.nodes {
        if let Ok(st) = dh::node_status(n).await {
            if st.role == azlin_proto::admin_doc::RaftRole::Leader {
                return Some(n.clone());
            }
        }
    }
    None
}

#[derive(Clone, Copy)]
pub struct Scenario {
    pub name: &'static str,
    pub about: &'static str,
    pub needs_proxy: bool,
    pub quick: bool,
}

pub const CATALOGUE: &[Scenario] = &[
    Scenario {
        name: "burnin-gate",
        about: "a burn-in is refused without the wipe confirmed and on a disk that holds data; every disk reports its life",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "kill-node",
        about: "kill -9 a follower under load, restart it, it repairs",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "kill-leader",
        about: "kill -9 the Raft leader under load; a new leader takes over",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "pause-leader",
        about: "SIGSTOP the leader for 8 s (a GC-pause-like freeze)",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "restart-loop",
        about: "restart every node one by one under load",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "corrupt-needle",
        about: "flip a bit in a needle; reads rebuild from parity, repair fixes it",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "delete-meta-db",
        about: "a stopped node loses meta.db and rejoins from the log",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "delete-meta-and-log",
        about: "a stopped node loses meta.db and raft.db and rejoins through a snapshot",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "partition-leader",
        about: "isolate the leader from its followers while clients still reach it",
        needs_proxy: true,
        quick: true,
    },
    Scenario {
        name: "latency",
        about: "100 ms +- 50 ms on every cluster link, on the Raft timing of a release (25 ms +- 10 ms where the environment runs --fast-raft)",
        needs_proxy: true,
        quick: true,
    },
    Scenario {
        name: "packet-loss",
        about: "5 % of cluster transfers reset",
        needs_proxy: true,
        quick: false,
    },
    Scenario {
        name: "bandwidth",
        about: "cluster links throttled to 8 Mbit/s",
        needs_proxy: true,
        quick: false,
    },
    Scenario {
        name: "turso-down",
        about: "sqld stopped; serving continues from the cache",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "turso-stale",
        about: "cache older than 24 h (clock knob): writes refused, reads continue",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "disk-enospc",
        about: "one disk full: writes go to the other disk",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "disk-slow",
        about: "one disk at 300 ms per I/O",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "disk-removed",
        about: "one disk removed while running",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "node-refuses-writes",
        about: "one node refuses every piece write: the block writes on, the node repairs after",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "rolling-upgrade",
        about: "a signed test release rolls out node by node under load (M7): gate, drain, restart, soak",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "bad-release",
        about: "a release with a signature nobody trusts is refused by every node and the rollout stops",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "crashloop",
        about: "one node killed every 5 s for 45 s under load, then stable: serving throughout, repair converges, no page",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "restart-all",
        about: "every node killed at once and restarted: the cluster recovers and no acknowledged write is lost",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "sqld-restart",
        about: "the control plane restarted three times under load: nodes serve from the cache, nothing fails",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "cold-start",
        about: "a node restarts while the control plane is down: it comes up from control-cache.json",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "upgrade-panic",
        about: "a release that panics on start: the canary node dies, the rollout stops, the block keeps serving, nothing else moves",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "upgrade-hang",
        about: "a release that never answers /health: the balancer drops the canary, the rollout stops after its wait",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "mixed-versions",
        about: "one node on the new release, two on the old, under load for a while, then the rest follow",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "node-replace",
        about: "a dead node is replaced by a fresh one in its slot: Raft reconfigures from the nodes rows, the newcomer refills its pieces",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "secret-rotation",
        about: "block secrets rotated under load: old credentials keep working, new ones work at once",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "master-rotation",
        about: "the token master rotates under load: both generations work, then only the new one",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "disk-hot-add",
        about: "a disk added at runtime is picked up by `disk rescan`, takes new writes and receives pieces from `disk rebalance`",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "disk-evacuate",
        about: "`disk evacuate` moves every piece off a disk under load; the disk is pulled afterwards and nothing is lost",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "site-drain",
        about: "a second site is preferred and the first drains: new buckets land on the new site, `site drain --move` moves the old bucket, every object reads back",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "bucket-move-under-load",
        about: "the test bucket moves to a second block while writes continue: every acknowledged object reads back from the new block, and a moved drive's refresh names the new block",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "list-under-churn",
        about: "listing pages stay sorted and free of duplicates while keys are added and deleted underneath",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "big-object-kill",
        about: "a 150 MiB PUT (volumes rotate at 256 MiB) while a follower dies: the object is whole afterwards",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "multipart-leader-kill",
        about: "the Raft leader dies between two parts of a multipart upload: the upload completes on the new leader",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "lockdown-under-load",
        about: "a drive's lockdown (D45) cuts every other device off within the poll interval while the owner keeps reading",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "quota-exceeded",
        about: "a 1 MiB bucket: the write that crosses the quota is refused with quota_exceeded, reads and listing go on",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "clock-skew",
        about: "a node 10 min ahead; a client past SigV4's window",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "two-down",
        about: "2+1: two nodes down -> fail fast with 503 and one page; 4+2: still serving",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "double-fault",
        about: "one node down and a corrupt piece on another: integrity, never wrong bytes",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "mass-delete",
        about: "a burst of deletes is throttled with SlowDown",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "tampered-creds",
        about: "replayed, tampered and expired credentials are refused",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "revoked-key",
        about: "a revocation takes effect within 30 s",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "token-down",
        about: "the token server down: S3 keeps working",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "dns-outage",
        about: "a node's primary resolver a black hole: Turso through the fallback; every resolver silent: the last good answer; a restart then: dns-cache.json",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "datacenter-loss",
        about: "nodes tagged with datacenters: losing every node of one keeps the data readable exactly when `block placement` says the layout survives it (round robin over ceil(n/m) datacenters), and the claim says no for a split over two (4+2 as 3+3)",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "lb-drain",
        about: "a draining node answers 503 with alternative endpoints and leaves the balancer",
        needs_proxy: false,
        quick: true,
    },
    Scenario {
        name: "tls-renewal",
        about: "every node asks for its own certificate with a signed CSR, the token server orders it from the mock CA, the node serves it; a certificate two thirds through its life is renewed",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "tls-ca-down",
        about: "the ACME CA answers 503: twelve tries fail the order once and loudly, the node keeps its certificate, the next order renews",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "tls-bad-challenge",
        about: "the challenge zone holds the wrong TXT value: the order fails with what the CA saw, no record is left, the next order renews",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "tls-bad-csr",
        about: "a request row another key signed: refused before the CA hears of it, said once, the node's certificate untouched",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "tls-pin-mismatch",
        about: "a node's control plane behind a TLS front its node.toml trusts shows another CA's certificate: the node takes nothing from it, says so once (tls_pin), the watcher opens tls-pin; trusted again it polls on",
        needs_proxy: false,
        quick: false,
    },    Scenario {
        name: "release-rollback",
        about: "two ordered test releases roll out; `azctl rollback` to the first is refused by every node without a downgrade permission (the floor) and done with one the release key signed; nothing acknowledged is lost",
        needs_proxy: false,
        quick: false,
    },
    // these three had arms below and no entry here, so no run ever reached them (ARCH27 K13)
    Scenario {
        name: "delete-cooloff",
        about: "a delete is a flag: a restore within the window brings the object back, a retention tick purges nothing early, the purge comes only past the windows (D48)",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "no-dns",
        about: "the block hostname does not resolve: the credential refresh's node list carries URLs and addresses, and every node answers a request addressed by IP (§7.11)",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "compaction",
        about: "the leader folds the raw events into rollups and an archive, and `azctl logs --raw` reads the archive back (§7.8)",
        needs_proxy: false,
        quick: false,
    },
    Scenario {
        name: "bad-config",
        about: "a follower restarted with a node.toml it cannot use (cut in half; another node's id and seed): it never serves under a wrong identity, says why, the block goes on; its own file brings it back",
        needs_proxy: false,
        quick: false,
    },
];

pub fn list() {
    say!("{:<22} {:<6} what", "scenario", "proxy");
    for s in CATALOGUE {
        say!(
            "{:<22} {:<6} {}",
            s.name,
            if s.needs_proxy { "yes" } else { "" },
            s.about
        );
    }
}

fn expect(cond: bool, msg: String) -> Result<(), String> {
    if cond {
        Ok(())
    } else {
        Err(msg)
    }
}

pub(super) async fn finish(cx: &Ctx, suite: &mut Suite, load: LoadGen, exp: Expect) {
    let (ledger, exp) = settle(cx, suite, load, exp).await;
    invariants::check_all(&cx.target, &cx.dev, &ledger, &exp, &cx.res, suite).await;
}

/// The end of a scenario up to its invariants, in the order that makes them true: the faults and
/// the proxy's rules are cleared FIRST and the load drains AFTER (REVIEW28 C3-12: `finish` stopped
/// the load first, so the fault stayed up for the whole drain - a worker retrying under it runs
/// for minutes - and the last operations of the load were judged under a fault the scenario had
/// said was over). The fault window ends at the clearing: a write acknowledged after it is not the
/// fault's. Then every node must be healthy again.
pub(super) async fn settle(
    cx: &Ctx,
    suite: &mut Suite,
    load: LoadGen,
    mut exp: Expect,
) -> (std::sync::Arc<Ledger>, Expect) {
    // a fault or a proxy rule left set skews every later check: their clearing is a check
    suite
        .run_text("the test faults are cleared", || dh::clear_faults(&cx.dev))
        .await;
    exp.fault_window = exp.fault_window.map(|w| w.lift(window::now()));
    if let Some(p) = &cx.proxy {
        suite
            .run_text("the fault proxy's rules are cleared", || async {
                p.clear().await.map(|()| "cleared".to_string())
            })
            .await;
    }
    let ledger = load.stop().await;
    suite
        .run("the load drained with nothing injected", || async {
            Evidence::looked(
                usize::try_from(ledger.ops.load(std::sync::atomic::Ordering::Relaxed))
                    .unwrap_or(usize::MAX),
                "operations",
                ledger.summary(),
            )
        })
        .await;
    suite
        .run_text("heal: every node healthy again", || async {
            let ok = invariants::wait_healthy(&cx.dev, Duration::from_secs(120)).await;
            expect(ok, "a node did not come back".into())?;
            Ok("all healthy".into())
        })
        .await;
    (ledger, exp)
}

/// When big-object-kill kills the follower, after its PUT began.
pub const BIG_KILL_AFTER: Duration = Duration::from_secs(1);
/// The rate big-object-kill's 150 MiB PUT leaves the client at: it lasts three seconds, however
/// fast the node writes, so the kill lands inside it. Unpaced, the PUT took under a second on a
/// fast Mac and ended before the kill (TESTROUND29, block and store).
pub const BIG_PUT_RATE: azlin_proto::units::ByteSize = azlin_proto::units::ByteSize::mib(50);

/// Scenarios that edit a node's files directly; in VM mode the disks are inside the guest.
pub const LOCAL_DISK_ONLY: &[&str] = &[
    "corrupt-needle",
    "delete-meta-db",
    "delete-meta-and-log",
    "bad-config",
];

/// Scenarios whose environment runs the Raft timing of a release, not the test timing
/// (`--fast-raft`): `azctl test chaos --scenario <name>` brings it up that way. openraft's append
/// timeout is the heartbeat, 150 ms under `--fast-raft` and 500 ms on a release, and a link of
/// 100 ms +- 50 ms each way (a round trip of 200-300 ms) never answers an append inside 150 ms:
/// no entry committed and 8 of 8 PUTs answered 503 (TESTROUND29 latency).
fn production_raft(name: &str) -> bool {
    name == "latency"
}

/// Whether the environment `azctl test chaos` brings up for `scenario` runs the test's Raft
/// timing (`--fast-raft`): every one does, except the environment of a scenario whose fault is
/// slower than that ([`production_raft`]). A run of the whole catalogue or a random one (no
/// scenario) shares one environment, on the test timing.
pub fn fast_raft_for(scenario: Option<&str>) -> bool {
    !scenario.is_some_and(production_raft)
}

/// Whether the nodes of `dev` run the test's Raft timing: process mode starts them with
/// `--fast-raft` when dev.json says so; a VM boots a release's timing whatever dev.json says
/// (the flag does not reach the guest's s3d).
fn runs_test_raft_timing(dev: &super::super::dev::DevJson) -> bool {
    dev.fast_raft && dev.mode != "vms"
}

/// The latency fault's one-way delay and jitter: the full 100 ms +- 50 ms where the nodes run a
/// release's Raft timing, 25 ms +- 10 ms where they run the test timing (a round trip of at most
/// 70 ms inside the 150 ms append timeout, with room for the follower's disk).
fn latency_rule(test_timing: bool) -> (azlin_proto::units::Millis, azlin_proto::units::Millis) {
    let (latency, jitter) = if test_timing { (25, 10) } else { (100, 50) };
    (
        azlin_proto::units::Millis::new(latency),
        azlin_proto::units::Millis::new(jitter),
    )
}

pub async fn run_scenario(cx: &Ctx, name: &str) -> Suite {
    let mut suite = Suite::new(&format!("chaos/{name}"));
    cx.res.begin_scenario();
    let dev = &cx.dev;
    let m = dev.m as usize;
    if dev.dev.mode == "vms" && LOCAL_DISK_ONLY.contains(&name) {
        suite.skip_for(
            "skipped in VM mode",
            Unrun::VmMode,
            "skipped in VM mode (the files live inside the guest)",
        );
        return suite;
    }
    match name {
        "kill-node" | "kill-leader" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(4))).await;
            // the scenario's target is the leader or a follower the nodes name, never a guess
            let leader = match dev.need_leader().await {
                Ok(l) => l,
                Err(e) => {
                    suite.add("a leader to start from", std::time::Instant::now(), Err(e));
                    finish(cx, &mut suite, load, Expect::default()).await;
                    return suite;
                }
            };
            let victim = if name == "kill-leader" {
                Some(leader.clone())
            } else {
                dev.followers(&leader).into_iter().next()
            };
            let Some(n) = victim.as_deref().and_then(|v| dev.node(v)).cloned() else {
                suite.add(
                    "a node to kill",
                    std::time::Instant::now(),
                    Err(format!("no follower of {leader}")),
                );
                finish(cx, &mut suite, load, Expect::default()).await;
                return suite;
            };
            let victim = n.name.clone();
            suite
                .run_text(
                    &format!("kill -9 {victim} (leader was {leader})"),
                    || async { dh::kill_node(&n, true) },
                )
                .await;
            if name == "kill-leader" {
                // what the leader's death must cause: another node leads
                suite
                    .run_text("another node is elected leader", || async {
                        let deadline = std::time::Instant::now() + Duration::from_secs(60);
                        loop {
                            match dev.leader().await {
                                Some(l) if l != victim => return Ok(format!("{l} leads")),
                                other => {
                                    if std::time::Instant::now() > deadline {
                                        return Err(format!("after 60 s the leader is {other:?}"));
                                    }
                                }
                            }
                            tokio::time::sleep(Duration::from_millis(500)).await;
                        }
                    })
                    .await;
            }
            // the block pages once a heartbeat is older than the down threshold (30 s in dev):
            // sampled past it, a page would show (at 10 s none could), and a Turso error is
            // the check's failure, not "no page"
            tokio::time::sleep(Duration::from_secs(31)).await;
            let pages =
                invariants::pages_from_turso_with(dev, azlin_proto::units::Secs::new(30)).await;
            suite
                .run_text("no page for a single failure", || async {
                    let pages = pages?;
                    expect(pages.is_empty(), format!("{pages:?}"))?;
                    Ok("none past the down threshold".into())
                })
                .await;
            // M6b: `ctl status` shows the node down within 60 s, the daily report lists it, the watcher
            // opens no page
            let ops = ops_for_dev();
            suite
                .run_text(
                    &format!("`azctl status` shows {victim} DOWN within 60 s"),
                    || async {
                        let ops = ops.as_ref().map_err(|e| e.to_string())?;
                        let deadline = std::time::Instant::now() + Duration::from_secs(60);
                        loop {
                            let text = super::super::ops::status_text(
                                &ops.status_report(None).await.map_err(|e| e.to_string())?,
                            );
                            let line = text
                                .lines()
                                .find(|l| l.trim_start().starts_with(&format!("{victim} ")));
                            if line.map(|l| l.contains("DOWN")).unwrap_or(false) {
                                return Ok(line.unwrap_or("").trim().to_string());
                            }
                            if std::time::Instant::now() > deadline {
                                return Err(format!("not shown as down:\n{text}"));
                            }
                            tokio::time::sleep(Duration::from_secs(2)).await;
                        }
                    },
                )
                .await;
            suite
                .run_text(
                    "the daily report lists the node, the watcher sends no critical page",
                    || async {
                        let ops = ops.as_ref().map_err(|e| e.to_string())?;
                        let report = super::super::ops::report_text(
                            &ops.report_doc().await.map_err(|e| e.to_string())?,
                        );
                        expect(
                            report.contains("NODES DOWN NOW") && report.contains(&victim),
                            "report does not list the node".into(),
                        )?;
                        // one node down: the block serves; the node's own warning comes only
                        // after ten minutes of silence (alerts::NODE_DOWN_SECS)
                        let w = ops.watch_once(true).await.map_err(|e| e.to_string())?;
                        let critical = w
                            .opened
                            .iter()
                            .chain(&w.open)
                            .any(|a| a.severity() == azlin_proto::alerts::Severity::Critical);
                        expect(!critical, format!("pages: {:?} {:?}", w.opened, w.open))?;
                        Ok("listed in the report; no critical page".into())
                    },
                )
                .await;
            suite
                .run_text(&format!("restart {victim}"), || async {
                    dh::restart_node(dev, &n).map_err(|e| e.to_string())?;
                    Ok("started".into())
                })
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(5))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 1,
                    m,
                    ..Default::default()
                },
            )
            .await;
        }
        "pause-leader" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(4))).await;
            let Some(n) = (match dev.need_leader().await {
                Ok(l) => dev.node(&l).cloned(),
                Err(e) => {
                    suite.add("a leader to pause", std::time::Instant::now(), Err(e));
                    None
                }
            }) else {
                finish(cx, &mut suite, load, Expect::default()).await;
                return suite;
            };
            let leader = n.name.clone();
            suite
                .run_text(&format!("SIGSTOP {leader}"), || async {
                    dh::signal_node(&n, "STOP")
                })
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(8))).await;
            let new_leader = dev.leader().await;
            suite
                .run_text(
                    "a new leader was elected while the old one is frozen",
                    || async {
                        expect(
                            new_leader.as_deref() != Some(leader.as_str()) && new_leader.is_some(),
                            format!("leader {new_leader:?}"),
                        )?;
                        Ok(format!("{new_leader:?}"))
                    },
                )
                .await;
            suite
                .run_text(&format!("SIGCONT {leader}"), || async {
                    dh::signal_node(&n, "CONT")
                })
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(5))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 1,
                    m,
                    ..Default::default()
                },
            )
            .await;
        }
        "restart-loop" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
            for n in dev.nodes.clone() {
                suite
                    .run_text(&format!("restart {}", n.name), || async {
                        dh::restart_node(dev, &n).map_err(|e| e.to_string())?;
                        Ok("ok".into())
                    })
                    .await;
                let ok = invariants::wait_healthy(dev, Duration::from_secs(60)).await;
                suite
                    .run_text(&format!("{} healthy again", n.name), || async {
                        expect(ok, "not healthy".into())?;
                        Ok("ok".into())
                    })
                    .await;
                tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
            }
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 1,
                    m,
                    ..Default::default()
                },
            )
            .await;
        }
        "corrupt-needle" | "double-fault" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(5))).await;
            // an object of the scenario's own, so the damaged needle belongs to a live object
            // whose read must find it (a bit flipped in the first needle could hit a deleted
            // object and prove nothing, ARCH27 K13)
            let key = format!("chaos/{name}/target.bin");
            let marker = format!("AZLIN-{name}-MARKER-0123456789").into_bytes();
            let body: Vec<u8> = marker.iter().copied().cycle().take(256 * 1024).collect();
            let started = azinit::util::now();
            let put = send(
                &cx.target.http,
                cx.target
                    .client
                    .put_object((cx.target.now)(), &key, body.clone(), "", vec![]),
            )
            .await;
            suite.add(
                "write the object whose piece is damaged",
                std::time::Instant::now(),
                match put {
                    Ok(r) if r.0 == 200 => Ok(format!("{} bytes", body.len())),
                    Ok(r) => Err(format!("status {}", r.0)),
                    Err(e) => Err(e.to_string()),
                },
            );
            // the first node, the leader last, that holds one of its data pieces
            let leader = dev.leader().await;
            let mut order: Vec<_> = dev.nodes.iter().collect();
            order.sort_by_key(|n| Some(n.name.clone()) == leader);
            let mut victim = None;
            let mut tried = Vec::new();
            for n in order {
                match dh::corrupt_needle_of(n, &marker) {
                    Ok(at) => {
                        victim = Some((n.clone(), at));
                        break;
                    }
                    Err(e) => tried.push(e),
                }
            }
            let Some((victim, at)) = victim else {
                suite.add(
                    "flip a bit in a needle of the object",
                    std::time::Instant::now(),
                    Err(tried.join("; ")),
                );
                finish(cx, &mut suite, load, Expect::default()).await;
                return suite;
            };
            suite.add(
                &format!("flip a bit in a needle of the object on {}", victim.name),
                std::time::Instant::now(),
                Ok(at),
            );
            let mut exp = Expect {
                nodes_down: 0,
                m,
                ..Default::default()
            };
            let mut other = None;
            if name == "double-fault" {
                let o = dev.nodes.iter().find(|n| n.name != victim.name).cloned();
                if let Some(o) = &o {
                    suite
                        .run_text(&format!("kill -9 {} as well", o.name), || async {
                            dh::kill_node(o, true)
                        })
                        .await;
                    tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(8))).await;
                }
                other = o;
                exp = Expect {
                    nodes_down: 1,
                    m,
                    allow_integrity: true,
                    expect_serving: false,
                    allowed_errors: vec!["get-500".into(), "500/integrity".into()],
                    ..Default::default()
                };
            }
            // the object reads back whole, or (a double fault) as integrity: never other bytes.
            // corrupt-needle reads through a node that does not hold the damaged piece: the damage
            // is a peer's, and the read must still queue its repair (through the balancer the read
            // met the damage only when it happened to land on the victim, TESTROUND29)
            let reader = match dev.nodes.iter().find(|n| n.name != victim.name) {
                Some(n) if name == "corrupt-needle" => {
                    cx.target.for_node(&format!("http://127.0.0.1:{}", n.s3))
                }
                _ => cx.target.client.clone(),
            };
            suite
                .run_text(
                    "the damaged object reads back whole or as integrity, never other bytes",
                    || async {
                        let r = send(
                            &cx.target.http,
                            reader.get_object((cx.target.now)(), &key, None, vec![]),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        // a request id starts with the name of the node that answered
                        let by = super::header(&r.1, "x-amz-request-id").unwrap_or("no request id");
                        match r.0 {
                            200 if r.2 == body => Ok(format!("its bytes, answered by {by}")),
                            200 => Err("200 with other bytes".to_string()),
                            500 if name == "double-fault"
                                && super::header(&r.1, "x-azlin-error") == Some("integrity") =>
                            {
                                Ok("integrity".to_string())
                            }
                            st => Err(format!(
                                "status {st} {:?}",
                                super::header(&r.1, "x-azlin-error")
                            )),
                        }
                    },
                )
                .await;
            // the read found the damage: the piece is marked missing and queued for repair
            suite
                .run_text("the node reports the damaged piece (piece_missing)", || {
                    super::store_view::expect_events(
                        dev,
                        started,
                        &["piece_missing"],
                        Duration::from_secs(120),
                    )
                })
                .await;
            if let Some(o) = &other {
                suite
                    .run_text(&format!("restart {}", o.name), || async {
                        dh::restart_node(dev, o)
                            .map(|()| "started".to_string())
                            .map_err(|e| e.to_string())
                    })
                    .await;
            }
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(6))).await;
            finish(cx, &mut suite, load, exp).await;
        }
        "delete-meta-db" | "delete-meta-and-log" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(4))).await;
            if name == "delete-meta-and-log" {
                suite
                    .run_text("snapshot on every node", || dh::trigger_snapshot(dev))
                    .await;
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            let Some(victim) = (match dev.need_leader().await {
                Ok(l) => dev.followers(&l).first().and_then(|f| dev.node(f)).cloned(),
                Err(_) => None,
            }) else {
                suite.add(
                    "a follower to wipe",
                    std::time::Instant::now(),
                    Err("no leader, so no follower".into()),
                );
                finish(cx, &mut suite, load, Expect::default()).await;
                return suite;
            };
            // where its metadata group keeps its files, read before the stop (R01 moved them
            // off azlin-data0, and the log has a mirror)
            let meta = dh::node_status(&victim).await.map(|s| s.store_v1.meta);
            suite
                .run_text(
                    &format!(
                        "stop {}, delete meta.db{}, restart",
                        victim.name,
                        if name == "delete-meta-and-log" {
                            " and every copy of raft.db"
                        } else {
                            ""
                        }
                    ),
                    || async {
                        let meta = meta.clone()?;
                        let killed = dh::kill_node(&victim, false)?;
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        let gone = dh::delete_meta_db(&meta, name == "delete-meta-and-log")?;
                        dh::restart_node(dev, &victim).map_err(|e| e.to_string())?;
                        Ok(format!("{killed}; {gone}; restarted"))
                    },
                )
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(8))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 1,
                    m,
                    ..Default::default()
                },
            )
            .await;
        }
        "partition-leader" => {
            let Some(proxy) = &cx.proxy else {
                suite
                    .run_text("fault proxy present", || async {
                        Err("run `dev up --fault-proxy` for network scenarios".into())
                    })
                    .await;
                return suite;
            };
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(4))).await;
            let Some(n) = (match dev.need_leader().await {
                Ok(l) => dev.node(&l).cloned(),
                Err(e) => {
                    suite.add("a leader to isolate", std::time::Instant::now(), Err(e));
                    None
                }
            }) else {
                finish(cx, &mut suite, load, Expect::default()).await;
                return suite;
            };
            let leader = n.name.clone();
            suite
                .run_text(
                    &format!("isolate {leader}: inbound blocked at the proxy, outbound blackholed"),
                    || async {
                        proxy.isolate_inbound(&n).await?;
                        dh::set_fault(&n, json!({"blackhole_peers": true})).await?;
                        Ok("isolated".into())
                    },
                )
                .await;
            // the block cut its peers' connections to it: the proof the partition held
            let port = n.proxy_port;
            suite
                .run_text("the proxy refused the peers' connections to it", || async {
                    let port = port.ok_or("the node has no proxied port")?;
                    super::proof::proxy_rules_fired(proxy, &[port], Duration::from_secs(30)).await
                })
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(10))).await;
            let new_leader = dev.leader().await;
            suite
                .run_text("the followers elected a new leader", || async {
                    expect(
                        new_leader.is_some() && new_leader.as_deref() != Some(leader.as_str()),
                        format!("{new_leader:?}"),
                    )?;
                    Ok(format!("{new_leader:?}"))
                })
                .await;
            suite
                .run_text(
                    "the isolated node answers 503 unavailable with alternative endpoints",
                    || async {
                        let c = cx.target.for_node(&format!("http://127.0.0.1:{}", n.s3));
                        let r = send(
                            &cx.target.http,
                            c.head_object((cx.target.now)(), "chaos/none"),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        expect(r.0 == 503, format!("status {}", r.0))?;
                        expect(
                            super::header(&r.1, "x-azlin-error") == Some("unavailable"),
                            format!("{:?}", super::header(&r.1, "x-azlin-error")),
                        )?;
                        expect(
                            super::header(&r.1, "x-azlin-alt-endpoints")
                                .map(|v| !v.is_empty())
                                .unwrap_or(false),
                            "no x-azlin-alt-endpoints".into(),
                        )?;
                        Ok(format!(
                            "alt {}",
                            super::header(&r.1, "x-azlin-alt-endpoints").unwrap_or("")
                        ))
                    },
                )
                .await;
            suite
                .run_text(&format!("{leader} joins its peers again"), || async {
                    proxy.clear().await?;
                    dh::set_fault(&n, json!({"clear": true})).await?;
                    Ok("cleared".to_string())
                })
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(6))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 1,
                    m,
                    ..Default::default()
                },
            )
            .await;
        }
        "latency" | "packet-loss" | "bandwidth" => {
            let Some(proxy) = &cx.proxy else {
                suite
                    .run_text("fault proxy present", || async {
                        Err("run `dev up --fault-proxy` for network scenarios".into())
                    })
                    .await;
                return suite;
            };
            let rule = match name {
                "latency" => {
                    let (latency, jitter) = latency_rule(runs_test_raft_timing(&dev.dev));
                    json!({"latency_ms": latency.get(), "jitter_ms": jitter.get()})
                }
                // "5 % of cluster transfers reset" (the catalogue): the proxy draws per 16 KiB
                // chunk, so 0.08 % per chunk is about 5 % of 1 MiB shard transfers; 5 % per chunk
                // reset about 96 % of them (CHAOSBLOCK28, as conn-reset-mid-upload in f9742030)
                "packet-loss" => json!({"loss_pct": 0.08}),
                _ => json!({"bandwidth_bps": 8_000_000}),
            };
            // every node's cluster link takes the rule, and the rule must act on the traffic
            // (ARCH27 K13: rules were set with `let _` on whichever ports existed, and nothing
            // showed they touched a byte)
            let ports: Vec<u16> = dev.nodes.iter().filter_map(|n| n.proxy_port).collect();
            suite
                .run_text(&format!("{name} on every cluster link"), || async {
                    if ports.len() != dev.nodes.len() {
                        return Err(format!(
                            "{} of {} nodes have a proxied port",
                            ports.len(),
                            dev.nodes.len()
                        ));
                    }
                    for p in &ports {
                        proxy.rule(*p, rule.clone()).await?;
                    }
                    Ok(format!("{} links, rule {rule}", ports.len()))
                })
                .await;
            let load = cx.load(name);
            suite
                .run_text("the rule acts on the cluster's traffic", || {
                    super::proof::proxy_rules_fired(proxy, &ports, Duration::from_secs(30))
                })
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(15))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 0,
                    m,
                    ..Default::default()
                },
            )
            .await;
        }
        "turso-down" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
            suite
                .run_text("stop sqld", || async { dh::stop_sqld() })
                .await;
            // Turso is down for the nodes too: their control fetches fail while the load runs
            suite
                .run_text("the nodes' control fetches fail while sqld is down", || {
                    control_fetch_fails(dev, Duration::from_secs(60))
                })
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(12))).await;
            suite
                .run_text("start sqld", || async {
                    dh::start_sqld().map_err(|e| e.to_string())?;
                    Ok("started".into())
                })
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(5))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 0,
                    m,
                    ..Default::default()
                },
            )
            .await;
        }
        "turso-stale" => {
            // the cache looks 25 h old on every node (Turso unreachable for a day): writes stop, reads go
            // on; the clock itself stays, so credentials remain valid
            suite
                .run_text("every node's cache looks 25 h old", || async {
                    for n in &dev.nodes {
                        dh::set_fault(n, json!({"control_age_secs": 25 * 3600})).await?;
                    }
                    Ok(format!("{} nodes", dev.nodes.len()))
                })
                .await;
            tokio::time::sleep(Duration::from_secs(1)).await;
            suite
                .run_text(
                    "a write is refused with 503 unavailable while the cache is stale",
                    || async {
                        let r = send(
                            &cx.target.http,
                            cx.target.client.put_object(
                                (cx.target.now)(),
                                "chaos/stale.txt",
                                b"x".to_vec(),
                                "",
                                vec![],
                            ),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        expect(
                            r.0 == 503
                                && super::header(&r.1, "x-azlin-error") == Some("unavailable"),
                            format!("{} {:?}", r.0, super::header(&r.1, "x-azlin-error")),
                        )?;
                        let r2 = send(
                            &cx.target.http,
                            cx.target.client.list_v2(
                                (cx.target.now)(),
                                "chaos/",
                                None,
                                10,
                                None,
                                None,
                            ),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        expect(r2.0 == 200, format!("read status {}", r2.0))?;
                        Ok("writes 503, reads 200".into())
                    },
                )
                .await;
            suite
                .run_text("the caches are fresh again", || dh::clear_faults(dev))
                .await;
            tokio::time::sleep(Duration::from_secs(1)).await;
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(4))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 0,
                    m,
                    ..Default::default()
                },
            )
            .await;
        }
        "disk-enospc" | "disk-slow" | "disk-removed" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(4))).await;
            let Some(n) = dev.nodes.get(1).cloned() else {
                suite.add(
                    "a second node",
                    std::time::Instant::now(),
                    Err("none".into()),
                );
                finish(cx, &mut suite, load, Expect::default()).await;
                return suite;
            };
            let fault = match name {
                "disk-enospc" => json!({"disk": "azlin-data0", "fault": {"enospc": true}}),
                "disk-slow" => json!({"disk": "azlin-data0", "fault": {"slow_io_ms": 300}}),
                _ => json!({"disk": "azlin-data0", "fault": {"removed": true}}),
            };
            let before =
                dh::admin_doc::<azlin_proto::admin_doc::DisksDoc>(&n, "/admin/disks").await;
            suite
                .run_text(&format!("{name} on {} azlin-data0", n.name), || async {
                    dh::set_fault(&n, fault).await?;
                    Ok("set".into())
                })
                .await;
            // the fault acts on the disk's I/O under the load: the proof it fired
            let label = vec!["azlin-data0".to_string()];
            suite
                .run_text("the fault acts on azlin-data0's I/O", || {
                    super::proof::disk_faults_fired(&n, &label, Duration::from_secs(60))
                })
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(10))).await;
            if name != "disk-slow" {
                // the node's other disks took the writes azlin-data0 refused
                suite
                    .run_text("the writes went to the other disks", || async {
                        let before = before.clone()?;
                        let after: azlin_proto::admin_doc::DisksDoc =
                            dh::admin_doc(&n, "/admin/disks").await?;
                        let grew = |label: &str| {
                            let of = |d: &azlin_proto::admin_doc::DisksDoc| {
                                d.disks.iter().find(|x| x.label == label).map(|x| x.used)
                            };
                            of(&after).unwrap_or(0) > of(&before).unwrap_or(0)
                        };
                        let others: Vec<&str> = after
                            .disks
                            .iter()
                            .map(|d| d.label.as_str())
                            .filter(|l| *l != "azlin-data0")
                            .collect();
                        let took: Vec<&str> = others.iter().copied().filter(|l| grew(l)).collect();
                        expect(
                            !took.is_empty(),
                            format!("none of {others:?} grew while azlin-data0 refused"),
                        )?;
                        Ok(format!("{took:?} took them"))
                    })
                    .await;
            }
            suite
                .run_text("the fault is cleared", || async {
                    dh::set_fault(&n, json!({"clear": true}))
                        .await
                        .map(|()| "cleared".to_string())
                })
                .await;
            let exp = Expect {
                nodes_down: if name == "disk-removed" { 1 } else { 0 },
                m,
                ..Default::default()
            };
            finish(cx, &mut suite, load, exp).await;
        }
        "node-refuses-writes" => {
            // one node refuses every piece write, as a node with read-only disks would: the
            // block keeps writing with k + m - 1 pieces, the node counts the pieces it misses,
            // and the repair fills them in once the fault is cleared
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
            let Some(n) = dev.nodes.get(1).cloned() else {
                suite.add(
                    "a second node",
                    std::time::Instant::now(),
                    Err("none".into()),
                );
                finish(cx, &mut suite, load, Expect::default()).await;
                return suite;
            };
            let before = dh::node_status(&n).await.map(|s| s.missing_pieces);
            suite
                .run_text(&format!("{} refuses every piece write", n.name), || async {
                    dh::set_fault(&n, json!({"refuse_writes": true})).await?;
                    Ok("set".into())
                })
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(8))).await;
            let what = format!(
                "the block writes on without {}, which counts the pieces it misses",
                n.name
            );
            suite
                .run_text(&what, || async {
                    let before = before.clone()?;
                    let st = dh::node_status(&n).await?;
                    let missing = st.missing_pieces;
                    let failed: Vec<&str> = st
                        .disks
                        .iter()
                        .filter(|d| d.failed)
                        .map(|d| d.label.as_str())
                        .collect();
                    let took = format!("missing pieces {before} -> {missing}: it took the writes");
                    expect(before >= 0 && missing > before, took)?;
                    expect(
                        failed.is_empty(),
                        format!("disks marked failed: {failed:?}"),
                    )?;
                    let n = missing - before;
                    Ok(format!("{n} piece(s) to repair, its disks untouched"))
                })
                .await;
            suite
                .run_text("the node takes writes again", || async {
                    dh::set_fault(&n, json!({"clear": true}))
                        .await
                        .map(|()| "cleared".to_string())
                })
                .await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 0,
                    m,
                    ..Default::default()
                },
            )
            .await;
        }
        "clock-skew" => {
            let load = cx.load(name);
            let (Some(n), Some(steady)) = (dev.nodes.get(2).cloned(), dev.nodes.first().cloned())
            else {
                suite.add(
                    "three nodes",
                    std::time::Instant::now(),
                    Err("fewer".into()),
                );
                finish(cx, &mut suite, load, Expect::default()).await;
                return suite;
            };
            suite
                .run_text(&format!("{} runs 10 min ahead", n.name), || async {
                    dh::set_fault(&n, json!({"clock_offset": 600}))
                        .await
                        .map(|()| "set".to_string())
                })
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(6))).await;
            // what depends on the skew: a request signed 7 minutes in the past is within SigV4's
            // 15 minutes for a node on time and 17 minutes off for the skewed one (the old check
            // sent a client 20 minutes off, which every node refuses, skew or not)
            suite
                .run_text(
                    "the skewed node refuses a request 7 min old that a node on time takes",
                    || async {
                        let get = |node: &super::super::dev::DevNode| {
                            let c = cx.target.for_node(&format!("http://127.0.0.1:{}", node.s3));
                            send(
                                &cx.target.http,
                                c.get_object((cx.target.now)() - 420, "chaos/none", None, vec![]),
                            )
                        };
                        let on_time = get(&steady).await.map_err(|e| e.to_string())?;
                        expect(
                            on_time.0 == 404,
                            format!("{} on time answered {}", steady.name, on_time.0),
                        )?;
                        let skewed = get(&n).await.map_err(|e| e.to_string())?;
                        let body = String::from_utf8_lossy(&skewed.2);
                        expect(
                            skewed.0 == 403 && body.contains("RequestTimeTooSkewed"),
                            format!(
                                "{} answered {} {}",
                                n.name,
                                skewed.0,
                                super::truncate(&body, 120)
                            ),
                        )?;
                        Ok(format!(
                            "{}: 404, {}: 403 RequestTimeTooSkewed",
                            steady.name, n.name
                        ))
                    },
                )
                .await;
            suite
                .run_text(&format!("{} is on time again", n.name), || async {
                    dh::set_fault(&n, json!({"clear": true}))
                        .await
                        .map(|()| "cleared".to_string())
                })
                .await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 0,
                    m,
                    ..Default::default()
                },
            )
            .await;
        }
        "two-down" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
            let (Some(a), Some(b)) = (dev.nodes.first().cloned(), dev.nodes.get(1).cloned()) else {
                suite.add("two nodes", std::time::Instant::now(), Err("fewer".into()));
                finish(cx, &mut suite, load, Expect::default()).await;
                return suite;
            };
            suite
                .run_text(&format!("kill -9 {} and {}", a.name, b.name), || async {
                    let one = dh::kill_node(&a, true)?;
                    let two = dh::kill_node(&b, true)?;
                    Ok(format!("{one}; {two}"))
                })
                .await;
            let can_serve = 2 <= m;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(8))).await;
            if !can_serve {
                suite
                    .run_text(
                        "without a majority every request fails fast with 503 unavailable",
                        || async {
                            let started = std::time::Instant::now();
                            let r = tokio::time::timeout(
                                Duration::from_secs(40),
                                send(
                                    &cx.target.http,
                                    cx.target
                                        .client
                                        .head_object((cx.target.now)(), "chaos/none"),
                                ),
                            )
                            .await;
                            let ms = started.elapsed().as_millis();
                            // a 503 `unavailable`, or the balancer refusing the connection: any
                            // other transport error is not "fails fast" (it passed before)
                            match r {
                                Ok(Ok(r)) => {
                                    let code = super::header(&r.1, "x-azlin-error");
                                    expect(
                                        r.0 == 503 && matches!(code, Some("unavailable") | None),
                                        format!("status {} {code:?}", r.0),
                                    )?;
                                    Ok(format!("503 in {ms} ms"))
                                }
                                Ok(Err(e)) if e.to_string().contains("refused") => Ok(format!(
                                    "connection refused by the balancer in {ms} ms ({e})"
                                )),
                                Ok(Err(e)) => Err(format!("{e} after {ms} ms")),
                                Err(_) => Err("hung past the timeout".into()),
                            }
                        },
                    )
                    .await;
            }
            // paging needs the heartbeats to age past the dev threshold (30 s, `Ops::new`)
            tokio::time::sleep(Duration::from_secs(31)).await;
            let pages =
                invariants::pages_from_turso_with(dev, azlin_proto::units::Secs::new(30)).await;
            suite
                .run_text(
                    if can_serve {
                        "4+2: a second failure pages exactly once, the block still serves"
                    } else {
                        "2+1: two nodes down page exactly once"
                    },
                    || async {
                        let pages = pages?;
                        expect(pages.len() == 1, format!("{pages:?}"))?;
                        pages
                            .into_iter()
                            .next()
                            .map(|p| p.message)
                            .ok_or_else(|| "no page".to_string())
                    },
                )
                .await;
            let ops = ops_for_dev();
            suite
                .run_text(
                    "the watcher opens exactly one page and does not repeat it",
                    || async {
                        let ops = ops.as_ref().map_err(|e| e.to_string())?;
                        // the pages the outage opens: the watcher's first run also opens its
                        // once-a-day report notice (n19), which is no page about the fault
                        // (CHAOSBLOCK28: "2 pages" were block-down:b1 and daily-report)
                        let mut opened = Vec::new();
                        for _ in 0..3 {
                            let w = ops.watch_once(true).await.map_err(|e| e.to_string())?;
                            opened.extend(
                                w.opened
                                    .iter()
                                    .filter(|a| a.class != azlin_proto::alerts::Class::DailyReport)
                                    .map(|a| a.key()),
                            );
                            tokio::time::sleep(Duration::from_secs(1)).await;
                        }
                        expect(
                            opened.len() == 1 && opened[0].starts_with("block-down"),
                            format!("{} pages opened over three runs: {opened:?}", opened.len()),
                        )?;
                        Ok(format!("one page, deduplicated: {}", opened[0]))
                    },
                )
                .await;
            suite
                .run_text(&format!("restart {} and {}", a.name, b.name), || async {
                    dh::restart_node(dev, &a).map_err(|e| e.to_string())?;
                    dh::restart_node(dev, &b).map_err(|e| e.to_string())?;
                    Ok("started".to_string())
                })
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(6))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 2,
                    m,
                    expect_serving: can_serve,
                    expect_page: false,
                    // without a majority the balancer and the nodes answer plain 503s
                    allowed_errors: if can_serve {
                        vec![]
                    } else {
                        [
                            "503",
                            "put-503",
                            "get-503",
                            "head-503",
                            "list-503",
                            "delete-503",
                        ]
                        .iter()
                        .map(|s| s.to_string())
                        .collect()
                    },
                    ..Default::default()
                },
            )
            .await;
        }
        "mass-delete" => {
            let c = cx.target.client.clone();
            const KEY: &str = "delete_rate_per_10s";
            // the rate as it was, put back at the end (it was set to "2000" whatever it was)
            let was = dev
                .ctl()
                .rows(
                    "select value from node_config where key = ?",
                    azlin_proto::args![KEY],
                )
                .await
                .map(|r| r.first().and_then(|row| row.get("value").cloned()))
                .map_err(|e| e.to_string());
            suite
                .run_text("the delete rate is 300 per 10 s", || async {
                    was.clone()?;
                    dev.ctl()
                        .node_config_set(KEY, "300")
                        .await
                        .map(|()| "set".to_string())
                        .map_err(|e| e.to_string())
                })
                .await;
            tokio::time::sleep(Duration::from_secs(3)).await;
            suite
                .run_text(
                    "500 deletes in a burst: at least one SlowDown (503)",
                    || async {
                        let mut slow = 0;
                        let mut other = 0;
                        for i in 0..500 {
                            let r = send(
                                &cx.target.http,
                                c.delete_object((cx.target.now)(), &format!("chaos/mass/{i}")),
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                            // the throttle answers S3's SlowDown, not any 503
                            let body = String::from_utf8_lossy(&r.2);
                            match r.0 {
                                204 => {}
                                503 if body.contains("<Code>SlowDown</Code>") => slow += 1,
                                _ => other += 1,
                            }
                        }
                        expect(slow > 0, "no delete was throttled".into())?;
                        expect(other == 0, format!("{other} unexpected statuses"))?;
                        Ok(format!("{slow} throttled"))
                    },
                )
                .await;
            suite
                .run_text("the delete rate is as it was", || async {
                    let ctl = dev.ctl();
                    match was.clone()? {
                        Some(v) => ctl
                            .node_config_set(KEY, &v)
                            .await
                            .map(|()| format!("{v} again")),
                        None => ctl
                            .client
                            .execute(
                                "delete from node_config where key = ?",
                                azlin_proto::args![KEY],
                            )
                            .await
                            .map(|_| "unset again".to_string())
                            .map_err(anyhow::Error::from),
                    }
                    .map_err(|e| e.to_string())
                })
                .await;
            tokio::time::sleep(Duration::from_secs(3)).await;
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(4))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 0,
                    m,
                    ..Default::default()
                },
            )
            .await;
        }
        "tampered-creds" => {
            let c = cx.target.client.clone();
            suite
                .run_text("a tampered session token is refused", || async {
                    let mut bad = c.clone();
                    let mut tok = bad
                        .session_token
                        .as_ref()
                        .map(|t| t.expose_owned())
                        .filter(|t| !t.is_empty())
                        .ok_or("the chaos credentials have no session token to tamper with")?;
                    let i = tok.len() / 2;
                    let ch = if &tok[i..i + 1] == "A" { "B" } else { "A" };
                    tok.replace_range(i..i + 1, ch);
                    bad.session_token = Some(tok.into());
                    let r = send(
                        &cx.target.http,
                        bad.head_object((cx.target.now)(), "chaos/none"),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                    expect(r.0 == 403, format!("status {}", r.0))?;
                    Ok("403".into())
                })
                .await;
            suite
                .run_text("a token under another key's id is refused", || async {
                    let other = dev::dev_creds_for(&cx.dev.dev, &cx.target.bucket, "d_other")
                        .map_err(|e| e.to_string())?;
                    let mut bad = c.clone();
                    bad.access_key_id = other.access_key_id;
                    bad.secret_access_key = other.secret_access_key;
                    let r = send(
                        &cx.target.http,
                        bad.head_object((cx.target.now)(), "chaos/none"),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                    expect(r.0 == 403, format!("status {}", r.0))?;
                    Ok("403".into())
                })
                .await;
            suite
                .run_text(
                    "a replayed request within the window is accepted, an expired one is not",
                    || async {
                        let req = c.head_object((cx.target.now)(), "chaos/none");
                        let r1 = send(&cx.target.http, req.clone())
                            .await
                            .map_err(|e| e.to_string())?;
                        let r2 = send(&cx.target.http, req)
                            .await
                            .map_err(|e| e.to_string())?;
                        expect(r1.0 == r2.0 && r1.0 == 404, format!("{} {}", r1.0, r2.0))?;
                        let old = send(
                            &cx.target.http,
                            c.head_object((cx.target.now)() - 3600, "chaos/none"),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        expect(old.0 == 403, format!("old date status {}", old.0))?;
                        Ok("replay 404/404, stale 403".into())
                    },
                )
                .await;
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 0,
                    m,
                    ..Default::default()
                },
            )
            .await;
        }
        "revoked-key" => {
            // a drive of its own, as the token server makes one: the drive `d_revoke` owns the
            // bucket `d-revoke` of this block, which is how a node knows a revocation is one of
            // its own block's drives and keeps it
            let drive = async {
                let ctl = dev.ctl();
                let block = ctl
                    .block_by_name(&dev.block)
                    .await
                    .map_err(|e| e.to_string())?;
                let quota = super::super::control::parse_size("1GB").map_err(|e| e.to_string())?;
                ctl.bucket_create(
                    "d-revoke",
                    &block,
                    quota,
                    false,
                    azlin_proto::units::Days::new(14),
                )
                .await
                .map_err(|e| e.to_string())?;
                dev::dev_creds_for(&cx.dev.dev, "d-revoke", "d_revoke").map_err(|e| e.to_string())
            }
            .await;
            suite
                .run_text("a revocation cuts the drive off within 30 s", || async {
                    let creds = drive.clone()?;
                    let c =
                        azlin_proto::s3req::S3Client::new(&cx.target.endpoint, "d-revoke", &creds);
                    // the nodes serve the new bucket from their next poll of Turso on
                    let made = std::time::Instant::now();
                    loop {
                        let r = send(
                            &cx.target.http,
                            c.put_object(
                                (cx.target.now)(),
                                "chaos/revoke.txt",
                                b"x".to_vec(),
                                "",
                                vec![],
                            ),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        if r.0 == 200 {
                            break;
                        }
                        if made.elapsed() > Duration::from_secs(30) {
                            return Err(format!("before: {} 30 s after the drive was made", r.0));
                        }
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    dev.ctl()
                        .revoke("d_revoke", None)
                        .await
                        .map_err(|e| e.to_string())?;
                    let started = std::time::Instant::now();
                    loop {
                        let r = send(
                            &cx.target.http,
                            c.put_object(
                                (cx.target.now)(),
                                "chaos/revoke.txt",
                                b"y".to_vec(),
                                "",
                                vec![],
                            ),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        if r.0 == 403
                            && super::header(&r.1, "x-azlin-error") == Some("credentials_revoked")
                        {
                            break;
                        }
                        if started.elapsed() > Duration::from_secs(30) {
                            return Err(format!("still accepted after 30 s (last {})", r.0));
                        }
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                    let first = started.elapsed().as_millis();
                    // every node applies it, not only the one the balancer chose: each refuses
                    // with the revocation's own code within the 30 s
                    let mut late = Vec::new();
                    for url in &cx.target.nodes {
                        let one = azlin_proto::s3req::S3Client::new(url, "d-revoke", &creds);
                        let mut last = String::new();
                        let refused = loop {
                            let r = send(
                                &cx.target.http,
                                one.put_object(
                                    (cx.target.now)(),
                                    "chaos/revoke.txt",
                                    b"z".to_vec(),
                                    "",
                                    vec![],
                                ),
                            )
                            .await;
                            match r {
                                Ok(r)
                                    if r.0 == 403
                                        && super::header(&r.1, "x-azlin-error")
                                            == Some("credentials_revoked") =>
                                {
                                    break true
                                }
                                Ok(r) => last = format!("{}", r.0),
                                Err(e) => last = e.to_string(),
                            }
                            if started.elapsed() > Duration::from_secs(30) {
                                break false;
                            }
                            tokio::time::sleep(Duration::from_millis(500)).await;
                        };
                        if !refused {
                            late.push(format!("{url}: {last}"));
                        }
                    }
                    expect(
                        late.is_empty(),
                        format!("nodes that still take it after 30 s: {late:?}"),
                    )?;
                    Ok(format!(
                        "cut off after {first} ms; every one of {} nodes refuses it",
                        cx.target.nodes.len()
                    ))
                })
                .await;
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 0,
                    m,
                    ..Default::default()
                },
            )
            .await;
        }
        "token-down" => {
            let load = cx.load(name);
            suite
                .run_text("stop the token server", || async { dh::stop_token() })
                .await;
            // what depends on the fault: the token server does not answer, and S3 does with the
            // credentials the clients hold (I6 then judges the load over the outage)
            let token_url = cx.target.token_url.clone();
            suite
                .run_text("the token server does not answer while S3 does", || async {
                    let url = token_url
                        .clone()
                        .ok_or("the environment has no token server")?;
                    let probe = cx
                        .target
                        .http
                        .get(&url)
                        .timeout(Duration::from_secs(3))
                        .send()
                        .await;
                    expect(probe.is_err(), format!("{url} answered while stopped"))?;
                    let r = send(
                        &cx.target.http,
                        cx.target
                            .client
                            .head_object((cx.target.now)(), "chaos/none"),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                    expect(r.0 == 404, format!("S3 answered {}", r.0))?;
                    Ok("token server silent, S3 answers".into())
                })
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(8))).await;
            suite
                .run_text("start the token server", || async {
                    dh::start_token(dev)
                        .map(|()| "started".to_string())
                        .map_err(|e| e.to_string())
                })
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 0,
                    m,
                    ..Default::default()
                },
            )
            .await;
        }
        "rolling-upgrade" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
            let ctl = dev.ctl();
            let version = format!("v-chaos-{}", azinit::util::now() % 100_000);
            suite
                .run_text(
                    "a test image signed with this run's key is published and active",
                    || async {
                        super::super::release::publish_test_image(&ctl, &version, false)
                            .await
                            .map_err(|e| e.to_string())?;
                        Ok(version.clone())
                    },
                )
                .await;
            suite
                .run_text(
                    "rollout start: every node reaches the new release, one at a time, 3 s soak",
                    || async {
                        super::super::release::rollout(
                            &ctl,
                            &version,
                            None,
                            false,
                            true,
                            Some((90, 3)),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        let st = ctl.statuses().await.map_err(|e| e.to_string())?;
                        let on: Vec<String> = st
                            .iter()
                            .filter(|s| s.release.as_deref() == Some(version.as_str()))
                            .map(|s| s.node_id.to_string())
                            .collect();
                        expect(
                            on.len() == dev.nodes.len(),
                            format!("{} of {} nodes on {version}", on.len(), dev.nodes.len()),
                        )?;
                        Ok(format!("{} nodes on {version}", on.len()))
                    },
                )
                .await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 0,
                    m,
                    expect_serving: true,
                    expect_page: false,
                    ..Default::default()
                },
            )
            .await;
        }
        "bad-release" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(2))).await;
            let ctl = dev.ctl();
            let version = format!("v-bad-{}", azinit::util::now() % 100_000);
            suite
                .run_text(
                    "an image signed with an untrusted key is published and active",
                    || async {
                        super::super::release::publish_test_image(&ctl, &version, true)
                            .await
                            .map_err(|e| e.to_string())?;
                        Ok(version.clone())
                    },
                )
                .await;
            suite
                .run_text(
                    "rollout start --no-wait, then no node leaves the running release",
                    || async {
                        // what each node runs now: an earlier scenario on the same stack (--no-up)
                        // may have left it on a test release rather than this build's version
                        let before: Vec<(i64, Option<String>)> = ctl
                            .statuses()
                            .await
                            .map_err(|e| e.to_string())?
                            .into_iter()
                            .map(|s| (s.node_id, s.release))
                            .collect();
                        super::super::release::rollout(&ctl, &version, None, false, true, None)
                            .await
                            .map_err(|e| e.to_string())?;
                        // the canary refuses it: an error event naming this release, shipped with
                        // the next heartbeat (10 s in dev)
                        let mut n = 0i64;
                        for _ in 0..45 {
                            tokio::time::sleep(Duration::from_secs(1)).await;
                            let errs = ctl
                                .rows(
                                    "select count(*) as n from node_events where kind = 'upgrade' and lower(level) like 'error%' and instr(message, ?) > 0",
                                    azlin_proto::args![version.as_str()],
                                )
                                .await
                                .map_err(|e| e.to_string())?;
                            n = errs
                                .first()
                                .and_then(|r| r.get("n"))
                                .and_then(|v| v.parse().ok())
                                .unwrap_or(0);
                            if n >= 1 {
                                break;
                            }
                        }
                        let st = ctl.statuses().await.map_err(|e| e.to_string())?;
                        let moved: Vec<String> = st
                            .iter()
                            .filter(|s| {
                                before
                                    .iter()
                                    .find(|(id, _)| *id == s.node_id)
                                    .is_some_and(|(_, r)| *r != s.release)
                            })
                            .map(|s| {
                                let on = s.release.as_deref().unwrap_or("-");
                                format!("node {} on {on}", s.node_id)
                            })
                            .collect();
                        expect(
                            moved.is_empty(),
                            format!(
                                "{} node(s) left the release they ran: {}",
                                moved.len(),
                                moved.join(", ")
                            ),
                        )?;
                        expect(n >= 1, format!("{n} upgrade error events for {version}"))?;
                        Ok(format!("refused on every node, {n} error event(s)"))
                    },
                )
                .await;
            // the untrusted release is desired no more, whatever the checks above found: left
            // set, later scenarios ran under it (TESTREVIEW27 bad_release_always_clears)
            suite
                .run_text("the untrusted release is desired no more", || async {
                    ctl.clear_desired_releases()
                        .await
                        .map(|_| "cleared".to_string())
                        .map_err(|e| e.to_string())
                })
                .await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 0,
                    m,
                    expect_serving: true,
                    expect_page: false,
                    ..Default::default()
                },
            )
            .await;
        }
        "crashloop" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
            let Some(victim) = dev.nodes.last().cloned() else {
                suite.add("a node", std::time::Instant::now(), Err("none".into()));
                finish(cx, &mut suite, load, Expect::default()).await;
                return suite;
            };
            suite
                .run_text(
                    &format!("{} killed and restarted every 5 s for 45 s", victim.name),
                    || async {
                        for i in 0..9 {
                            // each kill finds the process the restart before it started
                            dh::kill_node(&victim, true).map_err(|e| format!("kill {i}: {e}"))?;
                            tokio::time::sleep(Duration::from_secs(2)).await;
                            dh::restart_node(dev, &victim).map_err(|e| e.to_string())?;
                            tokio::time::sleep(Duration::from_secs(3)).await;
                        }
                        Ok("9 restarts".into())
                    },
                )
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(8))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 1,
                    m,
                    expect_serving: true,
                    expect_page: false,
                    ..Default::default()
                },
            )
            .await;
        }
        "restart-all" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
            suite
                .run_text("every node killed at once, then restarted", || async {
                    for n in &dev.nodes {
                        dh::kill_node(n, true)?;
                    }
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    for n in &dev.nodes {
                        dh::restart_node(dev, n).map_err(|e| e.to_string())?;
                    }
                    Ok(format!("{} nodes restarted", dev.nodes.len()))
                })
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(10))).await;
            suite
                .run_text("the block serves again within 20 s", || async {
                    for _ in 0..20 {
                        let r = send(
                            &cx.target.http,
                            cx.target.client.list_v2(
                                (cx.target.now)(),
                                "chaos/",
                                None,
                                1,
                                None,
                                None,
                            ),
                        )
                        .await;
                        if matches!(r, Ok(ref r) if r.0 == 200) {
                            return Ok("200".into());
                        }
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    }
                    Err("no 200 within 20 s".into())
                })
                .await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: dev.nodes.len(),
                    m,
                    expect_serving: false,
                    expect_page: false,
                    allowed_errors: [
                        "503",
                        "put-503",
                        "get-503",
                        "head-503",
                        "list-503",
                        "delete-503",
                    ]
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
                    ..Default::default()
                },
            )
            .await;
        }
        "sqld-restart" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
            suite
                .run_text("sqld stopped and started three times", || async {
                    for i in 0..3 {
                        dh::stop_sqld().map_err(|e| format!("stop {i}: {e}"))?;
                        tokio::time::sleep(Duration::from_secs(4)).await;
                        dh::start_sqld().map_err(|e| e.to_string())?;
                        tokio::time::sleep(Duration::from_secs(4)).await;
                    }
                    Ok("3 restarts".into())
                })
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(5))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 0,
                    m,
                    expect_serving: true,
                    expect_page: false,
                    ..Default::default()
                },
            )
            .await;
        }
        "cold-start" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
            let Some(victim) = dev.nodes.get(1).cloned() else {
                suite.add(
                    "a second node",
                    std::time::Instant::now(),
                    Err("none".into()),
                );
                finish(cx, &mut suite, load, Expect::default()).await;
                return suite;
            };
            suite
                .run_text(
                    &format!(
                        "sqld down, {} restarted: up from control-cache.json",
                        victim.name
                    ),
                    || async {
                        dh::stop_sqld()?;
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        dh::kill_node(&victim, true)?;
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        dh::restart_node(dev, &victim).map_err(|e| e.to_string())?;
                        let mut last = String::from("no answer");
                        for _ in 0..30 {
                            tokio::time::sleep(Duration::from_secs(1)).await;
                            match dh::node_status(&victim).await {
                                // ready with the control plane down: it fetched nothing, so it
                                // came up from its cache (the fetch error proves sqld was down)
                                Ok(st) if st.ready && st.control_error.is_some() => {
                                    dh::start_sqld().map_err(|e| e.to_string())?;
                                    return Ok(format!(
                                        "ready with control plane down (release {})",
                                        st.release
                                    ));
                                }
                                Ok(st) => {
                                    last = format!(
                                        "ready {} ({}), control error {:?}",
                                        st.ready, st.reason, st.control_error
                                    )
                                }
                                Err(e) => last = e,
                            }
                        }
                        let restarted = dh::start_sqld();
                        Err(format!(
                            "not ready from its cache within 30 s ({last}); sqld start: {restarted:?}"
                        ))
                    },
                )
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(6))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 1,
                    m,
                    expect_serving: true,
                    expect_page: false,
                    ..Default::default()
                },
            )
            .await;
        }
        "quota-exceeded" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(2))).await;
            let ctl = dev.ctl();
            let bucket = format!("d-quota-{}", azinit::util::now() % 100_000);
            suite
                .run_text("a bucket with a 1 MiB quota", || async {
                    let b = ctl
                        .block_by_name(&dev.block)
                        .await
                        .map_err(|e| e.to_string())?;
                    ctl.bucket_create(
                        &bucket,
                        &b,
                        azlin_proto::units::ByteSize::mib(1),
                        false,
                        azlin_proto::units::Days::new(14),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    Ok(bucket.clone())
                })
                .await;
            suite
                .run_text(
                    "600 KiB fits, the next 600 KiB is quota_exceeded, the first object still reads and lists",
                    || async {
                        let creds = dev::dev_creds_for(&dev.dev, &bucket, "d_quota")
                            .map_err(|e| e.to_string())?;
                        let c = azlin_proto::s3req::S3Client::new(&dev.dev.endpoint, &bucket, &creds);
                        let body: Vec<u8> = (0..600 * 1024u32).map(|i| (i % 251) as u8).collect();
                        let r1 = send(&cx.target.http, c.put_object((cx.target.now)(), "a.bin", body.clone(), "", vec![]))
                            .await
                            .map_err(|e| e.to_string())?;
                        expect(r1.0 == 200, format!("first put {}", r1.0))?;
                        let r2 = send(&cx.target.http, c.put_object((cx.target.now)(), "b.bin", body.clone(), "", vec![]))
                            .await
                            .map_err(|e| e.to_string())?;
                        expect(
                            r2.0 >= 400 && super::header(&r2.1, "x-azlin-error") == Some("quota_exceeded"),
                            format!("second put {} {:?}", r2.0, super::header(&r2.1, "x-azlin-error")),
                        )?;
                        let r3 = send(&cx.target.http, c.get_object((cx.target.now)(), "a.bin", None, vec![]))
                            .await
                            .map_err(|e| e.to_string())?;
                        expect(r3.0 == 200 && r3.2 == body, format!("get {}", r3.0))?;
                        let r4 = send(&cx.target.http, c.list_v2((cx.target.now)(), "", None, 10, None, None))
                            .await
                            .map_err(|e| e.to_string())?;
                        expect(r4.0 == 200, format!("list {}", r4.0))?;
                        Ok(format!("{} then {} quota_exceeded", r1.0, r2.0))
                    },
                )
                .await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 0,
                    m,
                    expect_serving: true,
                    expect_page: false,
                    ..Default::default()
                },
            )
            .await;
        }
        "upgrade-panic" | "upgrade-hang" => {
            let behaviour = if name == "upgrade-panic" {
                "panic"
            } else {
                "hang"
            };
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
            let ctl = dev.ctl();
            let version = format!("v-{behaviour}-{}", azinit::util::now() % 100_000);
            let Some(canary) = dev.nodes.iter().max_by_key(|n| n.slot).cloned() else {
                suite.add("a canary", std::time::Instant::now(), Err("no node".into()));
                finish(cx, &mut suite, load, Expect::default()).await;
                return suite;
            };
            suite
                .run_text(
                    &format!("a release that {behaviour}s on start is published"),
                    || async {
                        super::super::release::publish_test_image(&ctl, &version, false)
                            .await
                            .map_err(|e| e.to_string())?;
                        ctl.node_config_set(&format!("dev_release_behaviour:{version}"), behaviour)
                            .await
                            .map_err(|e| e.to_string())?;
                        tokio::time::sleep(Duration::from_secs(3)).await;
                        Ok(version.clone())
                    },
                )
                .await;
            suite
                .run_text(
                    "rollout start stops at the canary (wait 40 s, soak 2 s)",
                    || async {
                        let r = super::super::release::rollout(
                            &ctl,
                            &version,
                            None,
                            false,
                            true,
                            Some((40, 2)),
                        )
                        .await;
                        expect(r.is_err(), format!("rollout returned {r:?}"))?;
                        let st = ctl.statuses().await.map_err(|e| e.to_string())?;
                        let moved = st
                            .iter()
                            .filter(|s| s.release.as_deref() == Some(version.as_str()) && s.ready)
                            .count();
                        expect(
                            moved == 0,
                            format!("{moved} node(s) healthy on the broken release"),
                        )?;
                        // this release's stop, not one an earlier scenario on the stack left
                        let log = ctl
                            .rows(
                                "select action from rollout_log where action = 'rollout-stopped' and instr(detail, ?) > 0",
                                azlin_proto::args![version.as_str()],
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                        expect(
                            !log.is_empty(),
                            format!("no rollout-stopped entry for {version}"),
                        )?;
                        Ok(format!("stopped at {}", canary.name))
                    },
                )
                .await;
            suite
                .run_text("the other two nodes still serve the block", || async {
                    let r = send(
                        &cx.target.http,
                        cx.target.client.put_object(
                            (cx.target.now)(),
                            "chaos/after-broken.txt",
                            b"ok".to_vec(),
                            "",
                            vec![],
                        ),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                    expect(r.0 == 200, format!("put {}", r.0))?;
                    Ok("200".into())
                })
                .await;
            // undo: no desired release, the canary back on the running release; an undo that
            // fails leaves the broken release desired for every later scenario, so it is a check
            suite
                .run_text("undo: the canary back on the running release", || async {
                    ctl.clear_desired_releases()
                        .await
                        .map_err(|e| e.to_string())?;
                    ctl.node_config_set(&format!("dev_release_behaviour:{version}"), "")
                        .await
                        .map_err(|e| e.to_string())?;
                    // the canary may be down already (the release panicked): then only restart
                    let killed = dh::kill_node(&canary, true).unwrap_or_else(|e| e);
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    dh::restart_node(dev, &canary).map_err(|e| e.to_string())?;
                    Ok(format!("{killed}; restarted"))
                })
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(8))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 1,
                    m,
                    expect_serving: true,
                    expect_page: false,
                    ..Default::default()
                },
            )
            .await;
        }
        "mixed-versions" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
            let ctl = dev.ctl();
            let version = format!("v-mixed-{}", azinit::util::now() % 100_000);
            suite
                .run_text(
                    "a test release is published and the canary alone moves to it",
                    || async {
                        super::super::release::publish_test_image(&ctl, &version, false)
                            .await
                            .map_err(|e| e.to_string())?;
                        super::super::release::rollout(&ctl, &version, None, false, true, None)
                            .await
                            .map_err(|e| e.to_string())?;
                        for _ in 0..60 {
                            tokio::time::sleep(Duration::from_secs(1)).await;
                            let st = ctl.statuses().await.map_err(|e| e.to_string())?;
                            let on = st
                                .iter()
                                .filter(|s| {
                                    s.release.as_deref() == Some(version.as_str()) && s.ready
                                })
                                .count();
                            if on == 1 {
                                return Ok("one node on the new release".into());
                            }
                        }
                        Err("the canary did not reach the new release within 60 s".into())
                    },
                )
                .await;
            // mixed releases serve together for a while
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(12))).await;
            suite
                .run_text(
                    "the rest follow (rollout start again, 2 s soak)",
                    || async {
                        super::super::release::rollout(
                            &ctl,
                            &version,
                            None,
                            false,
                            true,
                            Some((90, 2)),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        let st = ctl.statuses().await.map_err(|e| e.to_string())?;
                        let on = st
                            .iter()
                            .filter(|s| s.release.as_deref() == Some(version.as_str()))
                            .count();
                        expect(
                            on == dev.nodes.len(),
                            format!("{on} of {} nodes", dev.nodes.len()),
                        )?;
                        Ok(format!("{on} nodes on {version}"))
                    },
                )
                .await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 0,
                    m,
                    expect_serving: true,
                    expect_page: false,
                    ..Default::default()
                },
            )
            .await;
        }
        "node-replace" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(4))).await;
            let Some(old) = dev.nodes.iter().max_by_key(|n| n.slot).cloned() else {
                suite.add(
                    "a node to replace",
                    std::time::Instant::now(),
                    Err("none".into()),
                );
                finish(cx, &mut suite, load, Expect::default()).await;
                return suite;
            };
            suite
                .run_text(
                    &format!("{} dies and a fresh node takes its slot", old.name),
                    || async {
                        dh::kill_node(&old, true)?;
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        let nd = dev::replace_node(&old.name, false)
                            .await
                            .map_err(|e| e.to_string())?;
                        let mut last = String::from("no answer");
                        for _ in 0..90 {
                            tokio::time::sleep(Duration::from_secs(1)).await;
                            match dh::node_status(&nd).await {
                                Ok(st) if st.ready => {
                                    return Ok(format!("{} ready in slot {}", nd.name, nd.slot))
                                }
                                Ok(st) => last = st.reason,
                                Err(e) => last = e,
                            }
                        }
                        Err(format!(
                            "the replacement did not become ready within 90 s ({last})"
                        ))
                    },
                )
                .await;
            // the invariants below read the (updated) dev.json through a fresh view
            let fresh = match DevView::load() {
                Ok(v) => v,
                Err(e) => {
                    // the old view lacks the newcomer: say so, the checks below then fail on it
                    suite.add(
                        "the environment after the replacement",
                        std::time::Instant::now(),
                        Err(e.to_string()),
                    );
                    dev.clone()
                }
            };
            let cx2 = Ctx {
                dev: fresh,
                target: cx.target.clone(),
                res: cx.res.clone(),
                quick: cx.quick,
                proxy: None,
                v1: cx.v1,
            };
            // RC1: the newcomer held none of the slot's older pieces; its audit marked them, the
            // repair rebuilt them, and a second pass on every node finds nothing absent
            suite
                .run_text(
                    "every node holds every piece of its slot after the refill (slot audit)",
                    || async {
                        let (ok, vals) =
                            invariants::wait_repaired(&cx2.dev, Duration::from_secs(300)).await;
                        expect(ok, format!("missing pieces after 300 s: {vals:?}"))?;
                        let absent = audit_all(&cx2.dev, Duration::from_secs(300)).await?;
                        let bad: Vec<_> = absent.iter().filter(|(_, a)| *a > 0).collect();
                        expect(bad.is_empty(), format!("absent pieces: {bad:?}"))?;
                        Ok(format!("{absent:?}"))
                    },
                )
                .await;
            // RC11: a block is one node per slot; a node beyond them is refused, never a voter
            suite
                .run_text(
                    &format!(
                        "a node in slot {} of the {}+{} block is refused",
                        cx2.dev.k + cx2.dev.m,
                        cx2.dev.k,
                        cx2.dev.m
                    ),
                    || async {
                        let ctl = cx2.dev.ctl();
                        let block = ctl
                            .block_by_name(&cx2.dev.block)
                            .await
                            .map_err(|e| e.to_string())?;
                        let key = ctl.block_key(&block.name).map_err(|e| e.to_string())?;
                        let spec = dev::NodeSpec {
                            slot: cx2.dev.k + cx2.dev.m,
                            name: "nextra".into(),
                            idx: 90,
                            proxy_port: None,
                            release_override: None,
                            disks: 1,
                            vm: false,
                            iroh_relay: cx2.dev.dev.iroh_relay.clone(),
                            // RC11: the block store refuses a slot past its layout
                            beyond_layout: false,
                        };
                        match dev::register_node(&ctl, &block, &key, spec).await {
                            Err(e) => Ok(format!("{e:#}")),
                            Ok(nd) => {
                                let _ = ctl
                                    .client
                                    .execute(
                                        "delete from nodes where id = ?",
                                        azlin_proto::args![nd.id],
                                    )
                                    .await;
                                Err("a 4th node was registered in a 3-slot block".into())
                            }
                        }
                    },
                )
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(8))).await;
            finish(
                &cx2,
                &mut suite,
                load,
                Expect {
                    nodes_down: 1,
                    m,
                    expect_serving: true,
                    expect_page: false,
                    ..Default::default()
                },
            )
            .await;
        }
        "secret-rotation" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
            let ctl = dev.ctl();
            suite
                .run_text(
                    "block secrets rotated; old and new credentials both work",
                    || async {
                        let b = ctl
                            .block_by_name(&dev.block)
                            .await
                            .map_err(|e| e.to_string())?;
                        let master = ctl.token_master().map_err(|e| e.to_string())?;
                        let epochs = ctl
                            .block_secrets_rotate(&b, &master)
                            .await
                            .map_err(|e| e.to_string())?;
                        tokio::time::sleep(Duration::from_secs(4)).await;
                        let r_old = send(
                            &cx.target.http,
                            cx.target.client.put_object(
                                (cx.target.now)(),
                                "chaos/rot-old.txt",
                                b"old".to_vec(),
                                "",
                                vec![],
                            ),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        expect(r_old.0 == 200, format!("old creds put {}", r_old.0))?;
                        let fresh = dev::dev_creds_for(&dev.dev, &cx.target.bucket, "d_rotated")
                            .map_err(|e| e.to_string())?;
                        let c = azlin_proto::s3req::S3Client::new(
                            &dev.dev.endpoint,
                            &cx.target.bucket,
                            &fresh,
                        );
                        let r_new = send(
                            &cx.target.http,
                            c.put_object(
                                (cx.target.now)(),
                                "chaos/rot-new.txt",
                                b"new".to_vec(),
                                "",
                                vec![],
                            ),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        expect(r_new.0 == 200, format!("new creds put {}", r_new.0))?;
                        Ok(format!("epochs {epochs:?}"))
                    },
                )
                .await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 0,
                    m,
                    expect_serving: true,
                    expect_page: false,
                    ..Default::default()
                },
            )
            .await;
        }
        "master-rotation" => master_rotation(cx, &mut suite).await,
        "disk-hot-add" | "disk-evacuate" => {
            use azlin_proto::admin_doc::{DisksDoc, MoveState};
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(4))).await;
            let Some(n) = dev.nodes.get(1).cloned() else {
                suite.add(
                    "a second node",
                    std::time::Instant::now(),
                    Err("none".into()),
                );
                finish(cx, &mut suite, load, Expect::default()).await;
                return suite;
            };
            let disks = dh::admin_doc::<DisksDoc>(&n, "/admin/disks").await;
            let count = match &disks {
                Ok(d) if !d.disks.is_empty() => d.disks.len(),
                other => {
                    suite.add(
                        &format!("{}'s disks", n.name),
                        std::time::Instant::now(),
                        Err(format!("{other:?}")),
                    );
                    finish(cx, &mut suite, load, Expect::default()).await;
                    return suite;
                }
            };
            let used_of = |d: &DisksDoc, label: &str| {
                d.disks.iter().find(|x| x.label == label).map(|x| x.used)
            };
            let new_label = format!("azlin-data{count}");
            let new_dir = std::path::Path::new(&n.dir).join(&new_label);
            suite
                .run_text(
                    &format!("{} gets {new_label} and `disk rescan` picks it up", n.name),
                    || async {
                        std::fs::create_dir_all(&new_dir).map_err(|e| e.to_string())?;
                        let r = dh::admin_post(&n, "/admin/disks/rescan", json!({})).await?;
                        let found: azlin_proto::admin_doc::DiskRescan =
                            serde_json::from_str(&r).map_err(|e| format!("{e}: {r}"))?;
                        expect(
                            found.added.contains(&new_label),
                            format!("rescan answered {r}"),
                        )?;
                        Ok(r)
                    },
                )
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(6))).await;
            let after_add = dh::admin_doc::<DisksDoc>(&n, "/admin/disks").await;
            suite
                .run_text("new writes land on the new disk", || async {
                    let v = after_add.clone()?;
                    let used = used_of(&v, &new_label)
                        .ok_or_else(|| format!("{new_label} is not listed"))?;
                    expect(used > 0, format!("{new_label} used {used}"))?;
                    Ok(format!("{used} bytes"))
                })
                .await;
            if name == "disk-hot-add" {
                suite
                    .run_text("`disk rebalance` evens the disks out", || async {
                        let before = used_of(&after_add.clone()?, &new_label).unwrap_or(0);
                        dh::admin_post(&n, "/admin/disks/rebalance", json!({})).await?;
                        for _ in 0..60 {
                            tokio::time::sleep(Duration::from_secs(2)).await;
                            let v: DisksDoc = dh::admin_doc(&n, "/admin/disks").await?;
                            if v.rebalancing {
                                continue;
                            }
                            let r = v.last_rebalance.clone().ok_or("no rebalance ran")?;
                            expect(r.state == MoveState::Done, format!("rebalance {r:?}"))?;
                            // a rebalance that moved nothing evened nothing out (it passed)
                            let grew = used_of(&v, &new_label).unwrap_or(0);
                            expect(
                                r.moved > 0 && grew > before,
                                format!(
                                    "{} pieces moved, {new_label} {before} -> {grew} bytes",
                                    r.moved
                                ),
                            )?;
                            return Ok(format!(
                                "{} pieces moved, {new_label} {before} -> {grew} bytes",
                                r.moved
                            ));
                        }
                        Err("rebalance still running after 2 min".into())
                    })
                    .await;
            } else {
                let victim = "azlin-data0".to_string();
                suite
                    .run_text(
                        &format!("`disk evacuate {victim}` finishes under load"),
                        || async {
                            dh::admin_post(&n, "/admin/disks/evacuate", json!({"label": victim}))
                                .await?;
                            for _ in 0..90 {
                                tokio::time::sleep(Duration::from_secs(2)).await;
                                let v: DisksDoc = dh::admin_doc(&n, "/admin/disks").await?;
                                let Some(ev) = v.evacuations.iter().find(|e| e.label == victim)
                                else {
                                    continue;
                                };
                                match ev.state {
                                    MoveState::Done => {
                                        let listed = v.disks.iter().any(|d| d.label == victim);
                                        expect(!listed, "evacuated disk still listed".into())?;
                                        return Ok(format!(
                                            "{} pieces, {} bytes",
                                            ev.moved,
                                            ev.bytes.get()
                                        ));
                                    }
                                    MoveState::Error => return Err(format!("{ev:?}")),
                                    MoveState::Running => {}
                                }
                            }
                            Err("evacuation not done after 3 min".into())
                        },
                    )
                    .await;
                suite
                    .run_text("the disk is pulled (directory renamed away)", || async {
                        let dir = std::path::Path::new(&n.dir).join(&victim);
                        std::fs::rename(&dir, dir.with_extension("pulled"))
                            .map_err(|e| e.to_string())?;
                        Ok("pulled".into())
                    })
                    .await;
                tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(6))).await;
                // RC28: nothing the node still references was on the pulled disk (a piece the
                // evacuation could not read was marked missing and rebuilt from the peers)
                suite
                    .run_text(
                        "after the pull every node holds every piece of its slot (slot audit)",
                        || async {
                            let (ok, vals) =
                                invariants::wait_repaired(dev, Duration::from_secs(180)).await;
                            expect(ok, format!("missing pieces: {vals:?}"))?;
                            let absent = audit_all(dev, Duration::from_secs(180)).await?;
                            let bad: Vec<_> = absent.iter().filter(|(_, a)| *a > 0).collect();
                            expect(bad.is_empty(), format!("absent pieces: {bad:?}"))?;
                            Ok(format!("{absent:?}"))
                        },
                    )
                    .await;
            }
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 0,
                    m,
                    expect_serving: true,
                    ..Default::default()
                },
            )
            .await;
        }
        "site-drain" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(4))).await;
            let ctl = dev.ctl();
            let layout = format!("{}+{}", dev.k, dev.m);
            let sites_mod = super::super::sites::sites;
            suite
                .run_text(
                    "sites rented (the first block) and own (a second block) exist",
                    || async {
                        super::super::sites::create(
                            &ctl,
                            "rented",
                            "dc1",
                            Some("dc-a"),
                            "kvm-x86-v3-virtio",
                            100,
                            None,
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        super::super::sites::create(
                            &ctl,
                            "own",
                            "own",
                            Some("rack1"),
                            "qemu-arm64-v80-virtio",
                            100,
                            None,
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        for n in &dev.nodes {
                            super::super::sites::node_set_site(&ctl, &n.name, Some("rented"), None)
                                .await
                                .map_err(|e| e.to_string())?;
                        }
                        let added = dev::add_block("b2", &layout, "local", None)
                            .await
                            .map_err(|e| e.to_string())?;
                        for n in &added {
                            super::super::sites::node_set_site(&ctl, &n.name, Some("own"), None)
                                .await
                                .map_err(|e| e.to_string())?;
                        }
                        Ok(format!(
                            "{} sites, b2 with {} nodes",
                            sites_mod(&ctl).await.map(|s| s.len()).unwrap_or(0),
                            added.len()
                        ))
                    },
                )
                .await;
            let ops = super::super::ops::Ops::new(Default::default(), dev::DEV_ENV.into()).ok();
            suite
                .run_text(
                    "`site prefer own`: a new bucket is placed on b2",
                    || async {
                        let ops = ops.as_ref().ok_or("ops")?;
                        super::super::sites::prefer(&ctl, "own", 200, 50)
                            .await
                            .map_err(|e| e.to_string())?;
                        tokio::time::sleep(Duration::from_secs(12)).await; // a heartbeat from b2
                        let b = super::super::sites::pick_block(ops, None)
                            .await
                            .map_err(|e| e.to_string())?;
                        expect(b.name == "b2", format!("placement picked {}", b.name))?;
                        Ok("b2".into())
                    },
                )
                .await;
            suite
                .run_text(
                    "`site drain rented --move` moves the test bucket while writes continue",
                    || async {
                        let ops = ops.as_ref().ok_or("ops")?;
                        super::super::sites::drain(ops, "rented", true, false, false, true)
                            .await
                            .map_err(|e| e.to_string())?;
                        let b = ctl
                            .buckets(None)
                            .await
                            .map_err(|e| e.to_string())?
                            .into_iter()
                            .find(|b| b.name == cx.target.bucket)
                            .ok_or("bucket row")?;
                        let b2 = ctl.block_by_name("b2").await.map_err(|e| e.to_string())?;
                        expect(b.block_id == b2.id, "bucket not on b2".into())?;
                        Ok("moved".into())
                    },
                )
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(4))).await;
            let ledger = load.stop().await;
            suite
                .run_text("every acknowledged object reads back from b2", || async {
                    let d = dev::load_dev().map_err(|e| e.to_string())?;
                    let b2 = ctl.block_by_name("b2").await.map_err(|e| e.to_string())?;
                    let creds = dev::dev_creds_on_block(&d, b2.id, &cx.target.bucket, "d_moved")
                        .map_err(|e| e.to_string())?;
                    let c =
                        azlin_proto::s3req::S3Client::new(&b2.endpoint, &cx.target.bucket, &creds);
                    let writes: Vec<(String, [u8; 32])> = ledger
                        .writes
                        .lock()
                        .map_err(|_| "ledger lock")?
                        .iter()
                        .map(|(k, r)| (k.clone(), r.blake3))
                        .collect();
                    let deleted = ledger.deleted.lock().map_err(|_| "ledger lock")?.clone();
                    let mut bad = Vec::new();
                    for (k, h) in &writes {
                        if deleted.contains(k) {
                            continue;
                        }
                        let r = send(
                            &cx.target.http,
                            c.get_object((cx.target.now)(), k, None, vec![]),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        if r.0 != 200 || blake3::hash(&r.2).as_bytes() != h {
                            bad.push(format!("{k}: {}", r.0));
                        }
                    }
                    expect(bad.is_empty(), format!("{bad:?}"))?;
                    super::proof::seen(writes.len(), "objects read back from b2", "every one")
                })
                .await;
            suite
                .run_text(
                    "`site status` shows rented draining with no bucket left",
                    || async {
                        let ops = ops.as_ref().ok_or("ops")?;
                        let t = super::super::sites::status_text(ops)
                            .await
                            .map_err(|e| e.to_string())?;
                        expect(
                            t.contains("DRAINING") && t.contains("0 bucket(s) still here"),
                            t.clone(),
                        )?;
                        Ok("drained".into())
                    },
                )
                .await;
            let _ = &cx.res;
        }
        "bucket-move-under-load" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(4))).await;
            let ctl = dev.ctl();
            let layout = format!("{}+{}", dev.k, dev.m);
            suite
                .run_text("a second block b2 joins the environment", || async {
                    let added = dev::add_block("b2", &layout, "local", None)
                        .await
                        .map_err(|e| e.to_string())?;
                    Ok(format!("{} nodes", added.len()))
                })
                .await;
            // RC4: an object with its type and metadata, and a client that follows the bucket's
            // row (overwrites and deletes on whichever block the row names) during the move
            let meta_key = "chaos/moved-meta.txt";
            let meta_put = cx.target.client.put_object(
                (cx.target.now)(),
                meta_key,
                b"with metadata".to_vec(),
                "text/plain",
                vec![("x-amz-meta-azl1".into(), "v1".into())],
            );
            let meta_ok = send(&cx.target.http, meta_put)
                .await
                .map(|r| r.0 == 200)
                .unwrap_or(false);
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let follower = follow_bucket(
                cx.target.http.clone(),
                cx.target.bucket.clone(),
                "chaos/follow/".into(),
                stop.clone(),
            );
            suite
                .run_text(
                    "bucket move --to b2 (copy), then --finish while writes continue",
                    || async {
                        super::super::fleet::bucket_move(
                            &ctl,
                            &cx.target.bucket,
                            "b2",
                            false,
                            true,
                        )
                        .await
                        .map_err(|e| format!("{e:#}"))?;
                        let ops = ops_for_dev().map_err(|e| e.to_string())?;
                        super::super::fleet::bucket_move_finish(&ops, &cx.target.bucket, true)
                            .await
                            .map_err(|e| format!("{e:#}"))?;
                        Ok("moved".into())
                    },
                )
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(4))).await;
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            let followed: Result<Followed, String> = match follower.await {
                Ok(r) => r,
                Err(e) => Err(format!("the follower: {e}")),
            };
            // the client wrote through the move: acknowledged on the old block before the
            // switch and on b2 after it (over nothing, the check below passed)
            suite
                .run_text(
                    "the following client was acknowledged on both blocks",
                    || async {
                        let f = followed.as_ref().map_err(Clone::clone)?;
                        expect(
                            f.acks.len() >= 2 && f.acks.values().all(|n| *n >= 3),
                            format!("acknowledged per block: {:?}", f.acks),
                        )?;
                        Ok(format!("{:?}", f.acks))
                    },
                )
                .await;
            suite
                .run_text(
                    "a client that followed the row: its last acknowledged write or delete of each key is what b2 holds (nothing overwritten by the copy, no delete undone)",
                    || async {
                        let d = dev::load_dev().map_err(|e| e.to_string())?;
                        let b2 = ctl.block_by_name("b2").await.map_err(|e| e.to_string())?;
                        let creds =
                            dev::dev_creds_on_block(&d, b2.id, &cx.target.bucket, "d_moved")
                                .map_err(|e| e.to_string())?;
                        let c = S3Client::new(&b2.endpoint, &cx.target.bucket, &creds);
                        let followed = &followed.as_ref().map_err(Clone::clone)?.last;
                        let mut bad = Vec::new();
                        for (key, want) in followed {
                            let r = send(&cx.target.http, c.get_object((cx.target.now)(), key, None, vec![]))
                                .await
                                .map_err(|e| e.to_string())?;
                            let fine = match want {
                                Some(h) => r.0 == 200 && blake3::hash(&r.2).as_bytes() == h,
                                None => r.0 == 404,
                            };
                            if !fine {
                                bad.push(format!("{key}: {} (wanted {})", r.0, if want.is_some() { "the last write" } else { "deleted" }));
                            }
                        }
                        expect(bad.is_empty(), format!("{bad:?} (a delete the old block took after the switch is RS3D17's: moved-away copies take operator deletes only)"))?;
                        super::proof::seen(followed.len(), "keys the client followed", "each as b2 holds it")
                    },
                )
                .await;
            suite
                .run_text(
                    "the moved object keeps its content type and metadata",
                    || async {
                        expect(meta_ok, "the object with metadata was not written".into())?;
                        let d = dev::load_dev().map_err(|e| e.to_string())?;
                        let b2 = ctl.block_by_name("b2").await.map_err(|e| e.to_string())?;
                        let creds =
                            dev::dev_creds_on_block(&d, b2.id, &cx.target.bucket, "d_moved")
                                .map_err(|e| e.to_string())?;
                        let c = S3Client::new(&b2.endpoint, &cx.target.bucket, &creds);
                        let r = send(
                            &cx.target.http,
                            c.get_object((cx.target.now)(), meta_key, None, vec![]),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        let ct = super::header(&r.1, "content-type").unwrap_or("");
                        let m = super::header(&r.1, "x-amz-meta-azl1").unwrap_or("");
                        expect(
                            r.0 == 200 && ct.starts_with("text/plain") && m == "v1",
                            format!("{} content-type {ct:?} meta {m:?}", r.0),
                        )?;
                        Ok("text/plain, azl1=v1".into())
                    },
                )
                .await;
            let ledger = load.stop().await;
            suite
                .run_text(
                    "every acknowledged object reads back from b2 with the right bytes",
                    || async {
                        let d = dev::load_dev().map_err(|e| e.to_string())?;
                        let b2 = ctl.block_by_name("b2").await.map_err(|e| e.to_string())?;
                        let creds =
                            dev::dev_creds_on_block(&d, b2.id, &cx.target.bucket, "d_moved")
                                .map_err(|e| e.to_string())?;
                        let c = azlin_proto::s3req::S3Client::new(
                            &b2.endpoint,
                            &cx.target.bucket,
                            &creds,
                        );
                        let writes: Vec<(String, [u8; 32])> = ledger
                            .writes
                            .lock()
                            .map_err(|_| "ledger lock")?
                            .iter()
                            .map(|(k, r)| (k.clone(), r.blake3))
                            .collect();
                        let deleted = ledger.deleted.lock().map_err(|_| "ledger lock")?.clone();
                        let mut missing = Vec::new();
                        let mut wrong = Vec::new();
                        for (k, h) in &writes {
                            if deleted.contains(k) {
                                continue;
                            }
                            let r = send(
                                &cx.target.http,
                                c.get_object((cx.target.now)(), k, None, vec![]),
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                            if r.0 != 200 {
                                missing.push(format!("{k}: {}", r.0));
                            } else if blake3::hash(&r.2).as_bytes() != h {
                                wrong.push(k.clone());
                            }
                        }
                        expect(
                            missing.is_empty() && wrong.is_empty(),
                            format!("missing {missing:?} wrong {wrong:?}"),
                        )?;
                        super::proof::seen(writes.len(), "objects read back from b2", "every one")
                    },
                )
                .await;
            suite
                .run_text(
                    "the old block answers PermanentRedirect for writes to the moved bucket",
                    || async {
                        let r = send(
                            &cx.target.http,
                            cx.target.client.put_object(
                                (cx.target.now)(),
                                "chaos/moved-write",
                                b"x".to_vec(),
                                "",
                                vec![],
                            ),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        expect(r.0 == 301, format!("old block {}", r.0))?;
                        Ok("301".into())
                    },
                )
                .await;
            // AZLINSEC17 F30: the token server names the block of the bucket row, not the one the
            // drive was made on
            suite
                .run_text(
                    "a drive's credential refresh after bucket move names the new block",
                    || async {
                        let url = cx.target.token_url.clone().ok_or("no token server")?;
                        let http = &cx.target.http;
                        let made = json!({"tier": "100GB", "name": "moved drive"});
                        let v: serde_json::Value = http
                            .post(format!("{url}/v1/drives"))
                            .json(&made)
                            .send()
                            .await
                            .map_err(|e| e.to_string())?
                            .json()
                            .await
                            .map_err(|e| e.to_string())?;
                        let d = &v["drive"];
                        let id = d["id"].as_str().ok_or("no drive")?;
                        let bucket = d["location"]["bucket"].as_str().ok_or("no bucket")?;
                        let token = v["drive_token"].as_str().ok_or("no drive token")?;
                        let before = d["location"]["endpoint"].as_str().unwrap_or("");
                        let blocks = ctl.blocks().await.map_err(|e| e.to_string())?;
                        let to = blocks
                            .iter()
                            .find(|b| b.endpoint != before)
                            .ok_or("one block only")?;
                        super::super::fleet::bucket_move(&ctl, bucket, &to.name, false, true)
                            .await
                            .map_err(|e| format!("{bucket} on {before} -> {}: {e:#}", to.name))?;
                        let r: serde_json::Value = http
                            .post(format!("{url}/v1/drives/{id}/credentials"))
                            .bearer_auth(token)
                            .json(&json!({}))
                            .send()
                            .await
                            .map_err(|e| e.to_string())?
                            .json()
                            .await
                            .map_err(|e| e.to_string())?;
                        let after = r["drive"]["location"]["endpoint"].as_str().unwrap_or("");
                        let why = format!("{before} -> {}: the refresh names {after}", to.name);
                        expect(after == to.endpoint, why)?;
                        Ok(format!("{} ({after})", to.name))
                    },
                )
                .await;
        }
        "list-under-churn" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(2))).await;
            let c = cx.target.client.clone();
            let prefix = "chaos/list-churn/";
            suite
                .run_text(
                    "200 keys, then pages of 7 while 60 keys are deleted and 60 added underneath",
                    || async {
                        for i in 0..200 {
                            let r = send(
                                &cx.target.http,
                                c.put_object(
                                    (cx.target.now)(),
                                    &format!("{prefix}k{i:04}"),
                                    vec![1, 2, 3],
                                    "",
                                    vec![],
                                ),
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                            expect(r.0 == 200, format!("put {i}: {}", r.0))?;
                        }
                        let churn = {
                            let http = cx.target.http.clone();
                            let c = c.clone();
                            let now = cx.target.now;
                            // each acknowledged change with when it was answered; a change
                            // refused is the churn's failure (its results were thrown away)
                            tokio::spawn(async move {
                                let mut acked = Vec::new();
                                for i in 0..60 {
                                    let d = send(
                                        &http,
                                        c.delete_object(now(), &format!("{prefix}k{:04}", i * 3)),
                                    )
                                    .await
                                    .map_err(|e| e.to_string())?;
                                    if d.0 != 204 && d.0 != 200 {
                                        return Err(format!("churn delete {i}: {}", d.0));
                                    }
                                    acked.push(std::time::Instant::now());
                                    let p = send(
                                        &http,
                                        c.put_object(
                                            now(),
                                            &format!("{prefix}n{i:04}"),
                                            vec![9],
                                            "",
                                            vec![],
                                        ),
                                    )
                                    .await
                                    .map_err(|e| e.to_string())?;
                                    if p.0 != 200 {
                                        return Err(format!("churn put {i}: {}", p.0));
                                    }
                                    acked.push(std::time::Instant::now());
                                }
                                Ok::<_, String>(acked)
                            })
                        };
                        let listing_began = std::time::Instant::now();
                        let mut pages = 0;
                        let mut token: Option<String> = None;
                        let mut last = String::new();
                        let mut seen = std::collections::HashSet::new();
                        loop {
                            let r = send(
                                &cx.target.http,
                                c.list_v2(
                                    (cx.target.now)(),
                                    prefix,
                                    None,
                                    7,
                                    token.as_deref(),
                                    None,
                                ),
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                            expect(r.0 == 200, format!("list page {pages}: {}", r.0))?;
                            let page =
                                azlin_proto::s3req::parse_list_v2(&String::from_utf8_lossy(&r.2));
                            for e in &page.contents {
                                expect(
                                    e.key > last,
                                    format!("page {pages}: {} after {last}", e.key),
                                )?;
                                expect(seen.insert(e.key.clone()), format!("duplicate {}", e.key))?;
                                last = e.key.clone();
                            }
                            pages += 1;
                            if !page.is_truncated {
                                break;
                            }
                            token = page.next_token;
                            expect(pages < 200, "listing never ends".into())?;
                        }
                        let listing_ended = std::time::Instant::now();
                        let acked = churn.await.map_err(|e| e.to_string())??;
                        // the churn ran underneath the listing: changes acknowledged between
                        // its first and its last page (TESTREVIEW27 churn_overlaps_listing)
                        let during = acked
                            .iter()
                            .filter(|t| **t >= listing_began && **t <= listing_ended)
                            .count();
                        expect(
                            during > 0,
                            format!(
                                "none of the churn's {} changes happened during the listing",
                                acked.len()
                            ),
                        )?;
                        // keys never touched by the churn must all be there
                        let untouched = (0..200)
                            .filter(|i| i % 3 != 0)
                            .map(|i| format!("{prefix}k{i:04}"));
                        let gone: Vec<String> = untouched.filter(|k| !seen.contains(k)).collect();
                        expect(gone.is_empty(), format!("untouched keys missing: {gone:?}"))?;
                        Ok(format!(
                            "{pages} pages, {} keys seen, {during} changes underneath",
                            seen.len()
                        ))
                    },
                )
                .await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 0,
                    m,
                    expect_serving: true,
                    expect_page: false,
                    ..Default::default()
                },
            )
            .await;
        }
        "big-object-kill" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(2))).await;
            // a follower dies under the PUT; the PUT goes to the leader itself, not through the
            // balancer, which could hand its connection to the very node killed
            let pair = match dev.need_leader().await {
                Ok(l) => dev
                    .followers(&l)
                    .first()
                    .and_then(|f| dev.node(f))
                    .cloned()
                    .zip(dev.node(&l).cloned()),
                Err(_) => None,
            };
            let Some((victim, receiver)) = pair else {
                suite.add(
                    "a leader and a follower",
                    std::time::Instant::now(),
                    Err("the environment names none".into()),
                );
                finish(cx, &mut suite, load, Expect::default()).await;
                return suite;
            };
            let c = cx
                .target
                .for_node(&format!("http://127.0.0.1:{}", receiver.s3));
            let revived = std::sync::atomic::AtomicBool::new(false);
            suite
                .run_text(
                    "a 150 MiB PUT with a follower killed 1 s in, then read back whole",
                    || async {
                        let body: Vec<u8> = (0..150u32 * 1024 * 1024)
                            .map(|i| (i.wrapping_mul(2654435761) >> 13) as u8)
                            .collect();
                        let want = blake3::hash(&body);
                        // signed (SHA-256 of 150 MiB) before the clock starts, and sent at
                        // BIG_PUT_RATE: the PUT lasts three seconds however fast the node
                        // writes, so the kill lands inside it
                        let put = c.put_object(
                            (cx.target.now)(),
                            "chaos/big.bin",
                            body.clone(),
                            "application/octet-stream",
                            vec![],
                        );
                        let began = std::time::Instant::now();
                        let killer = {
                            let v = victim.clone();
                            tokio::spawn(async move {
                                tokio::time::sleep(BIG_KILL_AFTER).await;
                                (dh::kill_node(&v, true), std::time::Instant::now())
                            })
                        };
                        let sent = send_paced(&cx.target.http, put, BIG_PUT_RATE).await;
                        let put_end = std::time::Instant::now();
                        // the kill happened, and while the PUT was in flight: a PUT that ended
                        // first tested a plain write
                        let (killed, at) = killer.await.map_err(|e| e.to_string())?;
                        killed?;
                        // a v1 store refuses this PUT once the follower's server is gone, and the
                        // front reads at most 16 MiB of a refused body (s3/linger.rs): the refusal
                        // can reach the client as a reset, status 0 here, a refusal all the same
                        let r = match sent {
                            Ok(r) => r,
                            // only a reset: a timeout or a refused connection is no refusal
                            Err(e) if cx.v1 && super::proof::is_reset(&e) => {
                                (0, Vec::new(), e.to_string().into_bytes())
                            }
                            Err(e) => return Err(e.to_string()),
                        };
                        expect(
                            at < put_end,
                            format!(
                                "the PUT ended before the follower was killed (answered {} after {:?}; the kill came {:?} in)",
                                r.0,
                                put_end - began,
                                at - began
                            ),
                        )?;
                        let get = || async {
                            send(
                                &cx.target.http,
                                c.get_object((cx.target.now)(), "chaos/big.bin", None, vec![]),
                            )
                            .await
                            .map_err(|e| e.to_string())
                        };
                        if cx.v1 && (r.0 == 503 || r.0 == 0) {
                            // the v1 design: one of three servers (its datacenter) down, the
                            // write waits (no ack at 4 of 6) and fails cleanly, no half object;
                            // after the server's return the same PUT completes
                            let g = get().await?;
                            expect(g.0 == 404, format!("a refused PUT left get {}", g.0))?;
                            dh::restart_node(dev, &victim).map_err(|e| format!("{e:#}"))?;
                            revived.store(true, std::sync::atomic::Ordering::Relaxed);
                            if !invariants::wait_healthy(dev, Duration::from_secs(120)).await {
                                return Err(format!("{} not healthy after 120 s", victim.name));
                            }
                            let mut again = 0;
                            for _ in 0..10 {
                                let r = send(
                                    &cx.target.http,
                                    c.put_object(
                                        (cx.target.now)(),
                                        "chaos/big.bin",
                                        body.clone(),
                                        "application/octet-stream",
                                        vec![],
                                    ),
                                )
                                .await
                                .map_err(|e| e.to_string())?;
                                again = r.0;
                                if again == 200 {
                                    break;
                                }
                                tokio::time::sleep(Duration::from_secs(3)).await;
                            }
                            expect(again == 200, format!("put after the return {again}"))?;
                        } else {
                            expect(r.0 == 200, format!("put {}", r.0))?;
                        }
                        let g = get().await?;
                        expect(g.0 == 200, format!("get {}", g.0))?;
                        expect(blake3::hash(&g.2) == want, "bytes differ".into())?;
                        Ok(format!(
                            "{} bytes round trip with {} down",
                            g.2.len(),
                            victim.name
                        ))
                    },
                )
                .await;
            if !revived.load(std::sync::atomic::Ordering::Relaxed) {
                suite
                    .run_text(&format!("restart {}", victim.name), || async {
                        dh::restart_node(dev, &victim)
                            .map(|()| "started".to_string())
                            .map_err(|e| e.to_string())
                    })
                    .await;
            }
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(8))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 1,
                    m,
                    expect_serving: true,
                    expect_page: false,
                    writes_wait: cx.v1,
                    ..Default::default()
                },
            )
            .await;
        }
        "multipart-leader-kill" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(2))).await;
            let c = cx.target.client.clone();
            // the killed leader, restarted after the check whatever it found
            let killed: std::sync::Mutex<Option<super::super::dev::DevNode>> =
                std::sync::Mutex::new(None);
            let revived = std::sync::atomic::AtomicBool::new(false);
            suite
                .run_text(
                    "create, part 1, kill the leader, part 2, complete, read back",
                    || async {
                        let key = "chaos/mp-leader.bin";
                        let r = send(
                            &cx.target.http,
                            c.create_multipart((cx.target.now)(), key, "application/octet-stream"),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        expect(r.0 == 200, format!("create {}", r.0))?;
                        let text = String::from_utf8_lossy(&r.2).to_string();
                        let upload_id = text
                            .split("<UploadId>")
                            .nth(1)
                            .and_then(|s| s.split("</UploadId>").next())
                            .ok_or("no UploadId")?
                            .to_string();
                        let part: Vec<u8> =
                            (0..5 * 1024 * 1024u32).map(|i| (i % 253) as u8).collect();
                        let p1 = send(
                            &cx.target.http,
                            c.upload_part((cx.target.now)(), key, &upload_id, 1, part.clone()),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        expect(p1.0 == 200, format!("part 1 {}", p1.0))?;
                        let e1 = super::header(&p1.1, "etag")
                            .unwrap_or("")
                            .trim_matches('"')
                            .to_string();
                        // the leader goes
                        let leader = leader_node(dev).await.ok_or("no leader")?;
                        dh::kill_node(&leader, true)?;
                        *killed.lock().unwrap_or_else(|p| p.into_inner()) = Some(leader.clone());
                        tokio::time::sleep(Duration::from_secs(4)).await;
                        let send_part2 = || async {
                            send(
                                &cx.target.http,
                                c.upload_part((cx.target.now)(), key, &upload_id, 2, part.clone()),
                            )
                            .await
                        };
                        if cx.v1 {
                            // the v1 design at stage 1': the leader's server is a datacenter, and
                            // a write waits while it is down (no ack at 4 of 6, substitutes only
                            // after 5 minutes): part 2 is refused cleanly; a new leader is elected
                            let mut new_leader = None;
                            for _ in 0..30 {
                                new_leader = dev.leader().await.filter(|l| *l != leader.name);
                                if new_leader.is_some() {
                                    break;
                                }
                                tokio::time::sleep(Duration::from_secs(1)).await;
                            }
                            let new_leader = new_leader.ok_or("no new leader within 30 s")?;
                            let refused = send_part2().await.map_err(|e| e.to_string())?;
                            expect(
                                refused.0 == 503,
                                format!("part 2 with {} down: {}", leader.name, refused.0),
                            )?;
                            dh::restart_node(dev, &leader).map_err(|e| format!("{e:#}"))?;
                            revived.store(true, std::sync::atomic::Ordering::Relaxed);
                            if !invariants::wait_healthy(dev, Duration::from_secs(120)).await {
                                return Err(format!("{} not healthy after 120 s", leader.name));
                            }
                            let _ = new_leader;
                        }
                        let mut p2 = None;
                        for _ in 0..10 {
                            if let Ok(r) = send_part2().await {
                                if r.0 == 200 {
                                    p2 = Some(r);
                                    break;
                                }
                            }
                            tokio::time::sleep(Duration::from_secs(2)).await;
                        }
                        let p2 = p2.ok_or("part 2 never succeeded after the leader change")?;
                        let e2 = super::header(&p2.1, "etag")
                            .unwrap_or("")
                            .trim_matches('"')
                            .to_string();
                        let done = send(
                            &cx.target.http,
                            c.complete_multipart(
                                (cx.target.now)(),
                                key,
                                &upload_id,
                                &[(1, e1), (2, e2)],
                                vec![],
                            ),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        expect(
                            done.0 == 200,
                            format!(
                                "complete {} {}",
                                done.0,
                                String::from_utf8_lossy(&done.2)
                                    .chars()
                                    .take(120)
                                    .collect::<String>()
                            ),
                        )?;
                        let g = send(
                            &cx.target.http,
                            c.get_object((cx.target.now)(), key, None, vec![]),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        expect(
                            g.0 == 200 && g.2.len() == part.len() * 2,
                            format!("get {} {} bytes", g.0, g.2.len()),
                        )?;
                        expect(
                            g.2[..part.len()] == part[..] && g.2[part.len()..] == part[..],
                            "bytes differ".into(),
                        )?;
                        Ok(format!("completed across the loss of {}", leader.name))
                    },
                )
                .await;
            // the leader comes back whatever the check found, so the end sees a whole block
            let gone = killed.lock().unwrap_or_else(|p| p.into_inner()).clone();
            if let Some(leader) = gone {
                if !revived.load(std::sync::atomic::Ordering::Relaxed) {
                    suite
                        .run_text(&format!("restart {}", leader.name), || async {
                            dh::restart_node(dev, &leader)
                                .map(|()| "started".to_string())
                                .map_err(|e| e.to_string())
                        })
                        .await;
                }
            }
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(8))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 1,
                    m,
                    expect_serving: true,
                    expect_page: false,
                    writes_wait: cx.v1,
                    ..Default::default()
                },
            )
            .await;
        }
        "lockdown-under-load" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(2))).await;
            let Some(token_url) = cx.target.token_url.clone() else {
                // TESTREVIEW27 (chaos.rs:3046): a lockdown is the token server's; a target
                // without one tested nothing, which is no pass
                suite
                    .run_text("token server", || async {
                        Err("no token server in this target: the lockdown was not tested".into())
                    })
                    .await;
                finish(
                    cx,
                    &mut suite,
                    load,
                    Expect {
                        nodes_down: 0,
                        m,
                        expect_serving: true,
                        expect_page: false,
                        ..Default::default()
                    },
                )
                .await;
                return suite;
            };
            let http = cx.target.http.clone();
            let post = |path: String, body: serde_json::Value, bearer: Option<String>| {
                let http = http.clone();
                let url = format!("{token_url}{path}");
                async move {
                    let mut r = http.post(&url).json(&body);
                    if let Some(b) = bearer {
                        r = r.bearer_auth(b);
                    }
                    let resp = r.send().await.map_err(|e| e.to_string())?;
                    let st = resp.status().as_u16();
                    let v: serde_json::Value = resp.json().await.unwrap_or(serde_json::Value::Null);
                    Ok::<(u16, serde_json::Value), String>((st, v))
                }
            };
            let creds_of = drive_creds;
            suite
                .run_text("owner signs up, a second device joins, lockdown cuts the second device off, the owner reads on", || async {
                    let (st, d) = post("/v1/drives".into(), json!({"tier": "100GB", "name": "lockdown chaos"}), None).await?;
                    expect(st == 200 || st == 201, format!("signup {st}"))?;
                    let id = d["drive"]["id"].as_str().ok_or("no drive id")?.to_string();
                    let bucket = d["drive"]["location"]["bucket"]
                        .as_str()
                        .or_else(|| d["drive"]["bucket"].as_str())
                        .ok_or("no bucket")?
                        .to_string();
                    let owner_token = d["drive_token"].as_str().ok_or("no drive_token")?.to_string();
                    let owner = creds_of(&d).ok_or("no owner credentials")?;
                    let (st, inv) = post(format!("/v1/drives/{id}/members"), json!({"member": "second device"}), Some(owner_token.clone())).await?;
                    expect(st == 200 || st == 201, format!("add member {st} {inv}"))?;
                    let member_token = inv["drive_token"].as_str().ok_or("no member drive_token")?.to_string();
                    let (st, mc_v) = post(format!("/v1/drives/{id}/credentials"), json!({}), Some(member_token.clone())).await?;
                    expect(st == 200, format!("member credentials {st} {mc_v}"))?;
                    let other = creds_of(&mc_v).ok_or("no member credentials")?;
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    let endpoint = dev.dev.endpoint.clone();
                    let oc = azlin_proto::s3req::S3Client::new(&endpoint, &bucket, &owner);
                    let mc = azlin_proto::s3req::S3Client::new(&endpoint, &bucket, &other);
                    let r = send(&cx.target.http, mc.put_object((cx.target.now)(), "second.txt", b"hi".to_vec(), "", vec![])).await.map_err(|e| e.to_string())?;
                    expect(r.0 == 200, format!("member put before lockdown {}", r.0))?;
                    let r = send(&cx.target.http, oc.put_object((cx.target.now)(), "owner.txt", b"mine".to_vec(), "", vec![])).await.map_err(|e| e.to_string())?;
                    expect(r.0 == 200, format!("owner put {}", r.0))?;
                    let (st, l) = post(format!("/v1/drives/{id}/lockdown"), json!({}), Some(owner_token.clone())).await?;
                    expect(st == 200, format!("lockdown {st} {l}"))?;
                    let owner_after = creds_of(&l).unwrap_or(owner.clone());
                    let oc2 = azlin_proto::s3req::S3Client::new(&endpoint, &bucket, &owner_after);
                    // every node cuts the second device off with the revocation's own code, not
                    // only the one the balancer chose, and not with any 403 (it took any)
                    let started = std::time::Instant::now();
                    let mut late = Vec::new();
                    for url in &cx.target.nodes {
                        let one = azlin_proto::s3req::S3Client::new(url, &bucket, &other);
                        let mut last = String::new();
                        let cut = loop {
                            let r = send(&cx.target.http, one.get_object((cx.target.now)(), "owner.txt", None, vec![])).await;
                            match r {
                                Ok(r) if r.0 == 403 && super::header(&r.1, "x-azlin-error") == Some("credentials_revoked") => break true,
                                Ok(r) => last = format!("{} {:?}", r.0, super::header(&r.1, "x-azlin-error")),
                                Err(e) => last = e.to_string(),
                            }
                            if started.elapsed() > Duration::from_secs(40) {
                                break false;
                            }
                            tokio::time::sleep(Duration::from_secs(1)).await;
                        };
                        if !cut {
                            late.push(format!("{url}: {last}"));
                        }
                    }
                    expect(late.is_empty(), format!("the second device still reads 40 s after the lockdown: {late:?}"))?;
                    // TESTREVIEW27 (chaos.rs:3104): nor does its drive token mint new credentials
                    let (st, again) = post(format!("/v1/drives/{id}/credentials"), json!({}), Some(member_token)).await?;
                    expect(
                        (st == 401 || st == 403) && again["credentials"].is_null(),
                        format!("the second device's refresh after the lockdown: {st} {again}"),
                    )?;
                    let r = send(&cx.target.http, oc2.get_object((cx.target.now)(), "owner.txt", None, vec![])).await.map_err(|e| e.to_string())?;
                    expect(r.0 == 200 && r.2 == b"mine", format!("owner read after lockdown {}", r.0))?;
                    Ok("second device out, owner reading".into())
                })
                .await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 0,
                    m,
                    expect_serving: true,
                    expect_page: false,
                    ..Default::default()
                },
            )
            .await;
        }
        "lb-drain" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
            let n = dev.nodes[2].clone();
            suite
                .run_text(
                    &format!(
                        "drain {}: 503 maintenance with alternative endpoints",
                        n.name
                    ),
                    || async {
                        dh::admin_post(&n, "/admin/drain", json!({})).await?;
                        let c = cx.target.for_node(&format!("http://127.0.0.1:{}", n.s3));
                        let r = send(
                            &cx.target.http,
                            c.put_object(
                                (cx.target.now)(),
                                "chaos/drain.txt",
                                b"x".to_vec(),
                                "",
                                vec![],
                            ),
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                        expect(r.0 == 503, format!("status {}", r.0))?;
                        expect(
                            super::header(&r.1, "x-azlin-error") == Some("maintenance"),
                            format!("{:?}", super::header(&r.1, "x-azlin-error")),
                        )?;
                        expect(
                            super::header(&r.1, "x-azlin-alt-endpoints").is_some(),
                            "no alt endpoints".into(),
                        )?;
                        Ok(format!(
                            "alt {}",
                            super::header(&r.1, "x-azlin-alt-endpoints").unwrap_or("")
                        ))
                    },
                )
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(6))).await;
            suite
                .run_text("the balancer removed it", || async {
                    let v: serde_json::Value = cx
                        .target
                        .http
                        .get(format!(
                            "http://127.0.0.1:{}/status",
                            dev::port(dev::LB_ADMIN_PORT)
                        ))
                        .send()
                        .await
                        .map_err(|e| e.to_string())?
                        .json()
                        .await
                        .map_err(|e| e.to_string())?;
                    let healthy = v["healthy"].as_array().map(|a| a.len()).unwrap_or(0);
                    expect(healthy == dev.nodes.len() - 1, format!("healthy {healthy}"))?;
                    Ok(format!("{healthy} healthy"))
                })
                .await;
            suite
                .run_text(&format!("undrain {}", n.name), || async {
                    dh::admin_post(&n, "/admin/undrain", json!({})).await
                })
                .await;
            tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(4))).await;
            finish(
                cx,
                &mut suite,
                load,
                Expect {
                    nodes_down: 1,
                    m,
                    ..Default::default()
                },
            )
            .await;
        }
        "delete-cooloff" => {
            delete_cooloff(cx, &mut suite).await;
        }
        "no-dns" => {
            no_dns(cx, &mut suite).await;
        }
        "dns-outage" => {
            dns_outage(cx, &mut suite).await;
        }
        "compaction" => {
            compaction(cx, &mut suite).await;
        }
        "datacenter-loss" => datacenter_loss(cx, &mut suite).await,
        "tls-renewal" => super::chaos_tls::renewal(cx, &mut suite).await,
        "tls-ca-down" => super::chaos_tls::ca_down(cx, &mut suite).await,
        "tls-bad-challenge" => super::chaos_tls::bad_challenge(cx, &mut suite).await,
        "tls-bad-csr" => super::chaos_tls::bad_csr(cx, &mut suite).await,
        "tls-pin-mismatch" => super::chaos_tls::pin_mismatch(cx, &mut suite).await,
        "burnin-gate" => burnin_gate(cx, &mut suite, m).await,
        "release-rollback" => super::chaos_ops::release_rollback(cx, &mut suite).await,
        "bad-config" => super::chaos_ops::bad_config(cx, &mut suite).await,
        other => {
            suite
                .run_text("known scenario", || async {
                    Err(format!("unknown scenario {other}"))
                })
                .await;
        }
    }
    suite
}

/// D48: a delete sets a flag; a restore within the window brings the object back; a retention tick with
/// the default windows purges nothing; only once the clock (knob) passes flag + purge windows is it gone.
async fn delete_cooloff(cx: &Ctx, suite: &mut Suite) {
    let Some(token_url) = cx.target.token_url.clone() else {
        suite
            .run_text("token server", || async {
                Err("no token server in this environment".to_string())
            })
            .await;
        return;
    };
    let http = cx.target.http.clone();
    let post = |path: String, body: serde_json::Value, tok: Option<String>| {
        let http = http.clone();
        let token_url = token_url.clone();
        async move {
            let mut r = http.post(format!("{token_url}{path}")).json(&body);
            if let Some(t) = tok {
                r = r.bearer_auth(t);
            }
            let r = r.send().await.map_err(|e| e.to_string())?;
            let st = r.status().as_u16();
            let v: serde_json::Value = r.json().await.unwrap_or(serde_json::Value::Null);
            Ok::<_, String>((st, v))
        }
    };
    let getj = |path: String, tok: String| {
        let http = http.clone();
        let token_url = token_url.clone();
        async move {
            let r = http
                .get(format!("{token_url}{path}"))
                .bearer_auth(tok)
                .send()
                .await
                .map_err(|e| e.to_string())?;
            let v: serde_json::Value = r.json().await.unwrap_or(serde_json::Value::Null);
            Ok::<_, String>(v)
        }
    };
    let restore = |id: String, tok: String, as_of: i64| async move {
        let (st, rr) = post(
            format!("/v1/drives/{id}/restore"),
            json!({"prefix": "", "as_of": as_of}),
            Some(tok.clone()),
        )
        .await?;
        expect(st == 202, format!("restore {st} {rr}"))?;
        let rid = rr["request_id"].as_str().unwrap_or("").to_string();
        for _ in 0..60 {
            let g = getj(format!("/v1/drives/{id}/restore/{rid}"), tok.clone()).await?;
            match g["status"].as_str().unwrap_or("") {
                "done" => return Ok(g["objects"].as_u64().unwrap_or(0)),
                "failed" => return Err(format!("restore failed: {g}")),
                _ => tokio::time::sleep(Duration::from_millis(500)).await,
            }
        }
        Err("restore did not finish".into())
    };
    let (st, v) = match post("/v1/drives".into(), json!({"tier": "100GB"}), None).await {
        Ok(x) => x,
        Err(e) => {
            suite.run_text("signup", || async { Err(e) }).await;
            return;
        }
    };
    // a new drive is 201 Created; its bucket is in its location (the drive wire, CONTRACT)
    let (bucket, creds) = match (drive_bucket(&v), drive_creds(&v)) {
        (Some(b), Some(c)) if st == 200 || st == 201 => (b, c),
        _ => {
            suite
                .run_text("signup", || async { Err(format!("signup {st} {v}")) })
                .await;
            return;
        }
    };
    let id = v["drive"]["id"].as_str().unwrap_or("").to_string();
    let tok = v["drive_token"].as_str().unwrap_or("").to_string();
    // the chaos load runs beside the drive's steps until the clock jump, which no client signing
    // on the real clock outlives; the invariants then read what it wrote (CHAOSBLOCK28: they read
    // an empty ledger)
    let load = cx.load("delete-cooloff");
    let c = azlin_proto::s3req::S3Client::new(&cx.target.endpoint, &bucket, &creds);
    let now = cx.target.now;
    let body = b"keep me for 14 days".to_vec();
    let mut as_of = 0;
    suite
        .run_text(
            "put, delete: hidden at once (404) on every node",
            || async {
                let r = send(
                    &http,
                    c.put_object(now(), "cooloff.bin", body.clone(), "", vec![]),
                )
                .await
                .map_err(|e| e.to_string())?;
                expect(r.0 == 200, format!("put {}", r.0))?;
                tokio::time::sleep(Duration::from_millis(1100)).await;
                as_of = now();
                tokio::time::sleep(Duration::from_millis(1100)).await;
                let r = send(&http, c.delete_object(now(), "cooloff.bin"))
                    .await
                    .map_err(|e| e.to_string())?;
                expect(r.0 == 204, format!("delete {}", r.0))?;
                // each node asked for the drive's own bucket (the target's client per node
                // asked the chaos bucket, where the key never was: a 404 over nothing)
                for n in &cx.target.nodes {
                    let r = send(
                        &http,
                        azlin_proto::s3req::S3Client::new(n, &bucket, &creds)
                            .head_object(now(), "cooloff.bin"),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                    expect(r.0 == 404, format!("{n}: head after delete {}", r.0))?;
                }
                Ok(format!("as_of {as_of}"))
            },
        )
        .await;
    suite
        .run_text(
            "a retention tick with the real windows purges nothing",
            || async {
                let mut ticked = None;
                for n in &cx.dev.nodes {
                    if let Ok(out) = dh::admin_post(n, "/admin/retention", json!({})).await {
                        ticked = Some(out);
                        break;
                    }
                }
                let out = ticked.ok_or("no node accepted the retention tick")?;
                expect(
                    !out.contains("Purged { objects: 1") && !out.contains("objects: 1,"),
                    format!("purged too early: {out}"),
                )?;
                Ok(out.trim().to_string())
            },
        )
        .await;
    suite
        .run_text(
            "restore as of before the delete brings the object back",
            || async {
                let n = restore(id.clone(), tok.clone(), as_of).await?;
                let r = send(&http, c.get_object(now(), "cooloff.bin", None, vec![]))
                    .await
                    .map_err(|e| e.to_string())?;
                expect(
                    r.0 == 200 && r.2 == body,
                    format!("get after restore {}", r.0),
                )?;
                let r = send(&http, c.delete_object(now(), "cooloff.bin"))
                    .await
                    .map_err(|e| e.to_string())?;
                expect(r.0 == 204, format!("delete again {}", r.0))?;
                Ok(format!("{n} objects restored, deleted again"))
            },
        )
        .await;
    let ledger = load.stop().await;
    suite
        .run_text(
            "no API purges early: only the clock past flag + purge windows does",
            || async {
                // the window is the bucket's retention (14 days min) + the 72 h flag; jump 16 days ahead on every node
                let jump = 16 * 86_400;
                for n in &cx.dev.nodes {
                    dh::set_fault(n, json!({"clock_offset": jump})).await?;
                }
                // a purge begins when the leader has heard from most of the nodes that their clocks went on too
                let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
                let out = 'purged: loop {
                    let mut refused = Vec::new();
                    for n in &cx.dev.nodes {
                        match dh::admin_post(n, "/admin/retention", json!({})).await {
                            Ok(o) => break 'purged o,
                            Err(why) => refused.push(format!("{}: {why}", n.name)),
                        }
                    }
                    if tokio::time::Instant::now() >= deadline {
                        let refused = refused.join("; ");
                        return Err(format!("no node accepted the retention tick: {refused}"));
                    }
                    tokio::time::sleep(Duration::from_millis(500)).await;
                };
                // back on time, where the drive's credentials (12 h) and signatures are good:
                // what the tick purged stays purged, the restore must find nothing to bring back
                // (16 days ahead the GET read the expired credentials' 403, never the purge)
                dh::clear_faults(&cx.dev).await?;
                tokio::time::sleep(Duration::from_millis(500)).await;
                let n = restore(id.clone(), tok.clone(), as_of).await?;
                let r = send(&http, c.get_object(now(), "cooloff.bin", None, vec![]))
                    .await
                    .map_err(|e| e.to_string())?;
                expect(
                    n == 0 && r.0 == 404,
                    format!("restored {n}, get {} after purge; tick {}", r.0, out.trim()),
                )?;
                Ok(format!("purged by time: {}", out.trim()))
            },
        )
        .await;
    suite
        .run_text("the test faults are cleared", || dh::clear_faults(&cx.dev))
        .await;
    suite
        .run_text("heal: every node healthy again", || async {
            let ok = invariants::wait_healthy(&cx.dev, Duration::from_secs(120)).await;
            expect(ok, "a node did not come back".into())?;
            Ok("all healthy".into())
        })
        .await;
    invariants::check_all(
        &cx.target,
        &cx.dev,
        &ledger,
        &Expect {
            nodes_down: 0,
            m: cx.dev.m as usize,
            ..Default::default()
        },
        &cx.res,
        suite,
    )
    .await;
}

use super::super::dev;

/// The nemesis: a seeded schedule of scenarios from the catalogue for `minutes`.
pub fn schedule(seed: u64, minutes: u64, with_proxy: bool) -> Vec<&'static str> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let pool: Vec<&Scenario> = CATALOGUE
        .iter()
        .filter(|s| with_proxy || !s.needs_proxy)
        .collect();
    let mut out = Vec::new();
    let mut budget = minutes as i64 * 60;
    while budget > 0 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let s = pool[(x % pool.len() as u64) as usize];
        out.push(s.name);
        budget -= 45;
    }
    out
}

pub fn quick_list(with_proxy: bool) -> Vec<&'static str> {
    CATALOGUE
        .iter()
        .filter(|s| s.quick && (with_proxy || !s.needs_proxy))
        .map(|s| s.name)
        .collect()
}

/// The token-master generation of a temporary key ID (`u32::MAX` for anything else).
fn gen_of(akid: &str) -> u32 {
    azlin_proto::creds::parse_access_key_id(akid)
        .map(|(_, word, _)| azlin_proto::creds::word_gen(word))
        .unwrap_or(u32::MAX)
}

/// A put of a small object with `client`: the HTTP status.
async fn put_with(cx: &Ctx, client: &S3Client, key: &str) -> Result<u16, String> {
    let req = client.put_object((cx.target.now)(), key, b"gen".to_vec(), "", vec![]);
    let reply = send(&cx.target.http, req)
        .await
        .map_err(|e| e.to_string())?;
    Ok(reply.0)
}

/// §4.9 "Generations": `secrets rotate token-master` under load takes effect at once on every node,
/// credentials of both generations work for the overlap (the dev nodes' `[dev]
/// generation_overlap_secs`), then only the new generation's.
async fn master_rotation(cx: &Ctx, suite: &mut Suite) {
    let dev = &cx.dev;
    let m = dev.m as usize;
    let load = cx.load("master-rotation");
    tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
    let old = cx.target.client.clone();
    let before = gen_of(&old.access_key_id);
    let cfg = match super::super::config::CtlConfig::load() {
        Ok(c) => c,
        Err(e) => {
            suite.add(
                "azctl's configuration",
                std::time::Instant::now(),
                Err(e.to_string()),
            );
            finish(cx, suite, load, Expect::default()).await;
            return;
        }
    };
    // a token-server write that began before the activation and lands 2 s after it, signed by the
    // old generation (a pool refill, an approval): it must be signed again before that generation
    // retires, or no node serves the bucket after the overlap
    let ctl = dev.ctl();
    let old_master = ctl.token_master().map_err(|e| e.to_string());
    let late_bucket = format!("d-late{}", azlin_proto::random_id("").to_ascii_lowercase());
    let late_write = async {
        let master = old_master.as_ref().map_err(|e| e.clone())?;
        let block = ctl
            .block_by_name(&dev.block)
            .await
            .map_err(|e| e.to_string())?;
        for _ in 0..600 {
            let gens = ctl.generations().await.map_err(|e| e.to_string())?;
            if gens.iter().any(|g| g.gen > master.gen) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
        let row = azlin_proto::control::Bucket {
            name: late_bucket.clone(),
            block_id: block.id,
            quota_bytes: azlin_proto::units::ByteSize::gb(1),
            read_only: false,
            canary: false,
            created_at: azlin_proto::time::day_start(azinit::util::now()),
            deleted_at: None,
            retention_days: azlin_proto::units::Days::new(14),
            lockdown_until: None,
            ban_until: None,
            read_only_reason: azlin_proto::control::ReadOnlyWhy::Unpaid,
        };
        let insert = azlin_proto::rowsig::bucket_insert(master, &row);
        ctl.client
            .execute_many(&[insert])
            .await
            .map_err(|e| e.to_string())?;
        Ok::<_, String>(())
    };
    let rotation = super::super::secrets::rotate(&cfg, dev::DEV_ENV, "token-master", true, false);
    let (rotated, late) = tokio::join!(rotation, late_write);
    let rotated = rotated.map_err(|e| format!("{e:#}"));
    suite
        .run_text(
            "`secrets rotate token-master`: the next generation is active",
            || async {
                let a = rotated.as_ref().map_err(|e| e.clone())?;
                let to = a.result["generation"].as_u64().unwrap_or(0) as u32;
                let why = format!("{before} -> {to}: {}", a.summary);
                expect(a.done && to == before + 1, why)?;
                Ok(format!("generation {before} -> {to}"))
            },
        )
        .await;
    let activated = rotated
        .as_ref()
        .ok()
        .and_then(|a| a.result["activated_at"].as_i64())
        .unwrap_or_else(azinit::util::now);
    let fresh = dev::dev_creds_for(&dev.dev, &cx.target.bucket, "d_rotated_master")
        .map(|c| S3Client::new(&dev.dev.endpoint, &cx.target.bucket, &c))
        .map_err(|e| e.to_string());
    suite
        .run_text(
            "credentials of the new generation work on every node at once",
            || async {
                let new = fresh.as_ref().map_err(|e| e.clone())?;
                let g = gen_of(&new.access_key_id);
                expect(g == before + 1, format!("minted in generation {g}"))?;
                for url in &cx.target.nodes {
                    let mut direct = new.clone();
                    direct.endpoint = url.clone();
                    let st = put_with(cx, &direct, "chaos/master-new.txt").await?;
                    expect(st == 200, format!("{url}: put {st}"))?;
                }
                Ok(format!("{} nodes", cx.target.nodes.len()))
            },
        )
        .await;
    suite
        .run_text(
            "credentials of the old generation still work in the overlap",
            || async {
                let st = put_with(cx, &old, "chaos/master-old.txt").await?;
                expect(st == 200, format!("put {st}"))?;
                Ok(format!("generation {before} accepted"))
            },
        )
        .await;
    suite
        .run_text("the token server mints the new generation", || async {
            let url = cx.target.token_url.clone().ok_or("no token server")?;
            let body = json!({"tier": "100GB", "name": "master rotation"});
            let r = cx.target.http.post(format!("{url}/v1/drives")).json(&body);
            let v: serde_json::Value = r
                .send()
                .await
                .map_err(|e| e.to_string())?
                .json()
                .await
                .map_err(|e| e.to_string())?;
            let akid = v["credentials"]["access_key_id"].as_str().unwrap_or("");
            let g = gen_of(akid);
            let why = format!("signup credentials in generation {g}: {v}");
            expect(g == before + 1, why)?;
            Ok(format!("generation {g}"))
        })
        .await;
    // the invariants with credentials of the new generation (the load's are the old one's)
    let mut target = cx.target.clone();
    if let Ok(c) = &fresh {
        target.client = c.clone();
    }
    let cx2 = Ctx {
        dev: cx.dev.clone(),
        target,
        res: cx.res.clone(),
        quick: cx.quick,
        proxy: None,
        v1: cx.v1,
    };
    finish(
        &cx2,
        suite,
        load,
        Expect {
            nodes_down: 0,
            m,
            expect_serving: true,
            expect_page: false,
            ..Default::default()
        },
    )
    .await;
    let overlap = match dev.nodes.first() {
        Some(n1) => dh::node_status(n1)
            .await
            .map(|s| s.master_trust.overlap_secs.to_i64()),
        None => Err("no node".to_string()),
    };
    let title = format!("after the overlap ({overlap:?} s) only the new generation works");
    suite
        .run_text(&title, || async {
            let overlap = overlap.clone()?;
            let why = format!("overlap {overlap} s: needs `dev up` by this azctl");
            expect((0..=300).contains(&overlap), why)?;
            let end = activated + overlap + 3;
            let wait = (end - azinit::util::now()).max(0) as u64;
            tokio::time::sleep(Duration::from_secs(wait)).await;
            // every node refuses the retired generation, not only the one the balancer chose
            // (one node still trusting it passed)
            let mut taken = Vec::new();
            for url in &cx.target.nodes {
                let mut on = old.clone();
                on.endpoint = url.clone();
                let st = put_with(cx, &on, "chaos/master-old-late.txt").await?;
                if !(400..500).contains(&st) {
                    taken.push(format!("{url}: {st}"));
                }
            }
            expect(
                taken.is_empty() && !cx.target.nodes.is_empty(),
                format!("old generation taken by {taken:?}"),
            )?;
            let new = fresh.as_ref().map_err(|e| e.clone())?;
            let st = put_with(cx, new, "chaos/master-new-late.txt").await?;
            expect(st == 200, format!("new generation: put {st}"))?;
            let after = before + 1;
            Ok(format!(
                "generation {before} refused by all {} nodes, {after} accepted",
                cx.target.nodes.len()
            ))
        })
        .await;
    suite
        .run_text(
            "a bucket row written with the old generation just after the activation is served after the overlap",
            || async {
                late.clone()?;
                let creds = dev::dev_creds_for(&dev.dev, &late_bucket, "d_late")
                    .map_err(|e| e.to_string())?;
                let c = S3Client::new(&dev.dev.endpoint, &late_bucket, &creds);
                let st = put_with(cx, &c, "chaos/late-row.txt").await?;
                expect(st == 200, format!("{late_bucket}: put {st}"))?;
                Ok(late_bucket.clone())
            },
        )
        .await;
}

/// The ops view of the dev environment (`azctl status` etc. against the same Turso).
pub(super) fn ops_for_dev() -> anyhow::Result<super::super::ops::Ops> {
    let cfg = super::super::config::CtlConfig::load()?;
    super::super::ops::Ops::new(cfg, dev::DEV_ENV.to_string())
}

/// §7.8 compaction: the leader folds and archives the raw events, and the archive reads back.
/// The burn-in gate on running nodes under load: every node reports its data disks' life, and a
/// burn-in (which overwrites a disk's free space) starts neither without the wipe confirmed by
/// the disk's serial or tag nor on a disk that holds data.
async fn burnin_gate(cx: &Ctx, suite: &mut Suite, m: usize) {
    let load = cx.load("burnin-gate");
    tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(5))).await;
    let Some(n) = cx.dev.nodes.first().cloned() else {
        suite
            .run_text("a node to ask", || async { Err("no node".to_string()) })
            .await;
        return;
    };
    // the lifecycle loop's first look comes 15 s after start, then every minute in process mode
    let mut row = Err("no answer".to_string());
    for _ in 0..30 {
        match dh::admin_doc::<azlin_proto::admin_doc::DiskLifeDoc>(&n, "/admin/disks/life").await {
            Ok(life) => match life.disks.into_iter().next() {
                Some(r) => {
                    row = Ok(r);
                    break;
                }
                None => row = Err("no disk rows yet".into()),
            },
            Err(e) => row = Err(e),
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    let (label, tag) = match &row {
        Ok(r) => (r.label.clone(), r.tag.clone()),
        Err(_) => (String::new(), String::new()),
    };
    suite
        .run_text(&format!("{} reports its disks' life", n.name), || async {
            let r = row.clone()?;
            Ok(format!("{}: {}", r.label, r.lifecycle.as_str()))
        })
        .await;
    suite
        .run_text(
            "a burn-in without the wipe confirmed is refused",
            || async {
                match dh::admin_post(&n, "/admin/disks/burnin", json!({ "disk": label })).await {
                    Err(e) if e.contains("409") && e.contains("confirm the wipe") => {
                        Ok("409".into())
                    }
                    other => Err(format!("{other:?}")),
                }
            },
        )
        .await;
    suite
        .run_text(
            "a burn-in of a disk that holds data is refused, confirmed or not",
            || async {
                let body = json!({ "disk": label, "confirm": tag, "wipe": true });
                match dh::admin_post(&n, "/admin/disks/burnin", body).await {
                    // refused for its data, or because the dev map has it in already
                    Err(e)
                        if e.contains("409")
                            && (e.contains("live data") || e.contains("the map has the disk")) =>
                    {
                        Ok("409".into())
                    }
                    Ok(started) => {
                        // it must not run on a disk of the load: stop it at once
                        let stop = json!({ "disk": label });
                        let aborted = dh::admin_post(&n, "/admin/disks/burnin-abort", stop).await;
                        Err(format!(
                            "a burn-in started on a disk in use: {started} (abort: {aborted:?})"
                        ))
                    }
                    Err(e) => Err(e),
                }
            },
        )
        .await;
    finish(
        cx,
        suite,
        load,
        Expect {
            nodes_down: 0,
            m,
            ..Default::default()
        },
    )
    .await;
}

async fn compaction(cx: &Ctx, suite: &mut Suite) {
    let dev = &cx.dev;
    let ops = ops_for_dev();
    // a few events first: warnings from a disk fault under a short load
    let load = cx.load("compaction");
    suite
        .run_text("a disk fault makes warnings to fold", || async {
            let n = dev.nodes.first().ok_or("no node")?;
            dh::set_fault(
                n,
                json!({"disk": "azlin-data1", "fault": {"fail_writes": true}}),
            )
            .await?;
            let labels = vec!["azlin-data1".to_string()];
            super::proof::disk_faults_fired(n, &labels, Duration::from_secs(60)).await
        })
        .await;
    tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(5))).await;
    suite
        .run_text("the test faults are cleared", || dh::clear_faults(dev))
        .await;
    let ledger = load.stop().await;
    tokio::time::sleep(Duration::from_secs(12)).await; // one heartbeat carries the events
    suite
        .run_text(
            "the leader compacts everything (raw window 0) into rollups and an archive",
            || async {
                let mut out = None;
                for n in &dev.nodes {
                    if let Ok(o) = dh::admin_post(n, "/admin/compact", json!({"raw_secs": 0})).await
                    {
                        out = Some(o);
                        break;
                    }
                }
                let out = out.ok_or("no node accepted the compaction")?;
                let v: azlin_proto::admin_doc::CompactionOutcome =
                    serde_json::from_str(&out).map_err(|e| format!("{e}: {out}"))?;
                expect(v.events_folded > 0, format!("nothing folded: {out}"))?;
                expect(!v.archives.is_empty(), format!("no archive written: {out}"))?;
                expect(v.skipped.is_empty(), format!("skipped: {out}"))?;
                Ok(format!(
                    "{} folded, {} archived, {} deleted",
                    v.events_folded, v.events_archived, v.deleted_rows
                ))
            },
        )
        .await;
    suite
        .run_text(
            "event_rollups and event_archives hold the day; raw rows are gone",
            || async {
                let ctl = dev.ctl();
                let r = ctl
                    .rows("select count(*) as n from event_rollups", vec![])
                    .await
                    .map_err(|e| e.to_string())?;
                let a = ctl
                    .rows(
                        "select count(*) as n, sum(events) as e from event_archives",
                        vec![],
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                let n: i64 = r
                    .first()
                    .and_then(|x| x.get("n"))
                    .and_then(|x| x.parse().ok())
                    .unwrap_or(0);
                let an: i64 = a
                    .first()
                    .and_then(|x| x.get("n"))
                    .and_then(|x| x.parse().ok())
                    .unwrap_or(0);
                expect(n > 0 && an > 0, format!("rollups {n}, archives {an}"))?;
                Ok(format!(
                    "{n} rollup rows, {an} archives ({} events)",
                    a.first()
                        .and_then(|x| x.get("e"))
                        .cloned()
                        .unwrap_or_else(|| "?".into())
                ))
            },
        )
        .await;
    suite
        .run_text(
            "`azctl logs --since 30d --raw` reads the archive back through S3",
            || async {
                let ops = ops.as_ref().map_err(|e| e.to_string())?;
                // the archive is fetched with ctl-minted credentials for the ops bucket
                let doc = ops
                    .logs_doc(None, None, "30d", true)
                    .await
                    .map_err(|e| e.to_string())?;
                let archived = doc.events.iter().filter(|e| e.source == "archive").count();
                Ok(format!("archive decoded ({archived} archived events)"))
            },
        )
        .await;
    invariants::check_all(
        &cx.target,
        &cx.dev,
        &ledger,
        &Expect {
            nodes_down: 0,
            m: cx.dev.m as usize,
            expect_page: false,
            expect_serving: true,
            allow_integrity: false,
            allowed_errors: vec!["put-503".into(), "SlowDown".into()],
            heal_to: 6,
            writes_wait: false,
            fault_window: None,
        },
        &cx.res,
        suite,
    )
    .await;
}

/// §7.11 without DNS: the block hostname does not resolve (layer 1 gone); the credential refresh's node
/// list carries URLs and IPs (layer 3), and every node answers a request addressed by IP (layer 4).
async fn no_dns(cx: &Ctx, suite: &mut Suite) {
    let dev = &cx.dev;
    // the load runs through the balancer while the layers are tried: the invariants read what it
    // wrote (CHAOSBLOCK28: they read an empty ledger, "the load ran no operation")
    let load = cx.load("no-dns");
    tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
    let unresolvable = "http://b1.azlin-dns-test.invalid:9000";
    let c_bad = cx.target.for_node(unresolvable);
    suite
        .run_text(
            "the block name is unresolvable: the endpoint fails with a connection error",
            || async {
                match send(
                    &cx.target.http,
                    c_bad.head_object((cx.target.now)(), "chaos/none"),
                )
                .await
                {
                    Ok(r) => Err(format!("unexpected answer {}", r.0)),
                    Err(e) => Ok(format!(
                        "connection error: {}",
                        super::truncate(&e.to_string(), 60)
                    )),
                }
            },
        )
        .await;
    let token_url = cx.target.token_url.clone();
    let mut node_urls: Vec<(String, String)> = Vec::new();
    suite
        .run_text(
            "the credential refresh lists every node with URL and IPv4 (layer 3)",
            || async {
                let token_url = token_url.ok_or("no token server")?;
                let r = cx
                    .target
                    .http
                    .post(format!("{token_url}/v1/drives"))
                    .json(&json!({"tier": "100GB"}))
                    .send()
                    .await
                    .map_err(|e| e.to_string())?;
                let v: serde_json::Value = r.json().await.map_err(|e| e.to_string())?;
                let nodes = v["nodes"]
                    .as_array()
                    .cloned()
                    .ok_or_else(|| format!("no node list in {v}"))?;
                expect(
                    nodes.len() == dev.nodes.len(),
                    format!("{} nodes listed, {} expected", nodes.len(), dev.nodes.len()),
                )?;
                for n in &nodes {
                    let url = n["url"].as_str().unwrap_or("").to_string();
                    let ip = n["ipv4"].as_str().unwrap_or("").to_string();
                    expect(
                        !url.is_empty() && !ip.is_empty(),
                        format!("node without url/ip: {n}"),
                    )?;
                    node_urls.push((url, ip));
                }
                let failover = v["failover"].as_array().map(|a| a.len()).unwrap_or(0);
                expect(
                    failover == dev.nodes.len(),
                    format!("failover list has {failover} entries"),
                )?;
                Ok(format!("{} nodes with IPs", node_urls.len()))
            },
        )
        .await;
    suite
        .run_text(
            "every node serves a signed request addressed by IP (layer 4)",
            || async {
                let key = "chaos/no-dns.txt";
                let r = send(
                    &cx.target.http,
                    cx.target.client.put_object(
                        (cx.target.now)(),
                        key,
                        b"via ip".to_vec(),
                        "",
                        vec![],
                    ),
                )
                .await
                .map_err(|e| e.to_string())?;
                expect(r.0 == 200, format!("put through the balancer: {}", r.0))?;
                let mut served = 0;
                for (url, ip) in &node_urls {
                    let port = url.rsplit(':').next().unwrap_or("9000");
                    let c = cx.target.for_node(&format!("http://{ip}:{port}"));
                    let r = send(
                        &cx.target.http,
                        c.get_object((cx.target.now)(), key, None, vec![]),
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                    expect(
                        r.0 == 200 && r.2 == b"via ip",
                        format!("{ip}:{port}: {}", r.0),
                    )?;
                    served += 1;
                }
                Ok(format!("{served} nodes answered by IP"))
            },
        )
        .await;
    tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
    finish(
        cx,
        suite,
        load,
        Expect {
            nodes_down: 0,
            m: cx.dev.m as usize,
            ..Default::default()
        },
    )
    .await;
}

/// The name the victim's control URL carries in `dns-outage`: only the fake DNS server knows it.
const OUTAGE_NAME: &str = "turso.dns-outage.test";

/// Waits up to `secs` for a control poll after `after` (unix seconds) on `n`; its resolver's
/// status then. A node that does not answer is waited for, never read as a poll at 0.
async fn polled_after(
    n: &super::super::dev::DevNode,
    after: i64,
    secs: u64,
) -> Result<azlin_proto::admin_doc::DnsStatus, String> {
    let mut last = String::from("no answer");
    for _ in 0..secs {
        tokio::time::sleep(Duration::from_secs(1)).await;
        match dh::node_status(n).await {
            Ok(st) if st.control_fetched_at.get() > after => return Ok(st.dns),
            Ok(st) => {
                last = format!(
                    "last poll {}; dns {:?}",
                    st.control_fetched_at.get(),
                    st.dns
                )
            }
            Err(e) => last = e,
        }
    }
    Err(format!("no poll after {after} within {secs} s ({last})"))
}

/// D36, the DNS fallbacks (AZINITREVIEW gap 1) in process mode: one node reaches Turso by a name only the
/// fake DNS server knows. Its primary resolver is a black hole: the fallback answers. Then every
/// resolver goes silent and sqld restarts (the pooled connection dies, the next one needs the
/// name): the last good answer serves. Then the node restarts while every resolver is silent: the
/// answer from `dns-cache.json` finds Turso. The node.toml is restored at the end.
async fn dns_outage(cx: &Ctx, suite: &mut Suite) {
    let dev = &cx.dev;
    if dev.dev.mode == "vms" {
        suite.skip_for(
            "skipped in VM mode",
            Unrun::VmMode,
            "skipped in VM mode (the guest cannot reach the host's fake DNS server)",
        );
        return;
    }
    // a block's second node, so the others serve while it restarts; a server of the v1 store's
    // stage 0 is its whole cluster and is the one whose resolvers fail (store-dns-outage)
    let Some(victim) = dev.nodes.get(1).or(dev.nodes.first()).cloned() else {
        suite
            .run_text("a node", || async { Err("no node".into()) })
            .await;
        return;
    };
    let alone = dev.nodes.len() == 1;
    let toml_path = std::path::Path::new(&victim.dir).join("node.toml");
    let original = match std::fs::read_to_string(&toml_path) {
        Ok(t) => t,
        Err(e) => {
            let e = format!("{}: {e}", toml_path.display());
            suite
                .run_text("read the node.toml", || async move { Err(e) })
                .await;
            return;
        }
    };
    let dns = match super::fake_dns::FakeDns::start(vec![(
        OUTAGE_NAME.to_string(),
        std::net::Ipv4Addr::LOCALHOST,
    )])
    .await
    {
        Ok(d) => d,
        Err(e) => {
            let e = e.to_string();
            suite
                .run_text("start the fake DNS server", || async move { Err(e) })
                .await;
            return;
        }
    };
    let hole = match super::fake_dns::BlackHole::bind() {
        Ok(h) => h,
        Err(e) => {
            let e = e.to_string();
            suite
                .run_text("bind the black hole", || async move { Err(e) })
                .await;
            return;
        }
    };
    let load = cx.load("dns-outage");
    tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
    suite
        .run_text(
            &format!(
                "{}'s primary resolver is a black hole: it comes up and polls Turso through the fallback",
                victim.name
            ),
            || async {
                let mut toml = azlin_proto::node_toml::NodeToml::parse(&original)
                    .map_err(|e| e.to_string())?;
                let url = toml.control_url.clone().ok_or("no control_url in node.toml")?;
                toml.control_url = Some(url.replace("127.0.0.1", OUTAGE_NAME));
                toml.dns = vec![hole.addr.to_string()];
                toml.dns_fallback = vec![format!("udp://{}", dns.addr)];
                toml.dev.dns_min_ttl_secs = Some(azlin_proto::units::Secs::new(1));
                super::super::config::write_node_toml(std::path::Path::new(&toml_path), &toml)
                .map_err(|e| e.to_string())?;
                dh::kill_node(&victim, true)?;
                tokio::time::sleep(Duration::from_secs(1)).await;
                let t0 = azinit::util::now();
                dh::restart_node(dev, &victim).map_err(|e| e.to_string())?;
                let st = polled_after(&victim, t0, 60).await?;
                let by_fallback = st.answered_by.get("plain fallback").copied().unwrap_or(0);
                expect(by_fallback >= 1, format!("dns {st:?}"))?;
                expect(dns.answered() >= 1, "the fake DNS server was never asked".into())?;
                Ok(format!("{by_fallback} answer(s) from the fallback"))
            },
        )
        .await;
    suite
        .run_text(
            "every resolver silent and sqld restarted: the next connection uses the last good answer",
            || async {
                dns.set_answering(false);
                let t0 = azinit::util::now();
                dh::stop_sqld()?;
                tokio::time::sleep(Duration::from_secs(2)).await;
                dh::start_sqld().map_err(|e| e.to_string())?;
                let st = polled_after(&victim, t0 + 2, 60).await?;
                expect(
                    st.stale >= 1,
                    format!("polled without a stale answer: dns {st:?}"),
                )?;
                let stale = st.stale;
                Ok(format!("{stale} stale answer(s)"))
            },
        )
        .await;
    suite
        .run_text(
            "restarted with every resolver silent: dns-cache.json finds Turso",
            || async {
                // the node's state lives beside its metadata (R01): the SSD stand-in when the
                // stack has one, else the first data disk
                let dir = std::path::Path::new(&victim.dir);
                let cache = ["ssd", "azlin-data0"]
                    .iter()
                    .map(|d| dir.join(d).join(azinit::util::dns::CACHE_FILE))
                    .find(|p| p.exists())
                    .unwrap_or_else(|| dir.join("azlin-data0").join(azinit::util::dns::CACHE_FILE));
                let text = std::fs::read_to_string(&cache)
                    .map_err(|e| format!("{}: {e}", cache.display()))?;
                expect(
                    text.contains(OUTAGE_NAME),
                    format!("{}: {text}", cache.display()),
                )?;
                dh::kill_node(&victim, true)?;
                tokio::time::sleep(Duration::from_secs(1)).await;
                let t0 = azinit::util::now();
                dh::restart_node(dev, &victim).map_err(|e| e.to_string())?;
                let st = polled_after(&victim, t0, 90).await?;
                expect(st.stale >= 1, format!("dns {st:?}"))?;
                Ok("up from the cached answer".into())
            },
        )
        .await;
    suite
        .run_text("node.toml restored, the node restarted", || async {
            std::fs::write(&toml_path, &original).map_err(|e| e.to_string())?;
            dh::kill_node(&victim, true)?;
            tokio::time::sleep(Duration::from_secs(1)).await;
            dh::restart_node(dev, &victim).map_err(|e| e.to_string())?;
            Ok("restored".into())
        })
        .await;
    drop(dns);
    drop(hole);
    finish(
        cx,
        suite,
        load,
        Expect {
            nodes_down: 1,
            m: dev.m as usize,
            // the only server's three restarts are its downtime; with others they serve on
            expect_serving: !alone,
            expect_page: false,
            ..Default::default()
        },
    )
    .await;
}

/// Tags every node of the block with the datacenter `dcs[slot]` and returns the placement as
/// `block placement` reads it from Turso.
async fn tag_datacenters(
    cx: &Ctx,
    nodes: &[super::super::dev::DevNode],
    dcs: &[String],
) -> Result<azlin_proto::control::Placement, String> {
    let ctl = cx.dev.ctl();
    for (n, dc) in nodes.iter().zip(dcs) {
        super::super::sites::node_set_datacenter(&ctl, &n.name, dc)
            .await
            .map_err(|e| format!("{}: {e:#}", n.name))?;
    }
    let block = ctl
        .block_by_name(&cx.dev.block)
        .await
        .map_err(|e| e.to_string())?;
    let rows = ctl.nodes(Some(block.id)).await.map_err(|e| e.to_string())?;
    Ok(azlin_proto::control::placement(&block, &rows))
}

/// One acknowledged object, read through the balancer with a few retries (a dead backend until
/// the balancer's next health pass): whether it came back with one of the hashes the ledger knew.
async fn reads_back(cx: &Ctx, key: &str, hashes: &[[u8; 32]]) -> Result<(), String> {
    let mut last = String::new();
    for _ in 0..6 {
        let req = cx
            .target
            .client
            .get_object((cx.target.now)(), key, None, vec![]);
        match tokio::time::timeout(Duration::from_secs(20), send(&cx.target.http, req)).await {
            Ok(Ok(r)) if r.0 == 200 => {
                let got = *blake3::hash(&r.2).as_bytes();
                return if hashes.contains(&got) {
                    Ok(())
                } else {
                    Err(format!("{key}: other bytes"))
                };
            }
            Ok(Ok(r)) => last = format!("{key}: {}", r.0),
            Ok(Err(e)) => last = format!("{key}: {e}"),
            Err(_) => last = format!("{key}: timeout"),
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    Err(last)
}

/// `datacenter-loss`: the placement claim against what the loss of a datacenter does (the user:
/// "verify that in the 4+2 setups blocks are replicated across two physically separate
/// datacenters"; planning/architecture.md §2.10: 4+2 over three, two pieces each).
async fn datacenter_loss(cx: &Ctx, suite: &mut Suite) {
    let dev = &cx.dev;
    let (k, m) = (dev.k as usize, dev.m as usize);
    let n = k + m;
    let mut nodes = dev.nodes.clone();
    nodes.sort_by_key(|x| x.slot);
    let load = cx.load("datacenter-loss");
    tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(4))).await;
    // 1. round robin over ceil(n / m) datacenters: at most m pieces in each
    let spread = n.div_ceil(m.max(1)).max(1);
    let spread_dcs: Vec<String> = (0..n).map(|s| format!("dc-{}", s % spread + 1)).collect();
    suite
        .run_text(
            &format!("{n} nodes round robin over {spread} datacenters: `block placement` says one may go"),
            || async {
                let p = tag_datacenters(cx, &nodes, &spread_dcs).await?;
                expect(p.survives_datacenter_loss || m == 0, p.verdict.clone())?;
                Ok(p.verdict)
            },
        )
        .await;
    let lost: Vec<_> = nodes
        .iter()
        .zip(&spread_dcs)
        .filter(|(_, d)| d.as_str() == "dc-1")
        .map(|(x, _)| x.clone())
        .collect();
    let snapshot = |ledger: &super::load::Ledger| -> Vec<(String, [u8; 32])> {
        let deleted = ledger.deleted.lock().expect("lock").clone();
        ledger
            .writes
            .lock()
            .expect("lock")
            .iter()
            .filter(|(key, _)| !deleted.contains(*key))
            .map(|(key, r)| (key.clone(), r.blake3))
            .collect()
    };
    let before = snapshot(load.ledger.as_ref());
    let names = lost
        .iter()
        .map(|x| x.name.clone())
        .collect::<Vec<_>>()
        .join(", ");
    suite
        .run_text(&format!("dc-1 ({names}) loses power"), || async {
            for x in &lost {
                dh::kill_node(x, true)?;
            }
            super::proof::seen(lost.len(), "nodes down", "dc-1")
        })
        .await;
    tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(8))).await;
    suite
        .run_text(
            "every object acknowledged before the loss reads back with its bytes",
            || async {
                // every key acknowledged before the loss, not a sample of 200 (a layout that
                // survives the loss serves each of them)
                let mut bad = Vec::new();
                for (key, h) in before.iter() {
                    // the load goes on: a key it deleted after the snapshot answers 404 rightly
                    let deleted_since = load
                        .ledger
                        .deleted
                        .lock()
                        .map(|d| d.contains(key))
                        .unwrap_or(false);
                    if deleted_since {
                        continue;
                    }
                    let now_h = load
                        .ledger
                        .writes
                        .lock()
                        .ok()
                        .and_then(|w| w.get(key).map(|r| r.blake3));
                    let hashes: Vec<[u8; 32]> = std::iter::once(*h).chain(now_h).collect();
                    if let Err(e) = reads_back(cx, key, &hashes).await {
                        bad.push(e);
                    }
                }
                expect(
                    bad.is_empty(),
                    format!(
                        "{} failed: {:?}",
                        bad.len(),
                        bad.iter().take(5).collect::<Vec<_>>()
                    ),
                )?;
                super::proof::seen(before.len(), "objects read back", "with their bytes")
            },
        )
        .await;
    suite
        .run_text("dc-1's nodes restart", || async {
            for x in &lost {
                dh::restart_node(dev, x).map_err(|e| format!("{}: {e:#}", x.name))?;
            }
            Ok(format!("{} restarted", lost.len()))
        })
        .await;
    let healthy = invariants::wait_healthy(dev, Duration::from_secs(180)).await;
    suite
        .run_text("dc-1 back: every node healthy", || async {
            expect(healthy, "a node did not come back".into())?;
            Ok("healthy".into())
        })
        .await;
    // 2. a split over two datacenters (4+2 as 3+3, 2+1 as 2+1): the claim says no, and it is right
    let first = n.div_ceil(2);
    let split_dcs: Vec<String> = (0..n)
        .map(|s| {
            if s < first {
                "dc-a".to_string()
            } else {
                "dc-b".to_string()
            }
        })
        .collect();
    // the claim as `block placement` makes it; a re-tag that fails is the check's failure, not
    // a claim that the block survives (that default let any read pass)
    let claim = tag_datacenters(cx, &nodes, &split_dcs).await;
    suite
        .run_text(
            &format!("split {first}+{} over two datacenters: `block placement` says the block does NOT survive", n - first),
            || async {
                let p = claim.clone()?;
                expect(!p.survives_datacenter_loss, p.verdict.clone())?;
                Ok(p.verdict)
            },
        )
        .await;
    let lost_a: Vec<_> = nodes.iter().take(first).cloned().collect();
    let before = snapshot(load.ledger.as_ref());
    suite
        .run_text(&format!("dc-a ({first} node(s)) loses power"), || async {
            for x in &lost_a {
                dh::kill_node(x, true)?;
            }
            super::proof::seen(lost_a.len(), "nodes down", "dc-a")
        })
        .await;
    tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(8))).await;
    suite
        .run_text(
            "reads fail while dc-a is down, as the claim says (the data is back with it)",
            || async {
                let claim_survives = claim
                    .as_ref()
                    .map_err(Clone::clone)?
                    .survives_datacenter_loss;
                let (key, h) = before.first().ok_or("nothing written to read")?;
                let r = reads_back(cx, key, &[*h]).await;
                expect(
                    r.is_err() || claim_survives,
                    format!("{key} read back with {first} of {n} pieces away: the claim was wrong"),
                )?;
                Ok(format!("{key}: {r:?}"))
            },
        )
        .await;
    suite
        .run_text("dc-a's nodes restart", || async {
            for x in &lost_a {
                dh::restart_node(dev, x).map_err(|e| format!("{}: {e:#}", x.name))?;
            }
            Ok(format!("{} restarted", lost_a.len()))
        })
        .await;
    // the tags go again: the other scenarios run untagged (tags left skew them: a check)
    let none: Vec<String> = vec![String::new(); n];
    suite
        .run_text("the datacenter tags are removed", || async {
            tag_datacenters(cx, &nodes, &none).await.map(|p| p.verdict)
        })
        .await;
    tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(6))).await;
    finish(
        cx,
        suite,
        load,
        Expect {
            nodes_down: first,
            m,
            expect_serving: false,
            expect_page: false,
            allowed_errors: [
                "503",
                "put-503",
                "get-503",
                "head-503",
                "list-503",
                "delete-503",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            ..Default::default()
        },
    )
    .await;
}

/// Asks every node for a slot audit pass and waits for each to finish one: `(node, absent)` of
/// that pass (RC1).
async fn audit_all(dev: &DevView, timeout: Duration) -> Result<Vec<(String, u64)>, String> {
    let mut before = Vec::new();
    for n in &dev.nodes {
        before.push(dh::node_status(n).await?.audit.passes);
        dh::admin_post(n, "/admin/audit", json!({})).await?;
    }
    let deadline = std::time::Instant::now() + timeout;
    let mut out = Vec::new();
    for (n, p0) in dev.nodes.iter().zip(before) {
        loop {
            // a node that does not answer is waited for, never read as "nothing absent"
            if let Ok(st) = dh::node_status(n).await {
                if st.audit.passes > p0 && !st.audit.running {
                    out.push((n.name.clone(), st.audit.last_absent));
                    break;
                }
            }
            if std::time::Instant::now() > deadline {
                return Err(format!(
                    "{}: no audit pass within {} s",
                    n.name,
                    timeout.as_secs()
                ));
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
    if out.is_empty() {
        return Err("no node to audit".into());
    }
    Ok(out)
}

/// What the client that followed the bucket's row saw: the last acknowledged state of each key
/// (`None`: deleted), and how many writes and deletes each block acknowledged.
#[derive(Debug, Default)]
struct Followed {
    last: std::collections::BTreeMap<String, Option<[u8; 32]>>,
    acks: std::collections::BTreeMap<String, u64>,
}

/// A client that follows the bucket's row (RC4): every 150 ms it overwrites or deletes one of 16 keys
/// under `prefix` on the block the row names at that moment. Returns what it acknowledged once
/// `stop` is set; an error when it could not start (it returned an empty map, which every check
/// over it passed).
fn follow_bucket(
    http: reqwest::Client,
    bucket: String,
    prefix: String,
    stop: Arc<std::sync::atomic::AtomicBool>,
) -> tokio::task::JoinHandle<Result<Followed, String>> {
    tokio::spawn(async move {
        let mut seen = Followed::default();
        let dj = dev::load_dev().map_err(|e| e.to_string())?;
        let ctl = dev::dev_ctl(&dj);
        let mut i = 0u64;
        while !stop.load(std::sync::atomic::Ordering::Relaxed) {
            i += 1;
            tokio::time::sleep(Duration::from_millis(150)).await;
            let key = format!("{prefix}k{:02}", i % 16);
            let row = ctl
                .buckets(None)
                .await
                .ok()
                .and_then(|bs| bs.into_iter().find(|b| b.name == bucket));
            let Ok(blocks) = ctl.blocks().await else {
                continue;
            };
            let Some(block) = row.and_then(|r| blocks.into_iter().find(|b| b.id == r.block_id))
            else {
                continue;
            };
            let Ok(creds) = dev::dev_creds_on_block(&dj, block.id, &bucket, "d_follow") else {
                continue;
            };
            let c = S3Client::new(&block.endpoint, &bucket, &creds);
            let now = azinit::util::now();
            let acked = if i.is_multiple_of(5) {
                match send(&http, c.delete_object(now, &key)).await {
                    Ok(r) if r.0 == 204 || r.0 == 200 => {
                        seen.last.insert(key, None);
                        true
                    }
                    _ => false,
                }
            } else {
                let body = format!("{key} {i}").into_bytes();
                let h = *blake3::hash(&body).as_bytes();
                match send(&http, c.put_object(now, &key, body, "", vec![])).await {
                    Ok(r) if r.0 == 200 => {
                        seen.last.insert(key, Some(h));
                        true
                    }
                    _ => false,
                }
            };
            if acked {
                *seen.acks.entry(block.name.clone()).or_insert(0) += 1;
            }
        }
        Ok(seen)
    })
}

/// The S3 credentials of a token-server answer (`credentials`, its `expires_at` an RFC 3339 time
/// as the wire has it since 6de4f160); none when a field is missing or the time does not parse.
fn drive_creds(v: &serde_json::Value) -> Option<azlin_proto::creds::Credentials> {
    let c = &v["credentials"];
    Some(azlin_proto::creds::Credentials {
        access_key_id: c["access_key_id"].as_str()?.to_string(),
        secret_access_key: c["secret_access_key"].as_str()?.into(),
        session_token: c["session_token"].as_str()?.into(),
        expires_at: azlin_proto::time::parse_iso(c["expires_at"].as_str()?)?,
    })
}

/// A drive answer's bucket: in its location, or (an older answer) on the drive itself.
fn drive_bucket(v: &serde_json::Value) -> Option<String> {
    v["drive"]["location"]["bucket"]
        .as_str()
        .or_else(|| v["drive"]["bucket"].as_str())
        .filter(|b| !b.is_empty())
        .map(String::from)
}

#[cfg(test)]
mod catalogue_tests {
    use super::*;

    /// CHAOSBLOCK28 lockdown-under-load, delete-cooloff: the token server's credentials carry
    /// `expires_at` as an RFC 3339 time and a new drive's bucket in its location; the scenarios
    /// read an integer and `drive.bucket`, so "no owner credentials" / a failed signup.
    #[test]
    fn a_signup_answer_as_the_token_server_writes_it_gives_credentials_and_a_bucket() {
        let at = 1_793_779_000;
        let v = serde_json::json!({
            "credentials": {"access_key_id": "AZTA", "secret_access_key": "s", "session_token": "t",
                "expires_at": azlin_proto::time::rfc3339(at)},
            "drive": {"id": "d_x", "location": {"bucket": "d-x", "endpoint": "http://e"}},
        });
        assert_eq!(drive_creds(&v).map(|c| c.expires_at), Some(at));
        assert_eq!(drive_bucket(&v).as_deref(), Some("d-x"));
        let mut bad = v.clone();
        bad["credentials"]["expires_at"] = serde_json::json!("tomorrow");
        assert!(drive_creds(&bad).is_none(), "a time that does not parse");
    }

    /// ARCH27 K13: three arms of `run_scenario` were in no catalogue, so nothing ran them, and a
    /// catalogue entry without an arm runs into "unknown scenario". Every entry has an arm and
    /// every arm an entry (the arms read from this file's `match name`).
    #[test]
    fn k13_every_scenario_has_an_arm_and_every_arm_a_scenario() {
        let src = include_str!("chaos.rs");
        let start = src
            .find("    match name {\n        \"kill-node\"")
            .expect("the dispatch");
        let body = &src[start..];
        let end = body.find("\n        other => {").expect("its end");
        let arms: Vec<&str> = body[..end]
            .lines()
            .filter(|l| l.starts_with("        \""))
            .flat_map(|l| l.split("=>").next().unwrap_or("").split('|'))
            .map(|n| n.trim().trim_matches('"'))
            .filter(|n| !n.is_empty())
            .collect();
        let names: Vec<&str> = CATALOGUE.iter().map(|s| s.name).collect();
        for n in &names {
            assert!(arms.contains(n), "{n} is in the catalogue and has no arm");
        }
        for a in &arms {
            assert!(names.contains(a), "the arm {a} is in no catalogue entry");
        }
        assert!(arms.len() >= names.len(), "{arms:?}");
    }

    /// TESTROUND29 latency: openraft's append timeout is the heartbeat, so on the timing the
    /// environment runs the fault must leave an append its round trip (twice the slowest one-way
    /// delay) and 50 ms for the follower's disk. The rule that ran on `--fast-raft` was 200-300 ms
    /// against 150, and no entry committed: 8 of 8 PUTs answered 503.
    #[test]
    fn the_latency_rule_leaves_an_append_its_time_on_both_raft_timings() {
        for test_timing in [true, false] {
            let (latency, jitter) = latency_rule(test_timing);
            let heartbeat = azinit::s3d::raft::RaftNode::config(test_timing).heartbeat_interval;
            let slowest_round_trip = 2 * (latency.get() + jitter.get());
            assert!(
                slowest_round_trip + 50 < heartbeat,
                "test timing {test_timing}: a round trip of up to {slowest_round_trip} ms \
                 against an append timeout of {heartbeat} ms"
            );
        }
        let (latency, _) = latency_rule(false);
        assert!(
            2 * latency.get() > azinit::s3d::raft::RaftNode::config(true).heartbeat_interval,
            "the full rule does not fit the test timing: that is why the scenario's own \
             environment runs a release's"
        );
    }

    /// The environment of `latency` run on its own is brought up on a release's Raft timing, the
    /// others' (and a run of many scenarios, which shares one) on the test timing; a rule is the
    /// full one only where the nodes run a release's.
    #[test]
    fn the_latency_scenario_brings_up_its_own_raft_timing_and_reads_the_one_it_runs_on() {
        assert!(!fast_raft_for(Some("latency")));
        for other in CATALOGUE.iter().filter(|s| s.name != "latency") {
            assert!(fast_raft_for(Some(other.name)), "{}", other.name);
        }
        assert!(
            fast_raft_for(None),
            "the catalogue and a random run share one"
        );
        let process = dev::DevJson {
            mode: "processes".into(),
            fast_raft: true,
            ..Default::default()
        };
        let release = dev::DevJson {
            fast_raft: false,
            ..process.clone()
        };
        // dev.json records --fast-raft, but a VM's s3d never gets the flag
        let vm = dev::DevJson {
            mode: "vms".into(),
            ..process.clone()
        };
        assert!(runs_test_raft_timing(&process));
        assert!(!runs_test_raft_timing(&release));
        assert!(!runs_test_raft_timing(&vm));
    }

    /// A context with no node, over a target nobody listens on: enough to run the end of a scenario
    /// whose steps ask the nodes nothing.
    fn bare_ctx() -> Ctx {
        Ctx {
            dev: DevView {
                dev: dev::DevJson::default(),
                nodes: Vec::new(),
                block: "b1".into(),
                block_id: 1,
                k: 2,
                m: 1,
            },
            target: Target {
                endpoint: "http://127.0.0.1:1".into(),
                nodes: Vec::new(),
                bucket: "b".into(),
                client: S3Client::with_static_keys("http://127.0.0.1:1", "b", "AKID", "secret"),
                http: super::super::http_client(),
                now: azinit::util::now,
                token_url: None,
            },
            res: Arc::default(),
            quick: true,
            proxy: None,
            v1: false,
        }
    }

    /// REVIEW28 C3-2: the chaos scenarios' load trickles tiny PUTs past its write budget (the soak's
    /// load, `LoadOpts::default()`, does not): the fault windows of the minutes after the first 21 s
    /// still have writes in flight.
    #[test]
    fn c3_2_the_chaos_load_trickles_past_its_budget() {
        let cx = bare_ctx();
        let opts = cx.load_opts();
        assert!(opts.trickle_after_budget);
        assert!(
            !LoadOpts::default().trickle_after_budget,
            "the soak keeps writes stop"
        );
        assert_eq!(
            opts.write_budget_bytes,
            LoadOpts::default().write_budget_bytes
        );
    }

    /// REVIEW28 C3-12, carried over to the store catalogue (`chaos_v1`'s `finish` is this one):
    /// the faults are cleared BEFORE the load drains, and the fault window ends at the clearing.
    /// `finish` stopped the load first, so the fault stayed up for the whole drain. The order is
    /// the order of the checks: cleared, drained, healed.
    #[tokio::test]
    async fn c3_12_the_faults_are_cleared_before_the_load_drains_and_the_window_ends_there() {
        let cx = bare_ctx();
        let load = LoadGen::start(
            cx.target.clone(),
            LoadOpts {
                workers: 1,
                retries: 0,
                op_timeout: Duration::from_millis(200),
                ..cx.load_opts()
            },
            "c3-12/",
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
        let mut suite = Suite::new("chaos/c3-12");
        let exp = Expect {
            fault_window: Some(window::Window::open_in_tests(0)),
            ..Default::default()
        };
        let (ledger, exp) = settle(&cx, &mut suite, load, exp).await;
        ledger.waive("a test of the end of a scenario");
        let order: Vec<&str> = suite.checks.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            order,
            vec![
                "the test faults are cleared",
                "the load drained with nothing injected",
                "heal: every node healthy again"
            ],
            "{order:?}"
        );
        assert!(suite.checks.iter().all(|c| c.ok), "{:?}", suite.checks);
        let w = exp.fault_window.expect("the window is kept");
        assert!(
            w.lifted_at().is_some(),
            "the window was lifted at the clearing: nothing after it is the fault's"
        );
    }
}
