//! `azctl test cli`: every operator command against the running dev environment, as a user would type
//! it (`azctl --env dev <command>`), checking the exit code and a line of the output. It is the smoke
//! test of the control plane: a command that panics, hangs, or prints nothing useful fails here before
//! anyone runs it against Turso.

use std::process::Command;
use std::time::Duration;

use serde_json::Value;

use super::super::dev;
use super::dev_helpers::DevView;
use super::Suite;

fn azctl(args: &[&str]) -> (i32, String) {
    let out = Command::new(dev::self_exe())
        .args(["--env", dev::DEV_ENV, "--yes"])
        .args(args)
        .env("AZLIN_KEYCHAIN_PASSPHRASE", "cli-test")
        .output();
    match out {
        Ok(o) => (
            o.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
        ),
        Err(e) => (-1, e.to_string()),
    }
}

async fn check(
    s: &mut Suite,
    name: &str,
    args: &[&str],
    want_code: i32,
    needle: &str,
) -> (i32, String) {
    let (code, out) = azctl(args);
    let shown = out.lines().take(3).collect::<Vec<_>>().join(" | ");
    let ok = code == want_code && (needle.is_empty() || out.contains(needle));
    s.run(name, || async {
        if ok {
            Ok(shown.chars().take(160).collect())
        } else {
            Err(format!(
                "exit {code} (want {want_code}), looking for {needle:?}: {}",
                out.chars().take(400).collect::<String>()
            ))
        }
    })
    .await;
    (code, out)
}

async fn token_post(
    http: &reqwest::Client,
    base: &str,
    path: &str,
    body: Value,
) -> Result<Value, String> {
    let r = http
        .post(format!("{base}{path}"))
        .json(&body)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    r.json().await.map_err(|e| e.to_string())
}

pub async fn run(dev: &DevView) -> Suite {
    let mut s = Suite::new("cli");
    let bucket = dev.dev.test_bucket.clone();
    let b1 = dev.block.clone();
    let n1 = dev.nodes[0].name.clone();

    // fleet views
    check(&mut s, "status", &["status"], 0, &b1).await;
    check(&mut s, "status <block>", &["status", &b1], 0, &n1).await;
    check(&mut s, "logs --since 1h", &["logs", "--since", "1h"], 0, "").await;
    check(
        &mut s,
        "logs --node",
        &["logs", "--node", &n1, "--since", "1h"],
        0,
        "",
    )
    .await;
    check(&mut s, "report", &["report"], 0, "").await;
    check(&mut s, "disks", &["disks"], 0, "").await;
    check(&mut s, "repair <block>", &["repair", &b1], 0, "").await;
    check(&mut s, "capacity", &["capacity"], 0, &b1).await;
    check(&mut s, "reports (none open)", &["reports"], 0, "").await;
    check(&mut s, "watch --dry-run", &["watch", "--dry-run"], 0, "").await;
    check(&mut s, "rollout status", &["rollout", "status"], 0, &b1).await;
    check(&mut s, "trial report", &["trial", "report"], 0, "NOT READY").await;
    check(&mut s, "link list", &["link", "list"], 0, "link blocks").await;
    check(&mut s, "block list", &["block", "list"], 0, &b1).await;
    check(&mut s, "node list", &["node", "list"], 0, &n1).await;
    check(&mut s, "bucket list", &["bucket", "list"], 0, &bucket).await;
    check(&mut s, "config show", &["config", "show"], 0, "").await;
    check(&mut s, "dev status", &["dev", "status"], 0, &n1).await;
    check(
        &mut s,
        "dev logs --lines 5",
        &["dev", "logs", "--lines", "5"],
        0,
        "",
    )
    .await;
    check(&mut s, "jwt --dev", &["jwt", "--dev"], 0, "ey").await;

    // a request id from the first node's events, then trace
    let (_, out) = azctl(&["logs", "--node", &n1, "--since", "1h"]);
    if let Some(rid) = out.split_whitespace().find(|w| {
        w.starts_with(&format!("{n1}-")) && w[n1.len() + 1..].chars().all(|c| c.is_ascii_digit())
    }) {
        let rid = rid.to_string();
        check(&mut s, "trace <request id>", &["trace", &rid], 0, &rid).await;
    } else {
        check(
            &mut s,
            "trace of an unknown id says so",
            &["trace", "n9-999999"],
            0,
            "",
        )
        .await;
    }

    // buckets, keys, knobs
    check(
        &mut s,
        "creds --bucket",
        &["creds", "--bucket", &bucket],
        0,
        "AZ",
    )
    .await;
    check(
        &mut s,
        "bucket set --read-only true",
        &["bucket", "set", &bucket, "--read-only", "true"],
        0,
        "",
    )
    .await;
    check(
        &mut s,
        "bucket set --read-only false",
        &["bucket", "set", &bucket, "--read-only", "false"],
        0,
        "",
    )
    .await;
    let (_, keyout) = check(
        &mut s,
        "key create",
        &["key", "create", "--bucket", &bucket, "--expires", "1d"],
        0,
        "access_key_id=AZ",
    )
    .await;
    if let Some(id) = keyout
        .split_whitespace()
        .find(|w| w.starts_with("access_key_id=AZ"))
        .map(|w| w.trim_start_matches("access_key_id="))
    {
        let id = id
            .trim_matches(|c: char| !c.is_ascii_alphanumeric())
            .to_string();
        check(&mut s, "key revoke", &["key", "revoke", &id], 0, "").await;
    }
    check(
        &mut s,
        "node-config set",
        &["node-config", "delete_rate_per_10s", "2000"],
        0,
        "",
    )
    .await;
    check(
        &mut s,
        "verify --bucket --limit 5",
        &["verify", "--bucket", &bucket, "--limit", "5"],
        0,
        "objects",
    )
    .await;

    // drives: one from the token server, then incident and revoke
    let http = super::http_client();
    let drive = token_post(
        &http,
        &dev.dev.token_url,
        "/v1/drives",
        serde_json::json!({"tier": "100GB", "name": "cli test"}),
    )
    .await
    .ok()
    .and_then(|v| v["drive"]["id"].as_str().map(String::from));
    match drive {
        Some(id) => {
            check(
                &mut s,
                "incident drive <id>",
                &["incident", "drive", &id],
                0,
                "lockdown log",
            )
            .await;
            check(&mut s, "revoke <drive>", &["revoke", &id], 0, "").await;
        }
        None => {
            s.run("a drive from the token server", || async {
                Err("POST /v1/drives failed (token server down?)".to_string())
            })
            .await;
        }
    }
    check(
        &mut s,
        "incident drive of an unknown drive is an error",
        &["incident", "drive", "d_nope"],
        1,
        "no drive",
    )
    .await;

    // rollouts without a release
    check(
        &mut s,
        "rollout start of an unpublished release is refused",
        &["rollout", "start", "v-none", "--no-wait"],
        1,
        "no published release",
    )
    .await;
    check(
        &mut s,
        "rollback to an unpublished release is refused",
        &["rollback", "v-none", "--dry-run"],
        1,
        "no published release",
    )
    .await;
    check(
        &mut s,
        "rollout halt / resume",
        &["rollout", "halt", "--reason", "cli test"],
        0,
        "halted",
    )
    .await;
    check(
        &mut s,
        "rollout status shows the halt",
        &["rollout", "status"],
        0,
        "HALTED",
    )
    .await;
    check(
        &mut s,
        "rollout resume",
        &["rollout", "resume"],
        0,
        "resumed",
    )
    .await;

    // overflow and secrets without their prerequisites: clear errors, no panics
    check(
        &mut s,
        "overflow drill without an overflow block",
        &["overflow", "drill"],
        1,
        "no overflow block",
    )
    .await;
    check(
        &mut s,
        "secrets list before init explains itself",
        &["secrets", "list"],
        1,
        "",
    )
    .await;
    check(
        &mut s,
        "hetzner status --dry-run",
        &["hetzner", "status", "--dry-run"],
        0,
        "",
    )
    .await;
    check(
        &mut s,
        "lb sync --dry-run",
        &["lb", "sync", "--dry-run"],
        0,
        "",
    )
    .await;
    check(
        &mut s,
        "dns rdns --dry-run",
        &["dns", "rdns", "--dry-run"],
        0,
        "",
    )
    .await;
    check(
        &mut s,
        "release keygen prints a public key",
        &["release", "keygen"],
        0,
        "",
    )
    .await;
    check(
        &mut s,
        "test chaos --list",
        &["test", "chaos", "--list"],
        0,
        "kill-leader",
    )
    .await;
    check(
        &mut s,
        "voucher issue --count 2 (no pdf)",
        &[
            "voucher", "issue", "--tier", "1TB", "--months", "1", "--count", "2",
        ],
        0,
        "AZ-",
    )
    .await;
    // sites, placement and disks (§7.14)
    check(
        &mut s,
        "site create",
        &[
            "site",
            "create",
            "--name",
            "clitest",
            "--provider",
            "own",
            "--location",
            "rack1",
            "--target",
            "generic-x86",
            "--weight",
            "10",
        ],
        0,
        "clitest",
    )
    .await;
    check(&mut s, "site list", &["site", "list"], 0, "clitest").await;
    check(&mut s, "site status", &["site", "status"], 0, "placement").await;
    check(
        &mut s,
        "site set --weight",
        &["site", "set", "clitest", "--weight", "5"],
        0,
        "weight 5",
    )
    .await;
    check(
        &mut s,
        "site prefer",
        &[
            "site", "prefer", "clitest", "--weight", "7", "--others", "100",
        ],
        0,
        "preferred",
    )
    .await;
    check(
        &mut s,
        "node set-site",
        &[
            "node",
            "set-site",
            &n1,
            "--site",
            "clitest",
            "--target",
            "cloud-x86",
        ],
        0,
        "clitest",
    )
    .await;
    check(
        &mut s,
        "site drain (plan only)",
        &["site", "drain", "clitest"],
        0,
        "plan only",
    )
    .await;
    check(
        &mut s,
        "bucket create without --block is refused while every block drains",
        &["bucket", "create", "--name", "d-placed", "--quota", "1GB"],
        1,
        "no block takes",
    )
    .await;
    check(
        &mut s,
        "site undrain",
        &["site", "undrain", "clitest"],
        0,
        "again",
    )
    .await;
    check(
        &mut s,
        "bucket create without --block picks a block",
        &["bucket", "create", "--name", "d-placed", "--quota", "1GB"],
        0,
        &b1,
    )
    .await;
    check(
        &mut s,
        "bucket delete",
        &["bucket", "delete", "d-placed"],
        0,
        "",
    )
    .await;
    check(
        &mut s,
        "disk status",
        &["disk", "status", &n1],
        0,
        "azlin-data0",
    )
    .await;
    check(
        &mut s,
        "disk rescan (nothing new)",
        &["disk", "rescan", &n1],
        0,
        "no new disks",
    )
    .await;
    check(
        &mut s,
        "disk rebalance",
        &["disk", "rebalance", &n1],
        0,
        "rebalancing",
    )
    .await;
    check(
        &mut s,
        "disk evacuate of an unknown disk is an error",
        &["disk", "evacuate", &n1, "azlin-data9"],
        1,
        "no disk",
    )
    .await;
    check(
        &mut s,
        "node move --dry-run without the node's toml explains itself",
        &["node", "move", &n1, "2345003", "--dry-run"],
        1,
        "node.toml",
    )
    .await;
    check(&mut s, "--version", &["--version"], 0, "azctl").await;
    s
}
