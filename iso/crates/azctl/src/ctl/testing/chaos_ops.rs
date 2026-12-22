//! Block scenarios of operating the fleet: a rollback to an older release (the floor that refuses
//! it, the signed permission that allows it) and a node restarted with a configuration it cannot
//! use. Each ends with the invariants, like the rest of the catalogue in `chaos.rs`.

use std::path::Path;
use std::time::{Duration, Instant};

use super::chaos::{finish, ops_for_dev, Ctx};
use super::dev_helpers as dh;
use super::invariants::Expect;
use super::Suite;
use crate::ctl::control::Ctl;
use crate::ctl::dev;
use crate::ctl::release;

fn expect(cond: bool, msg: String) -> Result<(), String> {
    if cond {
        Ok(())
    } else {
        Err(msg)
    }
}

/// Waits until every one of `nodes` nodes reports `version` and ready, at most `limit`.
async fn all_on(ctl: &Ctl, version: &str, nodes: usize, limit: Duration) -> Result<String, String> {
    let started = Instant::now();
    loop {
        let st = ctl.statuses().await.map_err(|e| format!("{e:#}"))?;
        let on = st
            .iter()
            .filter(|s| s.release.as_deref() == Some(version) && s.ready)
            .count();
        if on >= nodes {
            return Ok(format!(
                "{on} nodes on {version} after {} s",
                started.elapsed().as_secs()
            ));
        }
        if started.elapsed() > limit {
            let seen: Vec<String> = st
                .iter()
                .map(|s| {
                    format!(
                        "{}:{}{}",
                        s.node_id,
                        s.release.as_deref().unwrap_or("-"),
                        if s.ready { "" } else { " (not ready)" }
                    )
                })
                .collect();
            return Err(format!(
                "{on} of {nodes} on {version} after {} s: {seen:?}",
                limit.as_secs()
            ));
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// The newest node event's id: what a step's events are counted after.
async fn last_event(ctl: &Ctl) -> Result<i64, String> {
    ctl.rows("select coalesce(max(id), 0) as n from node_events", vec![])
        .await
        .map_err(|e| format!("{e:#}"))?
        .first()
        .and_then(|r| r.get("n"))
        .and_then(|v| v.parse::<i64>().ok())
        .ok_or_else(|| "node_events: no max(id)".to_string())
}

/// Waits until every one of `nodes` nodes logged, after event `after`, the upgrade error that
/// refuses `want` and names `floor` (the release it holds, which its refusal gives as the floor),
/// at most `limit`; fails at once when a node leaves `floor`. Each node's own refusal is the
/// condition, not a fixed sleep (TESTREVIEW27 chaos_ops.rs:90).
async fn each_refused(
    ctl: &Ctl,
    nodes: usize,
    want: &str,
    floor: &str,
    after: i64,
    limit: Duration,
) -> Result<usize, String> {
    let started = Instant::now();
    loop {
        let st = ctl.statuses().await.map_err(|e| format!("{e:#}"))?;
        let moved: Vec<String> = st
            .iter()
            .filter(|s| s.release.as_deref() != Some(floor))
            .map(|s| format!("{}:{:?}", s.node_id, s.release))
            .collect();
        expect(moved.is_empty(), format!("left {floor}: {moved:?}"))?;
        let said = ctl
            .rows(
                "select count(distinct node_id) as n from node_events where id > ? and kind = 'upgrade' and lower(level) like 'error%' and instr(message, ?) > 0 and instr(message, ?) > 0",
                azlin_proto::args![after, want, floor],
            )
            .await
            .map_err(|e| format!("{e:#}"))?
            .first()
            .and_then(|r| r.get("n"))
            .and_then(|v| v.parse::<usize>().ok())
            .ok_or_else(|| "node_events: no count".to_string())?;
        if said >= nodes {
            return Ok(said);
        }
        if started.elapsed() > limit {
            return Err(format!(
                "{said} of {nodes} nodes said within {} s why they refuse {want} (an upgrade error naming the floor {floor})",
                limit.as_secs()
            ));
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Every one of `nodes` nodes stays on `version` for `window`: checked every second, failing at
/// the first node that leaves it. A node that took a downgrade would leave within its upgrade
/// poll (2 s in dev), so the window spans several polls.
async fn stays_on(ctl: &Ctl, version: &str, nodes: usize, window: Duration) -> Result<(), String> {
    let started = Instant::now();
    while started.elapsed() < window {
        let st = ctl.statuses().await.map_err(|e| format!("{e:#}"))?;
        let on = st
            .iter()
            .filter(|s| s.release.as_deref() == Some(version))
            .count();
        expect(
            on >= nodes,
            format!(
                "{on} of {nodes} nodes on {version} after {} s",
                started.elapsed().as_secs()
            ),
        )?;
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    Ok(())
}

/// How many of `a`'s warnings say a node refused the downgrade permission (each node answers
/// `POST /admin/allow-downgrade` itself), for the reason `why` names (TESTREVIEW27
/// chaos_ops.rs:141): any error was counted before, so a forgery refused for a lost connection
/// passed as refused for its signature.
fn refusals(a: &crate::ctl::out::Action, why: &str) -> usize {
    a.warnings
        .iter()
        .filter(|w| w.contains("the downgrade was not allowed") && w.contains(why))
        .count()
}

/// Any refusal of the downgrade at all, whatever its reason.
fn any_refusals(a: &crate::ctl::out::Action) -> usize {
    refusals(a, "")
}

/// `release-rollback`: two ordered test releases roll out one after the other; `azctl rollback` to
/// the first is refused by every node without a downgrade permission (each node's floor is the
/// newer one), and with a forged one (signed by a key no node trusts, or signed for another
/// version), and done with one the release key signed.
pub async fn release_rollback(cx: &Ctx, suite: &mut Suite) {
    let dev = &cx.dev;
    let n = dev.nodes.len();
    let load = cx.load("release-rollback");
    tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(3))).await;
    let ctl = dev.ctl();
    let major = 1000 + azinit::util::now() % 100_000;
    let (old, new) = (format!("v{major}.1"), format!("v{major}.2"));
    for v in [&old, &new] {
        suite
            .run_text(
                &format!("{v} is published and rolls out to every node"),
                || async {
                    release::publish_test_image(&ctl, v, false)
                        .await
                        .map_err(|e| format!("{e:#}"))?;
                    release::rollout(&ctl, v, None, false, true, Some((90, 2)))
                        .await
                        .map_err(|e| format!("{e:#}"))?;
                    all_on(&ctl, v, n, Duration::from_secs(60)).await
                },
            )
            .await;
    }
    let ops = ops_for_dev();
    suite
        .run_text(
            &format!(
                "rollback to {old} without a permission: every node refuses it and stays on {new}"
            ),
            || async {
                let ops = ops.as_ref().map_err(|e| format!("{e:#}"))?;
                // a rollout of the newer release that never happened leaves every node on the
                // older one, which a refused rollback would then pass over (CHAOSBLOCK28)
                all_on(&ctl, &new, n, Duration::ZERO)
                    .await
                    .map_err(|e| format!("not every node runs {new} before the rollback: {e}"))?;
                let after = last_event(&ctl).await?;
                release::rollback(ops, &old, None, None, false, true)
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                // every node's own refusal, naming its floor, is what ends the wait
                let said =
                    each_refused(&ctl, n, &old, &new, after, Duration::from_secs(60)).await?;
                let st = ctl.statuses().await.map_err(|e| format!("{e:#}"))?;
                let moved: Vec<String> = st
                    .iter()
                    .filter(|s| s.release.as_deref() != Some(new.as_str()) || !s.ready)
                    .map(|s| format!("{}:{:?} ready {}", s.node_id, s.release, s.ready))
                    .collect();
                expect(moved.is_empty(), format!("left {new}: {moved:?}"))?;
                Ok(format!(
                    "{n} nodes stay on {new}; {said} nodes refused it naming the floor"
                ))
            },
        )
        .await;
    // TESTREVIEW27 chaos_ops.rs:90 (`downgrade_permission_forgeries_refused`)
    suite
        .run_text(
            &format!("rollback to {old} with forged downgrade permissions: every node refuses each and stays on {new}"),
            || async {
                let ops = ops.as_ref().map_err(|e| format!("{e:#}"))?;
                all_on(&ctl, &new, n, Duration::ZERO)
                    .await
                    .map_err(|e| format!("not every node runs {new} before the rollback: {e}"))?;
                let key = crate::ctl::relkey::run_key(&dev::state_dir())
                    .map_err(|e| format!("the run's release key: {e:#}"))?;
                let mut seed = [0u8; 32];
                azlin_proto::random_bytes(&mut seed);
                let stranger = azlin_proto::relkey::ReleaseKey::from_seed(
                    azlin_proto::relkey::Purpose::Test,
                    &seed,
                )?;
                let other = format!("v{major}.0");
                // each refused for its own reason, in the node's own words
                let forged = [
                    (
                        "signed by a key no node trusts".to_string(),
                        azlin_proto::release::sign_downgrade(&stranger, &old),
                        "bad signature".to_string(),
                    ),
                    (
                        format!("signed by the release key for {other}"),
                        azlin_proto::release::sign_downgrade(&key, &other),
                        format!("it is for {other}, not for {old}"),
                    ),
                ];
                let mut said = Vec::new();
                for (what, permission, why) in &forged {
                    let permission = Some(permission.as_str());
                    let a = release::rollback(ops, &old, None, permission, false, true)
                        .await
                        .map_err(|e| format!("{e:#}"))?;
                    let refused = refusals(&a, why);
                    expect(
                        refused == n,
                        format!(
                            "a permission {what}: {refused} of {n} nodes refused it: {:?}",
                            a.warnings
                        ),
                    )?;
                    said.push(format!("{what}: refused by {refused}"));
                }
                stays_on(&ctl, &new, n, Duration::from_secs(10)).await?;
                Ok(format!("{}; {n} nodes stay on {new}", said.join("; ")))
            },
        )
        .await;
    suite
        .run_text(
            &format!("rollback to {old} with a downgrade permission the release key signed: every node runs it"),
            || async {
                let ops = ops.as_ref().map_err(|e| format!("{e:#}"))?;
                let key = crate::ctl::relkey::run_key(&dev::state_dir())
                    .map_err(|e| format!("the run's release key: {e:#}"))?;
                let permission = azlin_proto::release::sign_downgrade(&key, &old);
                let a = release::rollback(ops, &old, None, Some(&permission), false, true)
                    .await
                    .map_err(|e| format!("{e:#}"))?;
                // the control of the forgeries above: their refusals were the nodes' answers,
                // not an admin port that answers nobody
                expect(
                    any_refusals(&a) == 0,
                    format!("a valid permission was refused: {:?}", a.warnings),
                )?;
                all_on(&ctl, &old, n, Duration::from_secs(120)).await
            },
        )
        .await;
    finish(
        cx,
        suite,
        load,
        Expect {
            nodes_down: 1,
            m: dev.m as usize,
            expect_serving: false,
            ..Default::default()
        },
    )
    .await;
}

/// Waits until a node's process is gone, at most `limit`.
async fn gone(n: &dev::DevNode, limit: Duration) -> bool {
    let started = Instant::now();
    while started.elapsed() < limit {
        if !dh::node_pid(n).map(dev::pid_alive).unwrap_or(false) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    false
}

/// What a node's log gained since `from` bytes; a log that cannot be read is an error, not an
/// empty log.
fn log_since(n: &dev::DevNode, from: u64) -> Result<String, String> {
    let path = Path::new(&n.dir).join("s3d.log");
    let text = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let tail = text
        .get(from as usize..)
        .ok_or_else(|| format!("{}: shorter than {from} bytes", path.display()))?;
    Ok(String::from_utf8_lossy(tail).to_string())
}

fn log_len(n: &dev::DevNode) -> u64 {
    std::fs::metadata(Path::new(&n.dir).join("s3d.log"))
        .map(|m| m.len())
        .unwrap_or(0)
}

/// `node.toml` with the lines of `keys` taken from `theirs`.
fn with_lines_of(mine: &str, theirs: &str, keys: &[&str]) -> String {
    let pick = |l: &str| {
        keys.iter()
            .any(|k| l.trim_start().starts_with(&format!("{k} =")))
    };
    let take: Vec<&str> = theirs.lines().filter(|l| pick(l)).collect();
    let mut out = Vec::new();
    for l in mine.lines() {
        if pick(l) {
            continue;
        }
        out.push(l.to_string());
    }
    // top-level keys go before the first table
    let at = out
        .iter()
        .position(|l| l.trim_start().starts_with('['))
        .unwrap_or(out.len());
    for (i, l) in take.iter().enumerate() {
        out.insert(at + i, l.to_string());
    }
    out.join("\n") + "\n"
}

/// `bad-config`: a follower is restarted with a `node.toml` it cannot use, twice: one cut in half,
/// one that carries another node's id and seed (a file copied from another server). It never
/// serves under the wrong identity, says why, and the block goes on; the right file brings it back.
pub async fn bad_config(cx: &Ctx, suite: &mut Suite) {
    let dev = &cx.dev;
    let load = cx.load("bad-config");
    tokio::time::sleep(cx.hold(azlin_proto::units::Secs::new(4))).await;
    let leader = dev.leader().await.unwrap_or_else(|| "n1".into());
    let followers = dev.followers(&leader);
    let (Some(victim), Some(other)) = (
        followers.first().and_then(|f| dev.node(f)).cloned(),
        dev.node(followers.get(1).unwrap_or(&leader)).cloned(),
    ) else {
        suite.add(
            "two nodes besides the leader",
            Instant::now(),
            Err("too few nodes".into()),
        );
        return;
    };
    let toml_path = Path::new(&victim.dir).join("node.toml");
    let (Ok(original), Ok(theirs)) = (
        std::fs::read_to_string(&toml_path),
        std::fs::read_to_string(Path::new(&other.dir).join("node.toml")),
    ) else {
        suite.add(
            "the nodes' node.toml",
            Instant::now(),
            Err("unreadable".into()),
        );
        return;
    };
    suite
        .run_text(
            &format!(
                "{}'s node.toml cut in half: it does not start and its log names the file",
                victim.name
            ),
            || async {
                dh::kill_node(&victim, false)?;
                expect(
                    gone(&victim, Duration::from_secs(60)).await,
                    "it did not stop".into(),
                )?;
                let half = original.get(..original.len() / 2).unwrap_or_default();
                std::fs::write(&toml_path, format!("{half}\n[[[\n")).map_err(|e| e.to_string())?;
                let from = log_len(&victim);
                dh::restart_node(dev, &victim).map_err(|e| format!("{e:#}"))?;
                expect(
                    gone(&victim, Duration::from_secs(20)).await,
                    "it runs on a node.toml that does not parse".into(),
                )?;
                let log = log_since(&victim, from)?;
                expect(
                    log.contains("node.toml"),
                    format!(
                        "its log does not name node.toml: {}",
                        super::truncate(&log, 300)
                    ),
                )?;
                Ok("refused to start".into())
            },
        )
        .await;
    suite
        .run_text(
            &format!(
                "{}'s node.toml with {}'s node_id and seed: it never serves as {}",
                victim.name, other.name, other.name
            ),
            || async {
                let mixed = with_lines_of(&original, &theirs, &["node_id", "seed"]);
                std::fs::write(&toml_path, mixed).map_err(|e| e.to_string())?;
                let from = log_len(&victim);
                dh::restart_node(dev, &victim).map_err(|e| format!("{e:#}"))?;
                tokio::time::sleep(Duration::from_secs(20)).await;
                let alive = dh::node_pid(&victim).map(dev::pid_alive).unwrap_or(false);
                // a node that does not answer is not ready either
                let ready = dh::node_status(&victim).await.is_ok_and(|st| st.ready);
                let theirs_ok =
                    crate::ctl::ops::dev_admin_wait(&other, Duration::from_secs(5), true).await;
                expect(theirs_ok, format!("{} is not healthy any more", other.name))?;
                expect(
                    !(alive && ready),
                    format!("it runs and reports ready under {}'s identity", other.name),
                )?;
                // TESTREVIEW27 chaos_ops.rs:281 (wrong_identity_never_serves): "not ready" was
                // the only proof, and an admin port that did not answer read as it. Its own S3
                // port serves nothing (closed, refused or an error, never an object's answer),
                // and the other node still holds its id
                let probe = cx
                    .target
                    .for_node(&format!("http://127.0.0.1:{}", victim.s3))
                    .get_object((cx.target.now)(), "chaos/wrong-identity", None, vec![]);
                if let Ok((st, _, _)) = super::send(&cx.target.http, probe).await {
                    expect(
                        !((200..300).contains(&st) || st == 404),
                        format!("its S3 port answers {st} under {}'s identity", other.name),
                    )?;
                }
                let theirs = dh::node_status(&other).await?;
                expect(
                    i64::try_from(theirs.node_id).ok() == Some(other.id),
                    format!(
                        "{} reports node id {}, not {}",
                        other.name, theirs.node_id, other.id
                    ),
                )?;
                let log = log_since(&victim, from)?;
                Ok(if alive {
                    format!("runs, not ready: {}", super::truncate(&log, 200))
                } else {
                    format!("refused to start: {}", super::truncate(&log, 200))
                })
            },
        )
        .await;
    suite
        .run_text(
            &format!("{} on its own node.toml again: it rejoins", victim.name),
            || async {
                // it may have refused to start on the mixed identity: then nothing runs to kill
                if let Err(e) = dh::kill_node(&victim, true) {
                    say!("  {e}");
                }
                let _ = gone(&victim, Duration::from_secs(30)).await;
                std::fs::write(&toml_path, &original).map_err(|e| e.to_string())?;
                dh::restart_node(dev, &victim).map_err(|e| format!("{e:#}"))?;
                expect(
                    crate::ctl::ops::dev_admin_wait(&victim, Duration::from_secs(90), true).await,
                    "not healthy within 90 s".into(),
                )?;
                Ok("healthy".into())
            },
        )
        .await;
    finish(
        cx,
        suite,
        load,
        Expect {
            nodes_down: 1,
            m: dev.m as usize,
            ..Default::default()
        },
    )
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_nodes_identity_replaces_only_the_named_lines() {
        let mine = "node_id = 2\nseed = \"base64:bW\"\ncontrol_url = \"x\"\n\n[ports]\ns3 = 9002\n";
        let theirs =
            "node_id = 1\nseed = \"base64:dGg\"\ncontrol_url = \"y\"\n\n[ports]\ns3 = 9001\n";
        let mixed = with_lines_of(mine, theirs, &["node_id", "seed"]);
        assert!(mixed.contains("node_id = 1\n"), "{mixed}");
        assert!(mixed.contains("seed = \"base64:dGg\"\n"), "{mixed}");
        assert!(mixed.contains("control_url = \"x\"\n"), "{mixed}");
        assert!(mixed.contains("s3 = 9002\n"), "{mixed}");
        assert!(!mixed.contains("node_id = 2"), "{mixed}");
        let first_table = mixed.find("[ports]").unwrap();
        assert!(mixed.find("node_id = 1").unwrap() < first_table);
    }
}
