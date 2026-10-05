//! `azctl test chaos` (§16.4, D44): the fault catalogue in process mode, each scenario under the AzDrive
//! load, each ending with the invariant table I1-I9. `--random --minutes N --seed S` lets a nemesis pick
//! faults from the catalogue; `--replay S` reruns a schedule.

use std::sync::Arc;
use std::time::Duration;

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
}

impl Ctx {
    fn hold(&self, secs: u64) -> Duration {
        Duration::from_secs(if self.quick { secs.clamp(3, 8) } else { secs })
    }
    fn load(&self, name: &str) -> LoadGen {
        LoadGen::start(
            self.target.clone(),
            LoadOpts::default(),
            &format!("chaos/{name}/"),
        )
    }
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
        name: "lb-drain",
        about: "a draining node answers 503 with alternative endpoints and leaves the balancer",
        needs_proxy: false,
        quick: true,
    },
];

pub fn list() {
    println!("{:<22} {:<6} what", "scenario", "proxy");
    for s in CATALOGUE {
        println!(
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

async fn finish(cx: &Ctx, suite: &mut Suite, load: LoadGen, exp: Expect) {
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
pub const LOCAL_DISK_ONLY: &[&str] = &["corrupt-needle", "delete-meta-db", "delete-meta-and-log"];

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
                            let text = ops.status_text(None).await.map_err(|e| e.to_string())?;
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
                    "the daily report lists the node, the watcher sends no page",
                    || async {
                        let ops = ops.as_ref().map_err(|e| e.to_string())?;
                        let report = ops.report_text().await.map_err(|e| e.to_string())?;
                        expect(
                            report.contains("NODES DOWN NOW") && report.contains(&victim),
                            "report does not list the node".into(),
                        )?;
                        let w = ops.watch_once(true).await.map_err(|e| e.to_string())?;
                        expect(
                            w.opened.is_empty() && w.open.is_empty(),
                            format!("pages: {:?} {:?}", w.opened, w.open),
                        )?;
                        Ok("listed in the report; no page".into())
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
                    let mut tok = bad.session_token.clone().unwrap_or_default();
                    let i = tok.len() / 2;
                    let ch = if &tok[i..i + 1] == "A" { "B" } else { "A" };
                    tok.replace_range(i..i + 1, ch);
                    bad.session_token = Some(tok);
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
            let creds = dev::dev_creds_for(&cx.dev.dev, &cx.target.bucket, "d_revoke")
                .map_err(|e| e.to_string())
                .ok();
            suite
                .run("a revocation cuts the drive off within 30 s", || async {
                    let creds = creds.ok_or("creds")?;
                    let c = azlin_proto::s3req::S3Client::new(
                        &cx.target.endpoint,
                        &cx.target.bucket,
                        &creds,
                    );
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
                    expect(r.0 == 200, format!("before: {}", r.0))?;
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
            let cfg = super::super::config::CtlConfig::load().ok();
            suite
                .run(
                    "a test release signed with the dev key is published",
                    || async {
                        let cfg = cfg.as_ref().ok_or("no ctl config")?;
                        super::super::release::publish_test_release(
                            cfg, "dev", &ctl, &version, false,
                        )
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
            let cfg = super::super::config::CtlConfig::load().ok();
            let running = azlin_proto::version().to_string();
            suite
                .run(
                    "a release signed with an untrusted key is published",
                    || async {
                        let cfg = cfg.as_ref().ok_or("no ctl config")?;
                        super::super::release::publish_test_release(
                            cfg, "dev", &ctl, &version, true,
                        )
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
                        super::super::release::rollout(&ctl, &version, None, false, true, None)
                            .await
                            .map_err(|e| e.to_string())?;
                        tokio::time::sleep(Duration::from_secs(15)).await;
                        let st = ctl.statuses().await.map_err(|e| e.to_string())?;
                        let moved = st
                            .iter()
                            .filter(|s| s.release.as_deref() != Some(running.as_str()))
                            .count();
                        expect(moved == 0, format!("{moved} node(s) left {running}"))?;
                        let errs = ctl
                            .rows(
                                "select count(*) as n from node_events where kind = 'upgrade' and lower(level) like 'error%'",
                                vec![],
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                        let n: i64 = errs
                            .first()
                            .and_then(|r| r.get("n"))
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0);
                        expect(n >= 1, format!("{n} upgrade error events"))?;
                        ctl.client
                            .execute("update nodes set desired_release = null", vec![])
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
                    ctl.bucket_create(&bucket, &b, 1024 * 1024, false, 14)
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
                        .get(format!("http://127.0.0.1:{}/status", dev::LB_ADMIN_PORT))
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
        "compaction" => {
            compaction(cx, &mut suite).await;
        }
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

/// The ops view of the dev environment (`azctl status` etc. against the same Turso).
fn ops_for_dev() -> anyhow::Result<super::super::ops::Ops> {
    let cfg = super::super::config::CtlConfig::load().unwrap_or_default();
    super::super::ops::Ops::new(cfg, dev::DEV_ENV.to_string())
}

/// §7.8 compaction: the leader folds and archives the raw events, and the archive reads back.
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
                ops.logs(false, None, None, "30d", true)
                    .await
                    .map_err(|e| e.to_string())?;
                Ok("archive decoded".into())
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
        },
        &cx.res,
        suite,
    )
    .await;
}
