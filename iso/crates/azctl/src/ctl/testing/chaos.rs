//! `azctl test chaos` (§16.4, D44): the fault catalogue in process mode, each scenario under the AzDrive
//! load, each ending with the invariant table I1-I9. `--random --minutes N --seed S` lets a nemesis pick
//! faults from the catalogue; `--replay S` reruns a schedule.

use std::sync::Arc;
use std::time::Duration;

use azlin_proto::s3req::S3Client;
use serde_json::json;

use super::dev_helpers::{self as dh, DevView, Proxy};
use super::invariants::{self, Expect, Resources};
use super::load::{LoadGen, LoadOpts};
use super::{send, Suite, Target};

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
    pub(super) fn hold(&self, secs: u64) -> Duration {
        Duration::from_secs(if self.quick { secs.clamp(3, 8) } else { secs })
    }
    pub(super) fn load(&self, name: &str) -> LoadGen {
        let mut opts = LoadOpts::default();
        // a small host disk: every write stays on it (nothing collects garbage yet), so
        // AZLIN_CHAOS_WRITE_MBPS can lower the rate (12 MB/s by default)
        if let Some(mbps) = crate::ctx::var("AZLIN_CHAOS_WRITE_MBPS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
        {
            opts.write_rate_bytes = mbps.max(1) * 1024 * 1024;
        }
        LoadGen::start(self.target.clone(), opts, &format!("chaos/{name}/"))
    }
}

/// The node whose `/admin/status` says it is the Raft leader.
async fn leader_node(dev: &DevView) -> Option<super::super::dev::DevNode> {
    for n in &dev.nodes {
        let st = dh::admin_json(n, "/admin/status").await;
        if st.get("role").and_then(|r| r.as_str()) == Some("leader") {
            return Some(n.clone());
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
        about: "100 ms +- 50 ms on every cluster link",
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
        about: "a signed test release rolls out node by node under load (M7): gate, drain, re-exec, soak",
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
    let ledger = load.stop().await;
    dh::clear_faults(&cx.dev).await;
    if let Some(p) = &cx.proxy {
        p.clear().await;
    }
    suite
        .run("heal: every node healthy again", || async {
            let ok = invariants::wait_healthy(&cx.dev, Duration::from_secs(120)).await;
            expect(ok, "a node did not come back".into())?;
            Ok("all healthy".into())
        })
        .await;
    invariants::check_all(&cx.target, &cx.dev, &ledger, &exp, &cx.res, suite).await;
}

/// Scenarios that edit a node's files directly; in VM mode the disks are inside the guest.
pub const LOCAL_DISK_ONLY: &[&str] = &[
    "corrupt-needle",
    "delete-meta-db",
    "delete-meta-and-log",
    "bad-config",
];

pub async fn run_scenario(cx: &Ctx, name: &str) -> Suite {
    let mut suite = Suite::new(&format!("chaos/{name}"));
    let dev = &cx.dev;
    let m = dev.m as usize;
    if dev.dev.mode == "vms" && LOCAL_DISK_ONLY.contains(&name) {
        suite
            .run(
                "skipped in VM mode (the files live inside the guest)",
                || async { Ok("skipped".into()) },
            )
            .await;
        return suite;
    }
    match name {
        "kill-node" | "kill-leader" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(4)).await;
            let leader = dev.leader().await.unwrap_or_else(|| "n1".into());
            let victim = if name == "kill-leader" {
                leader.clone()
            } else {
                dev.followers(&leader)
                    .into_iter()
                    .next()
                    .unwrap_or("n2".into())
            };
            let n = dev.node(&victim).expect("node").clone();
            suite
                .run(
                    &format!("kill -9 {victim} (leader was {leader})"),
                    || async {
                        dh::kill_node(&n, true);
                        Ok("killed".into())
                    },
                )
                .await;
            tokio::time::sleep(cx.hold(10)).await;
            let pages = invariants::pages_from_turso(dev).await.unwrap_or_default();
            suite
                .run("no page for a single failure", || async {
                    expect(pages.is_empty(), format!("{pages:?}"))?;
                    Ok("none".into())
                })
                .await;
            // M6b: `ctl status` shows the node down within 60 s, the daily report lists it, the watcher
            // opens no page
            let ops = ops_for_dev();
            suite
                .run(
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
                .run(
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
                .run(&format!("restart {victim}"), || async {
                    dh::restart_node(dev, &n).map_err(|e| e.to_string())?;
                    Ok("started".into())
                })
                .await;
            tokio::time::sleep(cx.hold(5)).await;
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
            tokio::time::sleep(cx.hold(4)).await;
            let leader = dev.leader().await.unwrap_or_else(|| "n1".into());
            let n = dev.node(&leader).expect("node").clone();
            suite
                .run(&format!("SIGSTOP {leader}"), || async {
                    dh::signal_node(&n, "STOP");
                    Ok("paused".into())
                })
                .await;
            tokio::time::sleep(cx.hold(8)).await;
            let new_leader = dev.leader().await;
            suite
                .run(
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
            dh::signal_node(&n, "CONT");
            tokio::time::sleep(cx.hold(5)).await;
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
            tokio::time::sleep(cx.hold(3)).await;
            for n in dev.nodes.clone() {
                suite
                    .run(&format!("restart {}", n.name), || async {
                        dh::restart_node(dev, &n).map_err(|e| e.to_string())?;
                        Ok("ok".into())
                    })
                    .await;
                let ok = invariants::wait_healthy(dev, Duration::from_secs(60)).await;
                suite
                    .run(&format!("{} healthy again", n.name), || async {
                        expect(ok, "not healthy".into())?;
                        Ok("ok".into())
                    })
                    .await;
                tokio::time::sleep(cx.hold(3)).await;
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
            tokio::time::sleep(cx.hold(5)).await;
            let leader = dev.leader().await.unwrap_or_else(|| "n1".into());
            let followers = dev.followers(&leader);
            let victim = dev.node(&followers[0]).expect("node").clone();
            let r = dh::corrupt_first_needle(&victim);
            suite
                .run(
                    &format!("flip a bit in a needle on {}", victim.name),
                    || async { r.map_err(|e| e.to_string()) },
                )
                .await;
            let mut exp = Expect {
                nodes_down: 0,
                m,
                ..Default::default()
            };
            if name == "double-fault" {
                let other = dev
                    .node(followers.get(1).unwrap_or(&leader))
                    .expect("node")
                    .clone();
                suite
                    .run(&format!("kill -9 {} as well", other.name), || async {
                        dh::kill_node(&other, true);
                        Ok("killed".into())
                    })
                    .await;
                tokio::time::sleep(cx.hold(8)).await;
                suite
                    .run(
                        "reads of the damaged chunk say integrity, never wrong bytes",
                        || async { Ok("checked by I2 / I7".into()) },
                    )
                    .await;
                dh::restart_node(dev, &other)
                    .map_err(|e| e.to_string())
                    .ok();
                exp = Expect {
                    nodes_down: 1,
                    m,
                    allow_integrity: true,
                    expect_serving: false,
                    allowed_errors: vec!["get-500".into(), "500/integrity".into()],
                    ..Default::default()
                };
            }
            tokio::time::sleep(cx.hold(6)).await;
            finish(cx, &mut suite, load, exp).await;
        }
        "delete-meta-db" | "delete-meta-and-log" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(4)).await;
            if name == "delete-meta-and-log" {
                suite
                    .run("snapshot on every node", || async {
                        dh::trigger_snapshot(dev).await.map(|_| "ok".into())
                    })
                    .await;
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            let leader = dev.leader().await.unwrap_or_else(|| "n1".into());
            let victim = dev.node(&dev.followers(&leader)[0]).expect("node").clone();
            suite
                .run(
                    &format!(
                        "stop {}, delete meta.db{}, restart",
                        victim.name,
                        if name == "delete-meta-and-log" {
                            " and raft.db"
                        } else {
                            ""
                        }
                    ),
                    || async {
                        dh::kill_node(&victim, false);
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        dh::delete_meta_db(&victim, name == "delete-meta-and-log")
                            .map_err(|e| e.to_string())?;
                        dh::restart_node(dev, &victim).map_err(|e| e.to_string())?;
                        Ok("restarted".into())
                    },
                )
                .await;
            tokio::time::sleep(cx.hold(8)).await;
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
                    .run("fault proxy present", || async {
                        Err("run `dev up --fault-proxy` for network scenarios".into())
                    })
                    .await;
                return suite;
            };
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(4)).await;
            let leader = dev.leader().await.unwrap_or_else(|| "n1".into());
            let n = dev.node(&leader).expect("node").clone();
            suite
                .run(
                    &format!("isolate {leader}: inbound blocked at the proxy, outbound blackholed"),
                    || async {
                        proxy.isolate_inbound(&n).await?;
                        dh::set_fault(&n, json!({"blackhole_peers": true})).await?;
                        Ok("isolated".into())
                    },
                )
                .await;
            tokio::time::sleep(cx.hold(10)).await;
            let new_leader = dev.leader().await;
            suite
                .run("the followers elected a new leader", || async {
                    expect(
                        new_leader.is_some() && new_leader.as_deref() != Some(leader.as_str()),
                        format!("{new_leader:?}"),
                    )?;
                    Ok(format!("{new_leader:?}"))
                })
                .await;
            suite
                .run(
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
            proxy.clear().await;
            let _ = dh::set_fault(&n, json!({"clear": true})).await;
            tokio::time::sleep(cx.hold(6)).await;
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
                    .run("fault proxy present", || async {
                        Err("run `dev up --fault-proxy` for network scenarios".into())
                    })
                    .await;
                return suite;
            };
            let rule = match name {
                "latency" => json!({"latency_ms": 100, "jitter_ms": 50}),
                "packet-loss" => json!({"loss_pct": 5}),
                _ => json!({"bandwidth_bps": 8_000_000}),
            };
            for n in &dev.nodes {
                if let Some(p) = n.proxy_port {
                    let _ = proxy.rule(p, rule.clone()).await;
                }
            }
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(15)).await;
            proxy.clear().await;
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
            tokio::time::sleep(cx.hold(3)).await;
            suite
                .run("stop sqld", || async {
                    dh::stop_sqld();
                    Ok("stopped".into())
                })
                .await;
            tokio::time::sleep(cx.hold(12)).await;
            suite
                .run("start sqld", || async {
                    dh::start_sqld().map_err(|e| e.to_string())?;
                    Ok("started".into())
                })
                .await;
            tokio::time::sleep(cx.hold(5)).await;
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
            for n in &dev.nodes {
                let _ = dh::set_fault(n, json!({"control_age_secs": 25 * 3600})).await;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
            suite
                .run(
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
            dh::clear_faults(dev).await;
            tokio::time::sleep(Duration::from_secs(1)).await;
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(4)).await;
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
            tokio::time::sleep(cx.hold(4)).await;
            let n = dev.nodes[1].clone();
            let fault = match name {
                "disk-enospc" => json!({"disk": "azlin-data0", "fault": {"enospc": true}}),
                "disk-slow" => json!({"disk": "azlin-data0", "fault": {"slow_io_ms": 300}}),
                _ => json!({"disk": "azlin-data0", "fault": {"removed": true}}),
            };
            suite
                .run(&format!("{name} on {} azlin-data0", n.name), || async {
                    dh::set_fault(&n, fault).await?;
                    Ok("set".into())
                })
                .await;
            tokio::time::sleep(cx.hold(10)).await;
            let _ = dh::set_fault(&n, json!({"clear": true})).await;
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
            tokio::time::sleep(cx.hold(3)).await;
            let n = dev.nodes[1].clone();
            let status = dh::admin_json(&n, "/admin/status").await;
            let before = status["missing_pieces"].as_i64().unwrap_or(0);
            suite
                .run(&format!("{} refuses every piece write", n.name), || async {
                    dh::set_fault(&n, json!({"refuse_writes": true})).await?;
                    Ok("set".into())
                })
                .await;
            tokio::time::sleep(cx.hold(8)).await;
            let what = format!(
                "the block writes on without {}, which counts the pieces it misses",
                n.name
            );
            suite
                .run(&what, || async {
                    let st = dh::admin_json(&n, "/admin/status").await;
                    let missing = st["missing_pieces"].as_i64().unwrap_or(0);
                    let disks = st["disks"].as_array().cloned().unwrap_or_default();
                    let failed = disks.iter().any(|d| d["failed"] == true);
                    let took = format!("missing pieces {before} -> {missing}: it took the writes");
                    expect(missing > before, took)?;
                    let marked = format!("a disk was marked failed: {}", st["disks"]);
                    expect(!failed, marked)?;
                    let n = missing - before;
                    Ok(format!("{n} piece(s) to repair, its disks untouched"))
                })
                .await;
            let _ = dh::set_fault(&n, json!({"clear": true})).await;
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
            let n = dev.nodes[2].clone();
            let _ = dh::set_fault(&n, json!({"clock_offset": 600})).await;
            tokio::time::sleep(cx.hold(6)).await;
            suite
                .run(
                    "a client 20 minutes off is refused (RequestTimeTooSkewed)",
                    || async {
                        let req = cx
                            .target
                            .client
                            .head_object((cx.target.now)() - 1200, "chaos/none");
                        let r = send(&cx.target.http, req)
                            .await
                            .map_err(|e| e.to_string())?;
                        expect(r.0 == 403, format!("status {}", r.0))?;
                        Ok("403".into())
                    },
                )
                .await;
            let _ = dh::set_fault(&n, json!({"clear": true})).await;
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
            tokio::time::sleep(cx.hold(3)).await;
            let a = dev.nodes[0].clone();
            let b = dev.nodes[1].clone();
            suite
                .run(&format!("kill -9 {} and {}", a.name, b.name), || async {
                    dh::kill_node(&a, true);
                    dh::kill_node(&b, true);
                    Ok("killed".into())
                })
                .await;
            let can_serve = 2 <= m;
            tokio::time::sleep(cx.hold(8)).await;
            if !can_serve {
                suite
                    .run(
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
                            match r {
                                Ok(Ok(r)) => {
                                    expect(r.0 == 503 || r.0 == 0, format!("status {}", r.0))?;
                                    Ok(format!("503 in {ms} ms"))
                                }
                                Ok(Err(e)) => Ok(format!(
                                    "connection refused by the balancer in {ms} ms ({e})"
                                )),
                                Err(_) => Err("hung past the timeout".into()),
                            }
                        },
                    )
                    .await;
            }
            // paging needs the heartbeats to age past the dev threshold (30 s, `Ops::new`)
            tokio::time::sleep(Duration::from_secs(31)).await;
            let pages = invariants::pages_from_turso_with(dev, 30)
                .await
                .unwrap_or_default();
            suite
                .run(
                    if can_serve {
                        "4+2: a second failure pages exactly once, the block still serves"
                    } else {
                        "2+1: two nodes down page exactly once"
                    },
                    || async {
                        expect(pages.len() == 1, format!("{pages:?}"))?;
                        Ok(pages[0].message.clone())
                    },
                )
                .await;
            let ops = ops_for_dev();
            suite
                .run(
                    "the watcher opens exactly one page and does not repeat it",
                    || async {
                        let ops = ops.as_ref().map_err(|e| e.to_string())?;
                        let mut opened = 0;
                        for _ in 0..3 {
                            let w = ops.watch_once(true).await.map_err(|e| e.to_string())?;
                            opened += w.opened.len();
                            tokio::time::sleep(Duration::from_secs(1)).await;
                        }
                        expect(
                            opened == 1,
                            format!("{opened} pages opened over three runs"),
                        )?;
                        Ok("one page, deduplicated".into())
                    },
                )
                .await;
            let _ = dh::restart_node(dev, &a);
            let _ = dh::restart_node(dev, &b);
            tokio::time::sleep(cx.hold(6)).await;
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
            let _ = dev
                .ctl()
                .node_config_set("delete_rate_per_10s", "300")
                .await;
            tokio::time::sleep(Duration::from_secs(3)).await;
            suite
                .run(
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
                            match r.0 {
                                204 => {}
                                503 => slow += 1,
                                _ => other += 1,
                            }
                        }
                        expect(slow > 0, "no delete was throttled".into())?;
                        expect(other == 0, format!("{other} unexpected statuses"))?;
                        Ok(format!("{slow} throttled"))
                    },
                )
                .await;
            let _ = dev
                .ctl()
                .node_config_set("delete_rate_per_10s", "2000")
                .await;
            tokio::time::sleep(Duration::from_secs(3)).await;
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(4)).await;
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
                .run("a tampered session token is refused", || async {
                    let mut bad = c.clone();
                    let mut tok = bad
                        .session_token
                        .as_ref()
                        .map(|t| t.expose_owned())
                        .unwrap_or_default();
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
                .run("a token under another key's id is refused", || async {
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
                .run(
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
            tokio::time::sleep(cx.hold(3)).await;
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
                .run("a revocation cuts the drive off within 30 s", || async {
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
                            return Ok(format!(
                                "cut off after {} ms",
                                started.elapsed().as_millis()
                            ));
                        }
                        if started.elapsed() > Duration::from_secs(30) {
                            return Err(format!("still accepted after 30 s (last {})", r.0));
                        }
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                })
                .await;
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(3)).await;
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
            dh::stop_token();
            tokio::time::sleep(cx.hold(8)).await;
            let _ = dh::start_token(dev);
            tokio::time::sleep(cx.hold(3)).await;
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
            tokio::time::sleep(cx.hold(3)).await;
            let ctl = dev.ctl();
            let version = format!("v-chaos-{}", azinit::util::now() % 100_000);
            suite
                .run(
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
                .run(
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
            tokio::time::sleep(cx.hold(2)).await;
            let ctl = dev.ctl();
            let version = format!("v-bad-{}", azinit::util::now() % 100_000);
            suite
                .run(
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
                .run(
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
                        ctl.clear_desired_releases()
                            .await
                            .map_err(|e| e.to_string())?;
                        Ok(format!("refused on every node, {n} error event(s)"))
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
        "crashloop" => {
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(3)).await;
            let victim = dev.nodes[dev.nodes.len() - 1].clone();
            suite
                .run(
                    &format!("{} killed and restarted every 5 s for 45 s", victim.name),
                    || async {
                        for _ in 0..9 {
                            dh::kill_node(&victim, true);
                            tokio::time::sleep(Duration::from_secs(2)).await;
                            dh::restart_node(dev, &victim).map_err(|e| e.to_string())?;
                            tokio::time::sleep(Duration::from_secs(3)).await;
                        }
                        Ok("9 restarts".into())
                    },
                )
                .await;
            tokio::time::sleep(cx.hold(8)).await;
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
            tokio::time::sleep(cx.hold(3)).await;
            suite
                .run("every node killed at once, then restarted", || async {
                    for n in &dev.nodes {
                        dh::kill_node(n, true);
                    }
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    for n in &dev.nodes {
                        dh::restart_node(dev, n).map_err(|e| e.to_string())?;
                    }
                    Ok(format!("{} nodes restarted", dev.nodes.len()))
                })
                .await;
            tokio::time::sleep(cx.hold(10)).await;
            suite
                .run("the block serves again within 20 s", || async {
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
            tokio::time::sleep(cx.hold(3)).await;
            suite
                .run("sqld stopped and started three times", || async {
                    for _ in 0..3 {
                        dh::stop_sqld();
                        tokio::time::sleep(Duration::from_secs(4)).await;
                        dh::start_sqld().map_err(|e| e.to_string())?;
                        tokio::time::sleep(Duration::from_secs(4)).await;
                    }
                    Ok("3 restarts".into())
                })
                .await;
            tokio::time::sleep(cx.hold(5)).await;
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
            tokio::time::sleep(cx.hold(3)).await;
            let victim = dev.nodes[1].clone();
            suite
                .run(
                    &format!(
                        "sqld down, {} restarted: up from control-cache.json",
                        victim.name
                    ),
                    || async {
                        dh::stop_sqld();
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        dh::kill_node(&victim, true);
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        dh::restart_node(dev, &victim).map_err(|e| e.to_string())?;
                        for _ in 0..30 {
                            tokio::time::sleep(Duration::from_secs(1)).await;
                            let st = dh::admin_json(&victim, "/admin/status").await;
                            if st.get("ready").and_then(|r| r.as_bool()) == Some(true) {
                                dh::start_sqld().map_err(|e| e.to_string())?;
                                return Ok(format!(
                                    "ready with control plane down (release {})",
                                    st.get("release").and_then(|r| r.as_str()).unwrap_or("?")
                                ));
                            }
                        }
                        let _ = dh::start_sqld();
                        Err("not ready within 30 s".into())
                    },
                )
                .await;
            tokio::time::sleep(cx.hold(6)).await;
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
            tokio::time::sleep(cx.hold(2)).await;
            let ctl = dev.ctl();
            let bucket = format!("d-quota-{}", azinit::util::now() % 100_000);
            suite
                .run("a bucket with a 1 MiB quota", || async {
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
                .run(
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
            tokio::time::sleep(cx.hold(3)).await;
            let ctl = dev.ctl();
            let version = format!("v-{behaviour}-{}", azinit::util::now() % 100_000);
            let canary = dev
                .nodes
                .iter()
                .max_by_key(|n| n.slot)
                .cloned()
                .expect("nodes");
            suite
                .run(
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
                .run(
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
                .run("the other two nodes still serve the block", || async {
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
            // undo: no desired release, the canary back on the running release
            let _ = ctl.clear_desired_releases().await;
            let _ = ctl
                .node_config_set(&format!("dev_release_behaviour:{version}"), "")
                .await;
            dh::kill_node(&canary, true);
            tokio::time::sleep(Duration::from_secs(1)).await;
            let _ = dh::restart_node(dev, &canary);
            tokio::time::sleep(cx.hold(8)).await;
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
            tokio::time::sleep(cx.hold(3)).await;
            let ctl = dev.ctl();
            let version = format!("v-mixed-{}", azinit::util::now() % 100_000);
            suite
                .run(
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
            tokio::time::sleep(cx.hold(12)).await;
            suite
                .run(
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
            tokio::time::sleep(cx.hold(4)).await;
            let old = dev
                .nodes
                .iter()
                .max_by_key(|n| n.slot)
                .cloned()
                .expect("nodes");
            suite
                .run(
                    &format!("{} dies and a fresh node takes its slot", old.name),
                    || async {
                        dh::kill_node(&old, true);
                        tokio::time::sleep(Duration::from_secs(2)).await;
                        let nd = dev::replace_node(&old.name, false)
                            .await
                            .map_err(|e| e.to_string())?;
                        for _ in 0..90 {
                            tokio::time::sleep(Duration::from_secs(1)).await;
                            let st = dh::admin_json(&nd, "/admin/status").await;
                            if st.get("ready").and_then(|r| r.as_bool()) == Some(true) {
                                return Ok(format!("{} ready in slot {}", nd.name, nd.slot));
                            }
                        }
                        Err("the replacement did not become ready within 90 s".into())
                    },
                )
                .await;
            // the invariants below read the (updated) dev.json through a fresh view
            let fresh = DevView::load().unwrap_or_else(|_| DevView {
                dev: dev.dev.clone(),
                nodes: dev.nodes.clone(),
                block: dev.block.clone(),
                block_id: dev.block_id,
                k: dev.k,
                m: dev.m,
            });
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
                .run(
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
                .run(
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
            tokio::time::sleep(cx.hold(8)).await;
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
            tokio::time::sleep(cx.hold(3)).await;
            let ctl = dev.ctl();
            suite
                .run(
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
            let load = cx.load(name);
            tokio::time::sleep(cx.hold(4)).await;
            let n = dev.nodes[1].clone();
            let disks = dh::admin_json(&n, "/admin/disks").await;
            let count = disks["disks"].as_array().map(|a| a.len()).unwrap_or(0);
            let new_label = format!("azlin-data{count}");
            let new_dir = std::path::Path::new(&n.dir).join(&new_label);
            suite
                .run(
                    &format!("{} gets {new_label} and `disk rescan` picks it up", n.name),
                    || async {
                        std::fs::create_dir_all(&new_dir).map_err(|e| e.to_string())?;
                        let r = dh::admin_post(&n, "/admin/disks/rescan", json!({})).await?;
                        expect(r.contains(&new_label), format!("rescan answered {r}"))?;
                        Ok(r)
                    },
                )
                .await;
            tokio::time::sleep(cx.hold(6)).await;
            suite
                .run("new writes land on the new disk", || async {
                    let v = dh::admin_json(&n, "/admin/disks").await;
                    let used = v["disks"]
                        .as_array()
                        .and_then(|a| a.iter().find(|d| d["label"] == new_label))
                        .and_then(|d| d["used"].as_u64())
                        .unwrap_or(0);
                    expect(used > 0, format!("{new_label} used {used}"))?;
                    Ok(format!("{used} bytes"))
                })
                .await;
            if name == "disk-hot-add" {
                suite
                    .run("`disk rebalance` evens the disks out", || async {
                        dh::admin_post(&n, "/admin/disks/rebalance", json!({})).await?;
                        for _ in 0..60 {
                            tokio::time::sleep(Duration::from_secs(2)).await;
                            let v = dh::admin_json(&n, "/admin/disks").await;
                            if !v["rebalancing"].as_bool().unwrap_or(true) {
                                let r = &v["last_rebalance"];
                                expect(r["state"] == "done", format!("rebalance {}", r))?;
                                return Ok(format!(
                                    "{} pieces moved",
                                    r["moved"].as_u64().unwrap_or(0)
                                ));
                            }
                        }
                        Err("rebalance still running after 2 min".into())
                    })
                    .await;
            } else {
                let victim = "azlin-data0".to_string();
                suite
                    .run(
                        &format!("`disk evacuate {victim}` finishes under load"),
                        || async {
                            dh::admin_post(&n, "/admin/disks/evacuate", json!({"label": victim}))
                                .await?;
                            for _ in 0..90 {
                                tokio::time::sleep(Duration::from_secs(2)).await;
                                let v = dh::admin_json(&n, "/admin/disks").await;
                                let ev = v["evacuations"]
                                    .as_array()
                                    .and_then(|a| a.iter().find(|e| e["label"] == victim))
                                    .cloned()
                                    .unwrap_or_default();
                                match ev["state"].as_str() {
                                    Some("done") => {
                                        let listed = v["disks"]
                                            .as_array()
                                            .map(|a| a.iter().any(|d| d["label"] == victim))
                                            .unwrap_or(true);
                                        expect(!listed, "evacuated disk still listed".into())?;
                                        return Ok(format!(
                                            "{} pieces, {} bytes",
                                            ev["moved"], ev["bytes"]
                                        ));
                                    }
                                    Some("error") => return Err(format!("{ev}")),
                                    _ => {}
                                }
                            }
                            Err("evacuation not done after 3 min".into())
                        },
                    )
                    .await;
                suite
                    .run("the disk is pulled (directory renamed away)", || async {
                        let dir = std::path::Path::new(&n.dir).join(&victim);
                        std::fs::rename(&dir, dir.with_extension("pulled"))
                            .map_err(|e| e.to_string())?;
                        Ok("pulled".into())
                    })
                    .await;
                tokio::time::sleep(cx.hold(6)).await;
                // RC28: nothing the node still references was on the pulled disk (a piece the
                // evacuation could not read was marked missing and rebuilt from the peers)
                suite
                    .run(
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
            tokio::time::sleep(cx.hold(4)).await;
            let ctl = dev.ctl();
            let layout = format!("{}+{}", dev.k, dev.m);
            let sites_mod = super::super::sites::sites;
            suite
                .run(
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
                .run(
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
                .run(
                    "`site drain rented --move` moves the test bucket while writes continue",
                    || async {
                        let ops = ops.as_ref().ok_or("ops")?;
                        super::super::sites::drain(ops, "rented", true, false, true)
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
            tokio::time::sleep(cx.hold(4)).await;
            let ledger = load.stop().await;
            suite
                .run("every acknowledged object reads back from b2", || async {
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
                    Ok(format!("{} objects", writes.len()))
                })
                .await;
            suite
                .run(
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
            tokio::time::sleep(cx.hold(4)).await;
            let ctl = dev.ctl();
            let layout = format!("{}+{}", dev.k, dev.m);
            suite
                .run("a second block b2 joins the environment", || async {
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
                .run(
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
            tokio::time::sleep(cx.hold(4)).await;
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            let followed = follower.await.unwrap_or_default();
            suite
                .run(
                    "a client that followed the row: its last acknowledged write or delete of each key is what b2 holds (nothing overwritten by the copy, no delete undone)",
                    || async {
                        let d = dev::load_dev().map_err(|e| e.to_string())?;
                        let b2 = ctl.block_by_name("b2").await.map_err(|e| e.to_string())?;
                        let creds =
                            dev::dev_creds_on_block(&d, b2.id, &cx.target.bucket, "d_moved")
                                .map_err(|e| e.to_string())?;
                        let c = S3Client::new(&b2.endpoint, &cx.target.bucket, &creds);
                        let mut bad = Vec::new();
                        for (key, want) in &followed {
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
                        Ok(format!("{} keys", followed.len()))
                    },
                )
                .await;
            suite
                .run(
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
                .run(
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
                        Ok(format!("{} objects read back from b2", writes.len()))
                    },
                )
                .await;
            suite
                .run(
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
                .run(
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
            tokio::time::sleep(cx.hold(2)).await;
            let c = cx.target.client.clone();
            let prefix = "chaos/list-churn/";
            suite
                .run(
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
                            tokio::spawn(async move {
                                for i in 0..60 {
                                    let _ = send(
                                        &http,
                                        c.delete_object(now(), &format!("{prefix}k{:04}", i * 3)),
                                    )
                                    .await;
                                    let _ = send(
                                        &http,
                                        c.put_object(
                                            now(),
                                            &format!("{prefix}n{i:04}"),
                                            vec![9],
                                            "",
                                            vec![],
                                        ),
                                    )
                                    .await;
                                }
                            })
                        };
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
                        let _ = churn.await;
                        // keys never touched by the churn must all be there
                        let untouched = (0..200)
                            .filter(|i| i % 3 != 0)
                            .map(|i| format!("{prefix}k{i:04}"));
                        let gone: Vec<String> = untouched.filter(|k| !seen.contains(k)).collect();
                        expect(gone.is_empty(), format!("untouched keys missing: {gone:?}"))?;
                        Ok(format!("{pages} pages, {} keys seen", seen.len()))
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
            tokio::time::sleep(cx.hold(2)).await;
            // a follower dies under the PUT; the PUT goes to the leader itself, not through the
            // balancer, which could hand its connection to the very node killed
            let leader = dev.leader().await.unwrap_or_else(|| "n1".into());
            let follower = dev
                .followers(&leader)
                .into_iter()
                .next()
                .unwrap_or_else(|| "n2".into());
            let victim = dev.node(&follower).expect("node").clone();
            let receiver = dev.node(&leader).expect("node").clone();
            let c = cx
                .target
                .for_node(&format!("http://127.0.0.1:{}", receiver.s3));
            let revived = std::sync::atomic::AtomicBool::new(false);
            suite
                .run(
                    "a 150 MiB PUT with a follower killed 1 s in, then read back whole",
                    || async {
                        let body: Vec<u8> = (0..150u32 * 1024 * 1024)
                            .map(|i| (i.wrapping_mul(2654435761) >> 13) as u8)
                            .collect();
                        let want = blake3::hash(&body);
                        let killer = {
                            let v = victim.clone();
                            tokio::spawn(async move {
                                tokio::time::sleep(Duration::from_secs(1)).await;
                                dh::kill_node(&v, true);
                            })
                        };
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
                        let _ = killer.await;
                        let get = || async {
                            send(
                                &cx.target.http,
                                c.get_object((cx.target.now)(), "chaos/big.bin", None, vec![]),
                            )
                            .await
                            .map_err(|e| e.to_string())
                        };
                        if cx.v1 && r.0 == 503 {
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
                let _ = dh::restart_node(dev, &victim);
            }
            tokio::time::sleep(cx.hold(8)).await;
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
            tokio::time::sleep(cx.hold(2)).await;
            let c = cx.target.client.clone();
            // the killed leader, restarted after the check whatever it found
            let killed: std::sync::Mutex<Option<super::super::dev::DevNode>> =
                std::sync::Mutex::new(None);
            let revived = std::sync::atomic::AtomicBool::new(false);
            suite
                .run(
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
                        dh::kill_node(&leader, true);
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
                    let _ = dh::restart_node(dev, &leader);
                }
            }
            tokio::time::sleep(cx.hold(8)).await;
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
            tokio::time::sleep(cx.hold(2)).await;
            let Some(token_url) = cx.target.token_url.clone() else {
                // TESTREVIEW27 (chaos.rs:3046): a lockdown is the token server's; a target
                // without one tested nothing, which is no pass
                suite
                    .run("token server", || async {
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
            let creds_of = |v: &serde_json::Value| -> Option<azlin_proto::creds::Credentials> {
                Some(azlin_proto::creds::Credentials {
                    access_key_id: v["credentials"]["access_key_id"].as_str()?.to_string(),
                    secret_access_key: v["credentials"]["secret_access_key"].as_str()?.into(),
                    session_token: v["credentials"]["session_token"]
                        .as_str()
                        .unwrap_or_default()
                        .into(),
                    expires_at: v["credentials"]["expires_at"].as_i64().unwrap_or(0),
                })
            };
            suite
                .run("owner signs up, a second device joins, lockdown cuts the second device off, the owner reads on", || async {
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
                    let mut cut = false;
                    for _ in 0..40 {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        let r = send(&cx.target.http, mc.get_object((cx.target.now)(), "owner.txt", None, vec![])).await.map_err(|e| e.to_string())?;
                        if r.0 == 403 {
                            cut = true;
                            break;
                        }
                    }
                    expect(cut, "the second device still reads 40 s after the lockdown".into())?;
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
            tokio::time::sleep(cx.hold(3)).await;
            let n = dev.nodes[2].clone();
            suite
                .run(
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
            tokio::time::sleep(cx.hold(6)).await;
            suite
                .run("the balancer removed it", || async {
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
            let _ = dh::admin_post(&n, "/admin/undrain", json!({})).await;
            tokio::time::sleep(cx.hold(4)).await;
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
                .run("known scenario", || async {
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
            .run("token server", || async {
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
            suite.run("signup", || async { Err(e) }).await;
            return;
        }
    };
    if st != 200 {
        suite
            .run("signup", || async { Err(format!("signup {st} {v}")) })
            .await;
        return;
    }
    let id = v["drive"]["id"].as_str().unwrap_or("").to_string();
    let tok = v["drive_token"].as_str().unwrap_or("").to_string();
    let bucket = v["drive"]["bucket"].as_str().unwrap_or("").to_string();
    let creds = azlin_proto::creds::Credentials {
        access_key_id: v["credentials"]["access_key_id"]
            .as_str()
            .unwrap_or("")
            .into(),
        secret_access_key: v["credentials"]["secret_access_key"]
            .as_str()
            .unwrap_or("")
            .into(),
        session_token: v["credentials"]["session_token"]
            .as_str()
            .unwrap_or("")
            .into(),
        expires_at: v["credentials"]["expires_at"].as_i64().unwrap_or(0),
    };
    let c = azlin_proto::s3req::S3Client::new(&cx.target.endpoint, &bucket, &creds);
    let now = cx.target.now;
    let body = b"keep me for 14 days".to_vec();
    let mut as_of = 0;
    suite
        .run(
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
                for n in &cx.target.nodes {
                    let r = send(
                        &http,
                        cx.target.for_node(n).head_object(now(), "cooloff.bin"),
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
        .run(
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
        .run(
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
    suite
        .run(
            "no API purges early: only the clock past flag + purge windows does",
            || async {
                // the window is the bucket's retention (14 days min) + the 72 h flag; jump 16 days ahead on every node
                let jump = 16 * 86_400;
                for n in &cx.dev.nodes {
                    dh::set_fault(n, json!({"clock_offset": jump})).await?;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
                let mut out = None;
                for n in &cx.dev.nodes {
                    if let Ok(o) = dh::admin_post(n, "/admin/retention", json!({})).await {
                        out = Some(o);
                        break;
                    }
                }
                let out = out.ok_or("no node accepted the retention tick")?;
                // the restore must now find nothing to bring back
                let n = restore(id.clone(), tok.clone(), as_of).await?;
                let r = send(&http, c.get_object(now(), "cooloff.bin", None, vec![]))
                    .await
                    .map_err(|e| e.to_string())?;
                dh::clear_faults(&cx.dev).await;
                expect(
                    n == 0 && r.0 == 404,
                    format!("restored {n}, get {} after purge; tick {}", r.0, out.trim()),
                )?;
                Ok(format!("purged by time: {}", out.trim()))
            },
        )
        .await;
    dh::clear_faults(&cx.dev).await;
    let ledger = Arc::new(super::load::Ledger::default());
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
            allowed_errors: vec![],
            heal_to: 6,
            writes_wait: false,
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
    tokio::time::sleep(cx.hold(3)).await;
    let old = cx.target.client.clone();
    let before = gen_of(&old.access_key_id);
    let cfg = super::super::config::CtlConfig::load().unwrap_or_default();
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
            quota_bytes: 1_000_000_000,
            read_only: false,
            canary: false,
            created_at: azlin_proto::time::day_start(azinit::util::now()),
            deleted_at: None,
            retention_days: 14,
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
        .run(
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
        .run(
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
        .run(
            "credentials of the old generation still work in the overlap",
            || async {
                let st = put_with(cx, &old, "chaos/master-old.txt").await?;
                expect(st == 200, format!("put {st}"))?;
                Ok(format!("generation {before} accepted"))
            },
        )
        .await;
    suite
        .run("the token server mints the new generation", || async {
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
    let n1 = dev.nodes[0].clone();
    let trust = dh::admin_json(&n1, "/admin/status").await;
    let overlap = trust["master_trust"]["overlap_secs"].as_i64().unwrap_or(-1);
    let title = format!("after the overlap ({overlap} s) only the new generation works");
    suite
        .run(&title, || async {
            let why = format!("overlap {overlap} s: needs `dev up` by this azctl");
            expect((0..=300).contains(&overlap), why)?;
            let end = activated + overlap + 3;
            let wait = (end - azinit::util::now()).max(0) as u64;
            tokio::time::sleep(Duration::from_secs(wait)).await;
            let st = put_with(cx, &old, "chaos/master-old-late.txt").await?;
            let why = format!("old generation: put {st}");
            expect((400..500).contains(&st), why)?;
            let new = fresh.as_ref().map_err(|e| e.clone())?;
            let st = put_with(cx, new, "chaos/master-new-late.txt").await?;
            expect(st == 200, format!("new generation: put {st}"))?;
            let after = before + 1;
            Ok(format!("generation {before} refused, {after} accepted"))
        })
        .await;
    suite
        .run(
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
    let cfg = super::super::config::CtlConfig::load().unwrap_or_default();
    super::super::ops::Ops::new(cfg, dev::DEV_ENV.to_string())
}

/// §7.8 compaction: the leader folds and archives the raw events, and the archive reads back.
/// The burn-in gate on running nodes under load: every node reports its data disks' life, and a
/// burn-in (which overwrites a disk's free space) starts neither without the wipe confirmed by
/// the disk's serial or tag nor on a disk that holds data.
async fn burnin_gate(cx: &Ctx, suite: &mut Suite, m: usize) {
    let load = cx.load("burnin-gate");
    tokio::time::sleep(cx.hold(5)).await;
    let Some(n) = cx.dev.nodes.first().cloned() else {
        suite
            .run("a node to ask", || async { Err("no node".to_string()) })
            .await;
        return;
    };
    // the lifecycle loop's first look comes 15 s after start, then every minute in process mode
    let mut row = serde_json::Value::Null;
    for _ in 0..30 {
        let life = dh::admin_json(&n, "/admin/disks/life").await;
        if let Some(r) = life["disks"].as_array().and_then(|a| a.first()) {
            row = r.clone();
            break;
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
    let label = row["label"].as_str().unwrap_or_default().to_string();
    let tag = row["tag"].as_str().unwrap_or_default().to_string();
    suite
        .run(&format!("{} reports its disks' life", n.name), || async {
            expect(!label.is_empty(), format!("no disk rows: {row}"))?;
            Ok(format!("{label}: {}", row["lifecycle"]))
        })
        .await;
    suite
        .run(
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
        .run(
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
                        let _ = dh::admin_post(&n, "/admin/disks/burnin-abort", stop).await;
                        Err(format!("a burn-in started on a disk in use: {started}"))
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
    if let Some(n) = dev.nodes.first() {
        let _ = dh::set_fault(
            n,
            json!({"disk": "azlin-data1", "fault": {"fail_writes": true}}),
        )
        .await;
    }
    tokio::time::sleep(cx.hold(5)).await;
    dh::clear_faults(dev).await;
    let ledger = load.stop().await;
    tokio::time::sleep(Duration::from_secs(12)).await; // one heartbeat carries the events
    suite
        .run(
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
                let v: serde_json::Value = serde_json::from_str(&out).map_err(|e| e.to_string())?;
                expect(
                    v["events_folded"].as_u64().unwrap_or(0) > 0,
                    format!("nothing folded: {out}"),
                )?;
                expect(
                    v["archives"]
                        .as_array()
                        .map(|a| !a.is_empty())
                        .unwrap_or(false),
                    format!("no archive written: {out}"),
                )?;
                expect(
                    v["skipped"]
                        .as_array()
                        .map(|a| a.is_empty())
                        .unwrap_or(true),
                    format!("skipped: {out}"),
                )?;
                Ok(format!(
                    "{} folded, {} archived, {} deleted",
                    v["events_folded"], v["events_archived"], v["deleted_rows"]
                ))
            },
        )
        .await;
    suite
        .run(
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
                        .unwrap_or_default()
                ))
            },
        )
        .await;
    suite
        .run(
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
    let unresolvable = "http://b1.azlin-dns-test.invalid:9000";
    let c_bad = cx.target.for_node(unresolvable);
    suite
        .run(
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
        .run(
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
                let nodes = v["nodes"].as_array().cloned().unwrap_or_default();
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
        .run(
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
    let ledger = Arc::new(super::load::Ledger::default());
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
            allowed_errors: vec![],
            heal_to: 6,
            writes_wait: false,
        },
        &cx.res,
        suite,
    )
    .await;
}

/// The name the victim's control URL carries in `dns-outage`: only the fake DNS server knows it.
const OUTAGE_NAME: &str = "turso.dns-outage.test";

/// `control_fetched_at` and `dns` of a node's `/admin/status`.
async fn control_and_dns(n: &super::super::dev::DevNode) -> (i64, serde_json::Value) {
    let st = dh::admin_json(n, "/admin/status").await;
    (
        st["control_fetched_at"].as_i64().unwrap_or(0),
        st["dns"].clone(),
    )
}

/// Waits up to `secs` for a control poll after `after` (unix seconds) on `n`.
async fn polled_after(
    n: &super::super::dev::DevNode,
    after: i64,
    secs: u64,
) -> Result<serde_json::Value, String> {
    for _ in 0..secs {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let (fetched, dns) = control_and_dns(n).await;
        if fetched > after {
            return Ok(dns);
        }
    }
    let (fetched, dns) = control_and_dns(n).await;
    Err(format!(
        "no poll after {after} within {secs} s (last {fetched}); dns {dns}"
    ))
}

/// D36, the DNS fallbacks (AZINITREVIEW gap 1) in process mode: one node reaches Turso by a name only the
/// fake DNS server knows. Its primary resolver is a black hole: the fallback answers. Then every
/// resolver goes silent and sqld restarts (the pooled connection dies, the next one needs the
/// name): the last good answer serves. Then the node restarts while every resolver is silent: the
/// answer from `dns-cache.json` finds Turso. The node.toml is restored at the end.
async fn dns_outage(cx: &Ctx, suite: &mut Suite) {
    let dev = &cx.dev;
    if dev.dev.mode == "vms" {
        suite
            .run(
                "skipped in VM mode (the guest cannot reach the host's fake DNS server)",
                || async { Ok("skipped".into()) },
            )
            .await;
        return;
    }
    // a block's second node, so the others serve while it restarts; a server of the v1 store's
    // stage 0 is its whole cluster and is the one whose resolvers fail (store-dns-outage)
    let Some(victim) = dev.nodes.get(1).or(dev.nodes.first()).cloned() else {
        suite
            .run("a node", || async { Err("no node".into()) })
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
                .run("read the node.toml", || async move { Err(e) })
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
                .run("start the fake DNS server", || async move { Err(e) })
                .await;
            return;
        }
    };
    let hole = match super::fake_dns::BlackHole::bind() {
        Ok(h) => h,
        Err(e) => {
            let e = e.to_string();
            suite
                .run("bind the black hole", || async move { Err(e) })
                .await;
            return;
        }
    };
    let load = cx.load("dns-outage");
    tokio::time::sleep(cx.hold(3)).await;
    suite
        .run(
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
                toml.dev.dns_min_ttl_secs = Some(1);
                super::super::config::write_private(
                    std::path::Path::new(&toml_path),
                    toml.to_toml().as_bytes(),
                )
                .map_err(|e| e.to_string())?;
                dh::kill_node(&victim, true);
                tokio::time::sleep(Duration::from_secs(1)).await;
                let t0 = azinit::util::now();
                dh::restart_node(dev, &victim).map_err(|e| e.to_string())?;
                let st = polled_after(&victim, t0, 60).await?;
                let by_fallback = st["answered_by"]["plain fallback"].as_u64().unwrap_or(0);
                expect(by_fallback >= 1, format!("dns {st}"))?;
                expect(dns.answered() >= 1, "the fake DNS server was never asked".into())?;
                Ok(format!("{by_fallback} answer(s) from the fallback"))
            },
        )
        .await;
    suite
        .run(
            "every resolver silent and sqld restarted: the next connection uses the last good answer",
            || async {
                dns.set_answering(false);
                let t0 = azinit::util::now();
                dh::stop_sqld();
                tokio::time::sleep(Duration::from_secs(2)).await;
                dh::start_sqld().map_err(|e| e.to_string())?;
                let st = polled_after(&victim, t0 + 2, 60).await?;
                let stale = st["stale"].as_u64().unwrap_or(0);
                expect(stale >= 1, format!("polled without a stale answer: dns {st}"))?;
                Ok(format!("{stale} stale answer(s)"))
            },
        )
        .await;
    suite
        .run(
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
                let text = std::fs::read_to_string(&cache).unwrap_or_default();
                expect(
                    text.contains(OUTAGE_NAME),
                    format!("{}: {text}", cache.display()),
                )?;
                dh::kill_node(&victim, true);
                tokio::time::sleep(Duration::from_secs(1)).await;
                let t0 = azinit::util::now();
                dh::restart_node(dev, &victim).map_err(|e| e.to_string())?;
                let st = polled_after(&victim, t0, 90).await?;
                let stale = st["stale"].as_u64().unwrap_or(0);
                expect(stale >= 1, format!("dns {st}"))?;
                Ok("up from the cached answer".into())
            },
        )
        .await;
    suite
        .run("node.toml restored, the node restarted", || async {
            std::fs::write(&toml_path, &original).map_err(|e| e.to_string())?;
            dh::kill_node(&victim, true);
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
/// datacenters"; DECISIONS-2026-10-10: 4+2 over three, two pieces each).
async fn datacenter_loss(cx: &Ctx, suite: &mut Suite) {
    let dev = &cx.dev;
    let (k, m) = (dev.k as usize, dev.m as usize);
    let n = k + m;
    let mut nodes = dev.nodes.clone();
    nodes.sort_by_key(|x| x.slot);
    let load = cx.load("datacenter-loss");
    tokio::time::sleep(cx.hold(4)).await;
    // 1. round robin over ceil(n / m) datacenters: at most m pieces in each
    let spread = n.div_ceil(m.max(1)).max(1);
    let spread_dcs: Vec<String> = (0..n).map(|s| format!("dc-{}", s % spread + 1)).collect();
    suite
        .run(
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
        let deleted = ledger.deleted.lock().map(|d| d.clone()).unwrap_or_default();
        ledger
            .writes
            .lock()
            .map(|w| {
                w.iter()
                    .filter(|(key, _)| !deleted.contains(*key))
                    .map(|(key, r)| (key.clone(), r.blake3))
                    .collect()
            })
            .unwrap_or_default()
    };
    let before = snapshot(load.ledger.as_ref());
    let names = lost
        .iter()
        .map(|x| x.name.clone())
        .collect::<Vec<_>>()
        .join(", ");
    suite
        .run(&format!("dc-1 ({names}) loses power"), || async {
            for x in &lost {
                dh::kill_node(x, true);
            }
            Ok(format!("{} node(s) down", lost.len()))
        })
        .await;
    tokio::time::sleep(cx.hold(8)).await;
    suite
        .run(
            "every object acknowledged before the loss reads back with its bytes",
            || async {
                let mut bad = Vec::new();
                for (key, h) in before.iter().take(200) {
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
                expect(bad.is_empty(), format!("{bad:?}"))?;
                Ok(format!("{} objects", before.len().min(200)))
            },
        )
        .await;
    for x in &lost {
        if let Err(e) = dh::restart_node(dev, x) {
            say!("  restart {}: {e:#}", x.name);
        }
    }
    let healthy = invariants::wait_healthy(dev, Duration::from_secs(180)).await;
    suite
        .run("dc-1 back: every node healthy", || async {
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
    let mut claim_survives = true;
    suite
        .run(
            &format!("split {first}+{} over two datacenters: `block placement` says the block does NOT survive", n - first),
            || async {
                let p = tag_datacenters(cx, &nodes, &split_dcs).await?;
                expect(!p.survives_datacenter_loss, p.verdict.clone())?;
                Ok(p.verdict)
            },
        )
        .await;
    if let Ok(p) = tag_datacenters(cx, &nodes, &split_dcs).await {
        claim_survives = p.survives_datacenter_loss;
    }
    let lost_a: Vec<_> = nodes.iter().take(first).cloned().collect();
    let before = snapshot(load.ledger.as_ref());
    suite
        .run(&format!("dc-a ({first} node(s)) loses power"), || async {
            for x in &lost_a {
                dh::kill_node(x, true);
            }
            Ok("down".into())
        })
        .await;
    tokio::time::sleep(cx.hold(8)).await;
    suite
        .run(
            "reads fail while dc-a is down, as the claim says (the data is back with it)",
            || async {
                let Some((key, h)) = before.first() else {
                    return Ok("nothing written to read".into());
                };
                let r = reads_back(cx, key, &[*h]).await;
                expect(
                    r.is_err() || claim_survives,
                    format!("{key} read back with {first} of {n} pieces away: the claim was wrong"),
                )?;
                Ok(format!("{key}: {}", r.err().unwrap_or_default()))
            },
        )
        .await;
    for x in &lost_a {
        if let Err(e) = dh::restart_node(dev, x) {
            say!("  restart {}: {e:#}", x.name);
        }
    }
    // the tags go again: the other scenarios run untagged
    let none: Vec<String> = vec![String::new(); n];
    if let Err(e) = tag_datacenters(cx, &nodes, &none).await {
        say!("  datacenter tags stay: {e}");
    }
    tokio::time::sleep(cx.hold(6)).await;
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
    let passes = |v: &serde_json::Value| v["audit"]["passes"].as_u64().unwrap_or(0);
    let mut before = Vec::new();
    for n in &dev.nodes {
        let v = dh::admin_json(n, "/admin/status").await;
        before.push(passes(&v));
        dh::admin_post(n, "/admin/audit", json!({})).await?;
    }
    let deadline = std::time::Instant::now() + timeout;
    let mut out = Vec::new();
    for (n, p0) in dev.nodes.iter().zip(before) {
        loop {
            let v = dh::admin_json(n, "/admin/status").await;
            if passes(&v) > p0 && !v["audit"]["running"].as_bool().unwrap_or(true) {
                out.push((
                    n.name.clone(),
                    v["audit"]["last_absent"].as_u64().unwrap_or(0),
                ));
                break;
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
    Ok(out)
}

/// A client that follows the bucket's row (RC4): every 150 ms it overwrites or deletes one of 16 keys
/// under `prefix` on the block the row names at that moment. Returns the last acknowledged state of
/// each key (`None`: deleted) once `stop` is set.
fn follow_bucket(
    http: reqwest::Client,
    bucket: String,
    prefix: String,
    stop: Arc<std::sync::atomic::AtomicBool>,
) -> tokio::task::JoinHandle<std::collections::BTreeMap<String, Option<[u8; 32]>>> {
    tokio::spawn(async move {
        let mut state = std::collections::BTreeMap::new();
        let Ok(dj) = dev::load_dev() else {
            return state;
        };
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
            let blocks = ctl.blocks().await.unwrap_or_default();
            let Some(block) = row.and_then(|r| blocks.into_iter().find(|b| b.id == r.block_id))
            else {
                continue;
            };
            let Ok(creds) = dev::dev_creds_on_block(&dj, block.id, &bucket, "d_follow") else {
                continue;
            };
            let c = S3Client::new(&block.endpoint, &bucket, &creds);
            let now = azinit::util::now();
            if i.is_multiple_of(5) {
                if let Ok(r) = send(&http, c.delete_object(now, &key)).await {
                    if r.0 == 204 || r.0 == 200 {
                        state.insert(key, None);
                    }
                }
            } else {
                let body = format!("{key} {i}").into_bytes();
                let h = *blake3::hash(&body).as_bytes();
                if let Ok(r) = send(&http, c.put_object(now, &key, body, "", vec![])).await {
                    if r.0 == 200 {
                        state.insert(key, Some(h));
                    }
                }
            }
        }
        state
    })
}
