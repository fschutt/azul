//! `azctl test cli`: every operator command against the running dev environment, as a user would type
//! it (`azctl --env dev <command>`), checking the exit code and a line of the output: the block
//! store's on a block environment, the storage v1 commands on a stage 0 one ([`run_stage0`]). It is the smoke
//! test of the control plane: a command that panics, hangs, or prints nothing useful fails here before
//! anyone runs it against Turso. Then the machine mode the AzCtl GUI drives (`--json`,
//! iso/docs/AZCTL-JSON.md): every read document, the plans, the error kinds; and the local
//! environment for testing apps (`cli_dev.rs`).

use std::time::Duration;

use serde_json::{json, Value};

use super::super::dev;
use super::dev_helpers::DevView;
use super::purchase::with_price;
use super::Suite;

/// `azctl --env dev --yes <args>`: the exit code and both streams. The command reads the
/// environment's own keychain (its file, under the dev passphrase), as the operator's would.
fn azctl(args: &[&str]) -> (i32, String) {
    let out = crate::ctx::self_command()
        .args(["--env", dev::DEV_ENV, "--yes"])
        .args(args)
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
    s.run_text(name, || async {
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

async fn token_get(http: &reqwest::Client, base: &str, path: &str) -> Result<Value, String> {
    let r = http
        .get(format!("{base}{path}"))
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    r.json().await.map_err(|e| e.to_string())
}

/// `azctl --env dev --json <args>` (no `--yes`): the exit code, stdout as one JSON document (`Null`
/// when it is not one), and both streams for the failure message.
fn azctl_json(args: &[&str]) -> (i32, Value, String) {
    let out = crate::ctx::self_command()
        .args(["--env", dev::DEV_ENV, "--json"])
        .args(args)
        .output();
    match out {
        Ok(o) => {
            let stdout = String::from_utf8_lossy(&o.stdout).to_string();
            let v = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
            (
                o.status.code().unwrap_or(-1),
                v,
                format!("{stdout}{}", String::from_utf8_lossy(&o.stderr)),
            )
        }
        Err(e) => (-1, Value::Null, e.to_string()),
    }
}

/// A `--json` command answers one document of contract 1, with exit `want_code`; `check` looks at it.
async fn check_json(
    s: &mut Suite,
    name: &str,
    args: &[&str],
    want_code: i32,
    check: impl FnOnce(&Value) -> Result<String, String>,
) -> Value {
    let (code, v, raw) = azctl_json(args);
    let verdict = if v.is_null() {
        Err(format!(
            "exit {code}: stdout is not one JSON document: {}",
            raw.chars().take(400).collect::<String>()
        ))
    } else if v["contract"] != 1 {
        Err(format!("contract {} in {v}", v["contract"]))
    } else if code != want_code {
        Err(format!(
            "exit {code} (want {want_code}): {}",
            v.to_string().chars().take(400).collect::<String>()
        ))
    } else {
        check(&v)
    };
    s.run_text(name, || async { verdict }).await;
    v
}

fn no_error(v: &Value) -> Result<(), String> {
    match v.get("error") {
        Some(e) => Err(format!("an error document: {e}")),
        None => Ok(()),
    }
}

fn is_array(v: &Value, key: &str) -> Result<usize, String> {
    v[key].as_array().map(|a| a.len()).ok_or_else(|| {
        format!(
            "no array {key} in {}",
            v.to_string().chars().take(300).collect::<String>()
        )
    })
}

/// The machine mode (iso/docs/AZCTL-JSON.md) against the dev environment: every read document, the
/// plans, the error kinds.
async fn json_mode(s: &mut Suite, dev: &DevView) {
    let b1 = dev.block.clone();
    let n1 = dev.nodes[0].name.clone();
    let bucket = dev.dev.test_bucket.clone();
    check_json(s, "--json status", &["status"], 0, |v| {
        no_error(v)?;
        let n = v["blocks"][0]["nodes"]
            .as_array()
            .map(|a| a.len())
            .unwrap_or(0);
        if n == 0 || !v["blocks"][0]["health"].is_string() {
            return Err(format!("{v}"));
        }
        Ok(format!("{n} nodes, {}", v["blocks"][0]["health"]))
    })
    .await;
    check_json(
        s,
        "--json status <block> has each node's open S3 connections",
        &["status", &b1],
        0,
        |v| {
            no_error(v)?;
            let live = &v["blocks"][0]["nodes"][0]["live"];
            if !live["s3_connections"].is_i64() {
                return Err(format!("live: {live}"));
            }
            Ok(format!("s3_connections {}", live["s3_connections"]))
        },
    )
    .await;
    check_json(s, "--json connections", &["connections"], 0, |v| {
        no_error(v)?;
        if v["lb"]["source"] != "dev-lb" || !v["lb"]["connections"].is_i64() {
            return Err(format!("lb: {}", v["lb"]));
        }
        if !v["nodes"][0]["s3_connections"].is_i64() || !v["s3_connections"].is_i64() {
            return Err(format!("nodes: {}", v["nodes"]));
        }
        Ok(format!(
            "{} drives, {} devices, {} S3 connections, lb {}",
            v["drives"]["total"],
            v["devices"]["total"],
            v["s3_connections"],
            v["lb"]["connections"]
        ))
    })
    .await;
    check_json(s, "--json capacity", &["capacity"], 0, |v| {
        no_error(v)?;
        if v["thresholds"]["order"] != 0.5 {
            return Err(format!("thresholds {}", v["thresholds"]));
        }
        Ok(format!("{} blocks", is_array(v, "blocks")?))
    })
    .await;
    check_json(
        s,
        "--json logs --since 1h",
        &["logs", "--since", "1h"],
        0,
        |v| {
            no_error(v)?;
            Ok(format!("{} events", is_array(v, "events")?))
        },
    )
    .await;
    check_json(
        s,
        "--json logs --node has the live ring",
        &["logs", "--node", &n1, "--since", "1h"],
        0,
        |v| {
            no_error(v)?;
            if v["ring"]["node"] != n1.as_str() {
                return Err(format!("ring: {}", v["ring"]));
            }
            Ok(format!(
                "{} ring lines",
                v["ring"]["lines"].as_array().map(|a| a.len()).unwrap_or(0)
            ))
        },
    )
    .await;
    for (name, args, key) in [
        ("--json disks", vec!["disks"], "disks"),
        ("--json rollout status", vec!["rollout", "status"], "blocks"),
        ("--json reports", vec!["reports"], "reports"),
        (
            "--json incident list",
            vec!["incident", "list"],
            "lockdowns",
        ),
        ("--json link list", vec!["link", "list"], "blocks"),
        ("--json voucher list", vec!["voucher", "list"], "vouchers"),
        ("--json trial report", vec!["trial", "report"], "items"),
        ("--json node list", vec!["node", "list"], "nodes"),
        ("--json block list", vec!["block", "list"], "blocks"),
        ("--json bucket list", vec!["bucket", "list"], "buckets"),
        ("--json dev status", vec!["dev", "status"], "nodes"),
        (
            "--json providers types",
            vec!["providers", "types"],
            "types",
        ),
        (
            "--json providers list",
            vec!["providers", "list"],
            "providers",
        ),
        (
            "--json providers status --dry-run",
            vec!["providers", "status", "--dry-run"],
            "providers",
        ),
    ] {
        check_json(s, name, &args, 0, |v| {
            no_error(v)?;
            Ok(format!("{} {key}", is_array(v, key)?))
        })
        .await;
    }
    check_json(s, "--json report", &["report"], 0, |v| {
        no_error(v)?;
        v["date"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| format!("{v}"))
    })
    .await;
    check_json(
        s,
        "--json config show names the dev environment",
        &["config", "show"],
        0,
        |v| {
            no_error(v)?;
            let env = v["effective"]["env"]
                .as_str()
                .ok_or_else(|| format!("no effective.env: {v}"))?;
            if !crate::ctl::env::Env::of(env).is_dev()
                || !v["dev"]["running"].as_bool().unwrap_or(false)
            {
                return Err(format!("{v}"));
            }
            Ok(format!("turso {}", v["effective"]["turso_url"]))
        },
    )
    .await;
    check_json(
        s,
        "--json secrets status in dev",
        &["secrets", "status"],
        0,
        |v| {
            no_error(v)?;
            if v["token_master"]["present"] != true {
                return Err(format!("{}", v["token_master"]));
            }
            Ok(format!(
                "{} blocks with sealed secrets",
                is_array(v, "block_secrets")?
            ))
        },
    )
    .await;
    check_json(
        s,
        "--json net --no-ping reaches every node",
        &["net", "--no-ping"],
        0,
        |v| {
            no_error(v)?;
            is_array(v, "nodes")?;
            let nodes = v["nodes"].as_array().cloned().ok_or("no nodes")?;
            if nodes.is_empty()
                || nodes
                    .iter()
                    .any(|n| n["tcp"]["ok"] != true || n["health"]["ok"] != true)
            {
                return Err(format!("{}", v["nodes"]));
            }
            Ok(format!("{} nodes reachable", nodes.len()))
        },
    )
    .await;
    check_json(
        s,
        "--json selftest --nodes: put, read back through every node, delete",
        &["selftest", "--size", "64KB", "--nodes"],
        0,
        |v| {
            no_error(v)?;
            if v["ok"] != true {
                return Err(format!("{v}"));
            }
            Ok(format!("{} targets ok", is_array(v, "targets")?))
        },
    )
    .await;
    check_json(
        s,
        "--json speed",
        &["speed", "--size", "256KB", "--count", "2"],
        0,
        |v| {
            no_error(v)?;
            let r = &v["results"][0];
            if r["ok"] != true || r["upload_bytes_per_sec"].as_f64().unwrap_or(0.0) <= 0.0 {
                return Err(format!("{r}"));
            }
            Ok(format!(
                "up {:.0} B/s, down {:.0} B/s",
                r["upload_bytes_per_sec"].as_f64().unwrap_or(0.0),
                r["download_bytes_per_sec"].as_f64().unwrap_or(0.0)
            ))
        },
    )
    .await;
    check_json(
        s,
        "--json verify --bucket --limit 3",
        &["verify", "--bucket", &bucket, "--limit", "3"],
        0,
        |v| {
            no_error(v)?;
            Ok(format!("ok {}", v["ok"]))
        },
    )
    .await;

    // a provider whose type orders servers, as `providers add` takes it: every required field
    // from the type's schema (the dev environment answers its calls from the recorded fixtures)
    let ordering = super::super::providers::schema::types()
        .into_iter()
        .find(|t| {
            t.can(super::super::providers::Capability::Order)
                && t.can(super::super::providers::Capability::Servers)
        });
    if let Some(t) = ordering {
        let mut add: Vec<String> = ["providers", "add", "dedicated", "--type", t.id]
            .iter()
            .map(|w| w.to_string())
            .collect();
        for f in t
            .fields
            .iter()
            .filter(|f| f.required && f.default.is_none())
        {
            let value = match f.kind {
                super::super::providers::schema::FieldKind::Secret => "suite-secret",
                super::super::providers::schema::FieldKind::Number => "1",
                super::super::providers::schema::FieldKind::Choice => {
                    f.choices.first().copied().unwrap_or("")
                }
                super::super::providers::schema::FieldKind::Text => "suite",
            };
            add.push("--set".into());
            add.push(format!("{}={value}", f.name));
        }
        let words: Vec<&str> = add.iter().map(String::as_str).collect();
        check_json(
            s,
            "--json providers add a provider that orders servers",
            &words,
            0,
            |v| {
                no_error(v)?;
                if v["done"] != true || v.to_string().contains("suite-secret") {
                    return Err(format!("{v}"));
                }
                Ok(format!("{}", v["summary"]))
            },
        )
        .await;
    }

    // plans: nothing changes, the document says what would
    check_json(
        s,
        "--json node provision --dry-run is a plan",
        &[
            "node",
            "provision",
            "2345003",
            "--block",
            &b1,
            "--slot",
            "2",
            // a plan names the image, which is the hardware profile's: never guessed (bdd0534c)
            "--profile",
            "kvm-x86-v3-virtio",
            "--dry-run",
        ],
        0,
        |v| {
            no_error(v)?;
            if v["dry_run"] != true || v["done"] != false || v["action"] != "node provision" {
                return Err(format!("{v}"));
            }
            Ok(format!("{} steps", is_array(v, "steps")?))
        },
    )
    .await;
    // a 2+1 block has the slots 0..2: a fourth server is a new block, never slot 9 of this one
    check_json(
        s,
        "--json node provision into a slot the block does not have is refused",
        &[
            "node",
            "provision",
            "2345003",
            "--block",
            &b1,
            "--slot",
            "9",
            "--dry-run",
        ],
        1,
        |v| {
            let msg = v["error"]["message"]
                .as_str()
                .ok_or_else(|| format!("no error message: {v}"))?;
            if !msg.contains("slot 9 does not exist") {
                return Err(format!("{v}"));
            }
            Ok(msg.to_string())
        },
    )
    .await;
    check_json(
        s,
        "--json block order --dry-run lists products and the monthly cost",
        &[
            "block",
            "order",
            "--type",
            "ex-hdd12",
            "--count",
            "3",
            "--dry-run",
        ],
        0,
        |v| {
            no_error(v)?;
            if v["costs_money"] != true
                || v["details"]["products"]
                    .as_array()
                    .map(|a| a.is_empty())
                    .unwrap_or(true)
            {
                return Err(format!("{v}"));
            }
            Ok(format!("{}", v["summary"]))
        },
    )
    .await;
    check_json(
        s,
        "--json overflow up --dry-run takes its keys and never shows the secret",
        &[
            "overflow",
            "up",
            "--dry-run",
            "--endpoint",
            "http://127.0.0.1:9",
            "--bucket",
            "ov",
            "--access-key",
            "AKOV",
            "--secret-key",
            "never-shown",
        ],
        0,
        |v| {
            no_error(v)?;
            if v.to_string().contains("never-shown") {
                return Err("the secret key is in the document".into());
            }
            if v["details"]["secret_source"] != "flag" {
                return Err(format!("{}", v["details"]));
            }
            Ok(format!("{}", v["summary"]))
        },
    )
    .await;
    for (name, args) in [
        (
            "--json secrets rotate --dry-run",
            vec!["secrets", "rotate", "token-master", "--dry-run"],
        ),
        (
            "--json secrets issuer-keys --dry-run",
            vec!["secrets", "issuer-keys", "--dry-run"],
        ),
        (
            "--json rollout halt --dry-run",
            vec!["rollout", "halt", "--dry-run"],
        ),
        (
            "--json rollout resume --dry-run",
            vec!["rollout", "resume", "--dry-run"],
        ),
        (
            "--json revoke --dry-run",
            vec!["revoke", "d_nope", "--dry-run"],
        ),
        (
            "--json disk rebalance --dry-run",
            vec!["disk", "rebalance", n1.as_str(), "--dry-run"],
        ),
        (
            "--json dns rdns --dry-run",
            vec!["dns", "rdns", "--dry-run"],
        ),
    ] {
        check_json(s, name, &args, 0, |v| {
            no_error(v)?;
            if v["dry_run"] != true || v["done"] != false {
                return Err(format!("{v}"));
            }
            Ok(format!("{}", v["summary"]))
        })
        .await;
    }

    // a content report from first notice to decision
    let added = check_json(
        s,
        "--json reports add records a notice",
        &[
            "reports",
            "add",
            "--url",
            "https://dl.example/l/clilink",
            "--reason",
            "cli test notice",
            "--category",
            "copyright",
        ],
        0,
        |v| {
            no_error(v)?;
            v["result"]["id"]
                .as_i64()
                .map(|id| format!("report #{id}"))
                .ok_or_else(|| format!("{v}"))
        },
    )
    .await;
    if let Some(id) = added["result"]["id"].as_i64() {
        let id = id.to_string();
        check_json(
            s,
            "--json reports show",
            &["reports", "show", &id],
            0,
            |v| {
                no_error(v)?;
                if v["report"]["link_id"] != "clilink" || v["report"]["status"] != "open" {
                    return Err(format!("{}", v["report"]));
                }
                Ok("open, link clilink".into())
            },
        )
        .await;
        check_json(
            s,
            "--json reports decide --dry-run decides nothing",
            &["reports", "decide", &id, "not illegal", "--dry-run"],
            0,
            |v| {
                no_error(v)?;
                if v["dry_run"] != true || v["details"]["status"] != "rejected" {
                    return Err(format!("{v}"));
                }
                Ok("planned".into())
            },
        )
        .await;
        check_json(
            s,
            "--json reports decide --yes records it",
            &["reports", "decide", &id, "not illegal", "--yes"],
            0,
            |v| {
                no_error(v)?;
                if v["done"] != true || v["result"]["status"] != "rejected" {
                    return Err(format!("{v}"));
                }
                Ok("rejected".into())
            },
        )
        .await;
    }

    // error documents
    check_json(
        s,
        "--json: an unknown drive is a not_found document, exit 1",
        &["incident", "drive", "d_nope"],
        1,
        |v| {
            if v["error"]["kind"] != "not_found" {
                return Err(format!("{v}"));
            }
            Ok(format!("{}", v["error"]["message"]))
        },
    )
    .await;
    check_json(
        s,
        "--json: a question without --yes is needs_confirmation",
        &["bucket", "delete", "d-nope"],
        1,
        |v| {
            if v["error"]["kind"] != "needs_confirmation" {
                return Err(format!("{v}"));
            }
            Ok(format!("{}", v["error"]["message"]))
        },
    )
    .await;
    check_json(
        s,
        "--json: arguments that do not parse are a usage document, exit 2",
        &["status", "--bogus"],
        2,
        |v| {
            if v["error"]["kind"] != "usage" || v["command"] != Value::Null {
                return Err(format!("{v}"));
            }
            Ok("usage".into())
        },
    )
    .await;
    check_json(
        s,
        "--json: a command that prints a secret refuses",
        &["secrets", "get", "dev/x.y"],
        1,
        |v| {
            if v["error"]["kind"] != "refused" {
                return Err(format!("{v}"));
            }
            Ok("refused".into())
        },
    )
    .await;
}

/// A paid checkout of the dev token server's fake provider (IBAN approved at once); its id.
async fn paid_checkout(http: &reqwest::Client, base: &str) -> Result<String, String> {
    // a claim key for the sealed signup (CLAIM CONTRACT v1); these checks never open it
    let claim_key = azlin_proto::b64(&azlin_proto::claim::generate().1);
    let checkout = json!({"tier": "1TB", "method": "sepa", "months": 1, "claim_key": claim_key});
    let checkout = with_price(http, base, checkout).await?;
    let c = token_post(http, base, "/v1/checkout", checkout).await?;
    let id = c["checkout_id"]
        .as_str()
        .map(String::from)
        .ok_or_else(|| format!("no checkout: {c}"))?;
    let iban = json!({"iban": "DE89 3704 0044 0532 0130 00"});
    let paid = token_post(http, base, &format!("/v1/checkout/{id}/pay"), iban).await?;
    if paid["status"] != "approved" {
        return Err(format!("not approved: {paid}"));
    }
    Ok(id)
}

/// One provider event about `checkout`: a fresh event id and the time now, both signed with it.
fn provider_event(event: &str, checkout: &str, mandate: Option<&str>) -> Value {
    json!({
        "event": event,
        "event_id": azlin_proto::random_id("EV-"),
        "created_at": azinit::util::now(),
        "checkout_id": checkout,
        "amount_cents": 499,
        "provider_ref": format!("PM-{checkout}"),
        "mandate_ref": mandate,
    })
}

/// Posts `event` to the provider webhook as the provider does: the raw bytes, their HMAC under
/// `secret` in `x-provider-signature` (`None`: unsigned); the status and the answer.
async fn webhook_post(
    http: &reqwest::Client,
    base: &str,
    event: &Value,
    secret: Option<&str>,
) -> Result<(u16, Value), String> {
    let raw = serde_json::to_vec(event).map_err(|e| e.to_string())?;
    let mut req = http
        .post(format!("{base}/v1/webhook/provider"))
        .header("content-type", "application/json")
        .timeout(Duration::from_secs(20));
    if let Some(secret) = secret {
        let sig = azlin_token::payments::webhook_signature(secret, &raw);
        req = req.header(azlin_token::payments::SIGNATURE_HEADER, sig);
    }
    let r = req.body(raw).send().await.map_err(|e| e.to_string())?;
    let status = r.status().as_u16();
    let v: Value = r.json().await.unwrap_or(Value::Null);
    Ok((status, v))
}

/// A paid checkout, then a reversal of it through the provider's webhook, signed with the dev
/// webhook secret; the checkout id.
async fn reversed_checkout(
    http: &reqwest::Client,
    base: &str,
    event: &str,
    mandate: Option<&str>,
) -> Result<String, String> {
    let id = paid_checkout(http, base).await?;
    let hook = provider_event(event, &id, mandate);
    let secret = dev::webhook_secret();
    let (status, answer) = webhook_post(http, base, &hook, secret.as_deref()).await?;
    if status != 200 {
        return Err(format!("webhook {status}: {answer}"));
    }
    Ok(id)
}

/// The events `payments list --all` shows for `checkout` of `kind`.
fn events_of(list: &Value, checkout: &str, kind: &str) -> Result<usize, String> {
    is_array(list, "events")?;
    let events = list["events"].as_array().cloned().ok_or("no events")?;
    let ours = events
        .iter()
        .filter(|e| e["checkout_id"] == checkout && e["kind"] == kind);
    Ok(ours.count())
}

/// The `name` of every bucket in a `bucket list` document.
fn bucket_names(doc: &Value) -> Result<Vec<String>, String> {
    is_array(doc, "buckets")?;
    let buckets = doc["buckets"].as_array().cloned().ok_or("no buckets")?;
    Ok(buckets
        .iter()
        .filter_map(|b| b["name"].as_str().map(String::from))
        .collect())
}

/// A paid checkout with a claim key, polled until approved and opened: `(checkout id, signup)`.
async fn claimed_checkout(http: &reqwest::Client, base: &str) -> Result<(String, Value), String> {
    let (secret, public) = azlin_proto::claim::generate();
    let claim_key = azlin_proto::b64(&public);
    let checkout = json!({"tier": "100GB", "method": "sepa", "months": 1, "claim_key": claim_key});
    let checkout = with_price(http, base, checkout).await?;
    let c = token_post(http, base, "/v1/checkout", checkout).await?;
    let id = c["checkout_id"]
        .as_str()
        .map(String::from)
        .ok_or_else(|| format!("no checkout: {c}"))?;
    let iban = json!({"iban": "DE89 3704 0044 0532 0130 00"});
    let paid = token_post(http, base, &format!("/v1/checkout/{id}/pay"), iban).await?;
    if paid["status"] != "approved" {
        return Err(format!("not approved: {paid}"));
    }
    let poll = token_get(http, base, &format!("/v1/checkout/{id}")).await?;
    let sealed = poll["sealed_signup"]
        .as_str()
        .ok_or_else(|| format!("no sealed_signup: {poll}"))?;
    let plain = azlin_proto::claim::open(&secret, &id, sealed).map_err(|e| e.to_string())?;
    let signup = serde_json::from_slice(&plain).map_err(|e| e.to_string())?;
    Ok((id, signup))
}

/// D37 (AZLINSEC17 fix 3): nothing on the drive side lines up with a payment. The paid drive was
/// provisioned before its checkout existed (its bucket was listed already), its rows carry a day's
/// start and no finer time, the payment side keeps the day only, and its first credentials start
/// at a 6-hour slot.
async fn d37_timing(s: &mut Suite, dev: &DevView) {
    let http = super::http_client();
    let base = dev.dev.token_url.clone();
    // the token server's tick refills the drive pool (every 5 s natively, every 5 min as a Worker)
    tokio::time::sleep(Duration::from_secs(6)).await;
    let (_, before, _) = azctl_json(&["bucket", "list"]);
    let listed = match bucket_names(&before) {
        Ok(l) => l,
        Err(why) => {
            s.run_text("`bucket list` before the checkout", || async { Err(why) })
                .await;
            return;
        }
    };
    let (id, signup) = match claimed_checkout(&http, &base).await {
        Ok(x) => x,
        Err(why) => {
            s.run_text("a paid and claimed checkout", || async { Err(why) })
                .await;
            return;
        }
    };
    let drive = signup["drive"]["id"].as_str().unwrap_or("").to_string();
    let bucket = signup["drive"]["location"]["bucket"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let ahead = listed.contains(&bucket);
    s.run_text(
        "the paid drive was provisioned before its checkout existed",
        || async {
            if ahead {
                Ok(format!("{bucket} was in the pool"))
            } else {
                Err(format!("{bucket} is new ({} buckets before)", listed.len()))
            }
        },
    )
    .await;
    check_json(
        s,
        "--json incident drive: the paid drive's rows carry a day's start only",
        &["incident", "drive", &drive],
        0,
        |v| {
            no_error(v)?;
            let created = v["drive"]["created_at"].as_i64().unwrap_or(1);
            let added: Vec<i64> = v["members"]
                .as_array()
                .map(|a| a.iter().filter_map(|m| m["added_at"].as_i64()).collect())
                .ok_or_else(|| format!("no members: {v}"))?;
            if created % 86_400 != 0 || added.iter().any(|t| t % 86_400 != 0) {
                return Err(format!("created_at {created}, added_at {added:?}"));
            }
            Ok(format!("created_at {created}"))
        },
    )
    .await;
    check_json(
        s,
        "--json payments list --all: the payment side keeps the day only",
        &["payments", "list", "--all"],
        0,
        |v| {
            no_error(v)?;
            is_array(v, "events")?;
            let events = v["events"].as_array().cloned().ok_or("no events")?;
            let ours: Vec<i64> = events
                .iter()
                .filter(|e| e["checkout_id"] == id.as_str())
                .filter_map(|e| e["at"].as_i64())
                .collect();
            if ours.is_empty() || ours.iter().any(|t| t % 86_400 != 0) {
                return Err(format!("{id}: at {ours:?}"));
            }
            Ok(format!("{} events at a day's start", ours.len()))
        },
    )
    .await;
    let expires = signup["credentials"]["expires_at"]
        .as_str()
        .and_then(azlin_proto::time::parse_iso);
    s.run_text(
        "the paid drive's first credentials start at a 6-hour slot",
        || async {
            let lifetime = azlin_proto::creds::TEMP_LIFETIME_SECS.to_i64();
            match expires {
                Some(e) if (e - lifetime) % (6 * 3600) == 0 => Ok(format!("expires {e}")),
                other => Err(format!("expires_at {other:?}")),
            }
        },
    )
    .await;
}

/// The S3 client of a signup or refresh answer.
fn s3_of(v: &Value) -> azlin_proto::s3req::S3Client {
    let c = &v["credentials"];
    let creds = azlin_proto::creds::Credentials {
        access_key_id: c["access_key_id"].as_str().unwrap_or("").into(),
        secret_access_key: c["secret_access_key"].as_str().unwrap_or("").into(),
        session_token: c["session_token"].as_str().unwrap_or("").into(),
        expires_at: 0,
    };
    azlin_proto::s3req::S3Client::new(
        v["drive"]["location"]["endpoint"].as_str().unwrap_or(""),
        v["drive"]["location"]["bucket"].as_str().unwrap_or(""),
        &creds,
    )
}

/// One small PUT with the credentials of `v`: the status (0 when it did not get an answer).
async fn put_status(http: &reqwest::Client, v: &Value, key: &str) -> u16 {
    let put = s3_of(v).put_object(azinit::util::now(), key, b"x".to_vec(), "", vec![]);
    super::send(http, put).await.map(|r| r.0).unwrap_or(0)
}

/// A Turso writer without a master (AZLINSEC17 F4, F25): a token family it plants gets no
/// credentials, a bucket row it changes counts on no node, and a signed revocation it deletes stays
/// in force on the nodes that saw it.
async fn forged_rows(s: &mut Suite, dev: &DevView) {
    let http = super::http_client();
    let base = dev.dev.token_url.clone();
    let ctl = dev::dev_ctl(&dev.dev);
    let signup = token_post(&http, &base, "/v1/drives", json!({"tier": "100GB"})).await;
    let signup = match signup {
        Ok(v) if v["drive_token"].is_string() => v,
        other => {
            let why = format!("{other:?}");
            s.run_text("a dev drive for the forged rows", || async { Err(why) })
                .await;
            return;
        }
    };
    let id = signup["drive"]["id"].as_str().unwrap_or("").to_string();
    let bucket = signup["drive"]["location"]["bucket"]
        .as_str()
        .unwrap_or("")
        .to_string();
    // a token of the writer's own, planted as a token family of the drive: without a MAC (503,
    // "not verified yet") and with one it made up (401)
    let t = azinit::util::now();
    let plant = "insert into drive_tokens(family, drive, member, current_hash, generation, used_hashes, created_at, last_used_at, mac) values(?, ?, 'owner', ?, 0, '', ?, ?, ?)";
    let url = format!("{base}/v1/drives/{id}/credentials");
    let mut got = Vec::new();
    for (family, mac) in [("f_forged", None), ("f_forged_mac", Some("g0:00"))] {
        let theirs = format!("dt_{family}.0.{}", azlin_proto::random_id(""));
        let hash = azlin_token::token_hash(&theirs);
        let row = azlin_proto::args![family, id.clone(), hash, t, t, mac];
        let planted = ctl.client.execute(plant, row).await;
        let refresh = http
            .post(&url)
            .bearer_auth(&theirs)
            .json(&json!({}))
            .send()
            .await;
        let status = refresh.map(|r| r.status().as_u16()).unwrap_or(0);
        got.push((planted.map_err(|e| e.to_string()), status));
    }
    s.run_text(
        "a token family a Turso writer planted gets no credentials",
        || async {
            match got.as_slice() {
                [(Ok(_), 503), (Ok(_), 401)] => {
                    Ok("503 without a MAC, 401 with a made-up one".into())
                }
                other => Err(format!("plant and refresh: {other:?}")),
            }
        },
    )
    .await;
    // a bucket row changed without a signature: the nodes refuse the bucket
    let before = put_status(&http, &signup, "forged/before").await;
    let change = "update buckets set quota_bytes = quota_bytes + 1 where name = ?";
    let changed = ctl
        .client
        .execute(change, azlin_proto::args![bucket.clone()])
        .await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let after = put_status(&http, &signup, "forged/after").await;
    s.run_text(
        "a bucket row changed without a signature counts on no node",
        || async {
            changed.map_err(|e| e.to_string())?;
            match (before, after) {
                // the nodes log this refusal once: `row refused: bucket <it>: no trusted
                // generation signed it` stays in their logs after the suite, and is this test's
                (200, a) if a != 200 => Ok(format!("200, then {a} ({bucket})")),
                (b, a) => Err(format!("before {b}, after {a}")),
            }
        },
    )
    .await;
    // azctl signs no row that somebody changed, or the change would be made good; the row as it was counts again
    let signed = ctl.bucket_change(&bucket, |_, _| {}).await;
    let back = "update buckets set quota_bytes = quota_bytes - 1 where name = ?";
    let put_back = ctl
        .client
        .execute(back, azlin_proto::args![bucket.clone()])
        .await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let again = put_status(&http, &signup, "forged/again").await;
    s.run_text(
        "azctl does not sign the changed row, and the row put back counts again",
        || async {
            put_back.map_err(|e| e.to_string())?;
            match (signed.is_err(), again) {
                (true, 200) => Ok("refused, then 200".into()),
                (refused, other) => Err(format!("refused: {refused}, then {other}")),
            }
        },
    )
    .await;
    // a signed revocation, seen by the nodes, then deleted by the writer
    let (code, out) = azctl(&["revoke", &id]);
    tokio::time::sleep(Duration::from_secs(4)).await;
    let revoked = put_status(&http, &signup, "forged/revoked").await;
    let delete = "delete from revocations where drive = ?";
    let deleted = ctl.client.execute(delete, azlin_proto::args![id]).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let undone = put_status(&http, &signup, "forged/undone").await;
    s.run_text(
        "a signed revocation a Turso writer deleted stays in force",
        || async {
            deleted.map_err(|e| e.to_string())?;
            match (code, revoked, undone) {
                (0, 403, 403) => Ok("403, and 403 after the delete".into()),
                (c, r, u) => Err(format!(
                    "revoke exit {c} ({out}), then {r}, after the delete {u}"
                )),
            }
        },
    )
    .await;
}

/// The provider webhook (AZLINSEC17 fix 2): only events signed with the webhook secret count,
/// each event id once, and none from outside the replay window.
async fn webhook_signatures(s: &mut Suite, dev: &DevView) {
    let http = super::http_client();
    let base = dev.dev.token_url.clone();
    let secret = dev::webhook_secret();
    let id = match paid_checkout(&http, &base).await {
        Ok(id) => id,
        Err(why) => {
            s.run_text("a paid checkout", || async { Err(why) }).await;
            return;
        }
    };
    let forged = provider_event("chargeback", &id, Some("MD-FORGED"));
    let unsigned = webhook_post(&http, &base, &forged, None).await;
    s.run_text("an unsigned webhook is refused with 401", || async {
        match unsigned? {
            (401, v) => Ok(format!("401 {}", v["error"])),
            (st, v) => Err(format!("{st} {v}")),
        }
    })
    .await;
    let wrong = webhook_post(&http, &base, &forged, Some("not the webhook secret")).await;
    s.run_text(
        "a webhook signed with another secret is refused with 401",
        || async {
            match wrong? {
                (401, v) => Ok(format!("401 {}", v["error"])),
                (st, v) => Err(format!("{st} {v}")),
            }
        },
    )
    .await;
    check_json(
        s,
        "--json payments list --all: the refused webhooks recorded nothing",
        &["payments", "list", "--all"],
        0,
        |v| {
            no_error(v)?;
            match events_of(v, &id, "chargeback")? {
                0 => Ok("no chargeback recorded".into()),
                n => Err(format!("{n} forged chargebacks recorded for {id}")),
            }
        },
    )
    .await;
    // the same signed event twice: the provider's retry, or a replay by whoever saw it
    let event = provider_event("sepa_return", &id, None);
    let first = webhook_post(&http, &base, &event, secret.as_deref()).await;
    let again = webhook_post(&http, &base, &event, secret.as_deref()).await;
    s.run_text(
        "a signed webhook is taken, its replay changes nothing",
        || async {
            match (first?, again?) {
                ((200, _), (200, v)) if v["duplicate"] == true => Ok("taken once".into()),
                (a, b) => Err(format!("first {a:?}, again {b:?}")),
            }
        },
    )
    .await;
    check_json(
        s,
        "--json payments list --all: the replayed event is recorded once",
        &["payments", "list", "--all"],
        0,
        |v| {
            no_error(v)?;
            match events_of(v, &id, "sepa_return")? {
                1 => Ok("one sepa_return".into()),
                n => Err(format!("{n} sepa_return events for {id}")),
            }
        },
    )
    .await;
    let mut stale = provider_event("refund", &id, None);
    stale["created_at"] = json!(azinit::util::now() - 8 * 86_400);
    let old = webhook_post(&http, &base, &stale, secret.as_deref()).await;
    s.run_text(
        "a signed webhook from outside the replay window is refused",
        || async {
            match old? {
                (400, v) if v["error"] == "stale_event" => Ok("400 stale_event".into()),
                (st, v) => Err(format!("{st} {v}")),
            }
        },
    )
    .await;
}

/// The first element of the array `list` whose `key` reads `want` (a string, or a number as text).
fn find_by(doc: &Value, list: &str, key: &str, want: &str) -> Option<Value> {
    let items = doc[list].as_array()?;
    // ids are numbers in the documents and text on the command line; a JSON number never
    // equals a string, so it is compared as it is written
    let hit = items.iter().find(|x| match &x[key] {
        Value::String(s) => s == want,
        Value::Number(n) => n.to_string() == want,
        _ => false,
    });
    hit.cloned()
}

/// The id of `checkout`'s newest event in a `payments list --all` document.
fn event_of(list: &Value, checkout: &str) -> Option<i64> {
    let events = list["events"].as_array()?;
    events
        .iter()
        .filter(|e| e["checkout_id"] == checkout)
        .filter_map(|e| e["id"].as_i64())
        .max()
}

/// Chargebacks, SEPA returns and authority requests (D50): the commands from a reversal
/// the dev provider's webhook records to the operator's actions, and a request from receipt to
/// response.
async fn payments_and_authority(s: &mut Suite, dev: &DevView) {
    let http = super::http_client();
    let base = dev.dev.token_url.clone();
    let mandate = format!("MD-CLI-{}", azinit::util::now());
    let first = reversed_checkout(&http, &base, "chargeback", Some(&mandate)).await;
    let first = match first {
        Ok(id) => id,
        Err(why) => {
            s.run_text("a reversed checkout", || async { Err(why) })
                .await;
            return;
        }
    };
    let list = check_json(
        s,
        "--json payments list shows the chargeback open",
        &["payments", "list"],
        0,
        |v| {
            no_error(v)?;
            let ours = find_by(v, "events", "checkout_id", &first)
                .ok_or_else(|| format!("no event of {first}: {v}"))?;
            if ours["open"] != true || ours["kind"] != "chargeback" || ours["amount_cents"] != 499 {
                return Err(format!("{ours}"));
            }
            if ours.get("drive").is_some() {
                return Err("a payment event names a drive (D37)".into());
            }
            Ok(format!("{} open", v["summary"]["open"]))
        },
    )
    .await;
    let Some(id) = event_of(&list, &first) else {
        return;
    };
    let id = id.to_string();
    check_json(
        s,
        "--json payments show offers accept and stop-mandate",
        &["payments", "show", &id],
        0,
        |v| {
            no_error(v)?;
            let actions = v["actions"].to_string();
            if !actions.contains("accept") || !actions.contains("stop-mandate") {
                return Err(format!("actions {actions}"));
            }
            if v["mandate"]["ref"] != mandate.as_str() || v["checkout"]["tier"] != "1TB" {
                return Err(format!("{v}"));
            }
            Ok(format!("{} notes", is_array(v, "notes")?))
        },
    )
    .await;
    check_json(
        s,
        "--json payments accept --dry-run plans it",
        &["payments", "accept", &id, "--dry-run"],
        0,
        |v| {
            no_error(v)?;
            if v["dry_run"] != true || v["details"]["checkout_id"] != first.as_str() {
                return Err(format!("{v}"));
            }
            Ok(format!("{}", v["summary"]))
        },
    )
    .await;
    check_json(
        s,
        "--json payments accept --yes records the accepted loss",
        &["payments", "accept", &id, "--yes"],
        0,
        |v| {
            no_error(v)?;
            if v["done"] != true || !v["result"]["action"].is_string() {
                return Err(format!("{v}"));
            }
            Ok(format!("{}", v["result"]["action"]))
        },
    )
    .await;
    // a repeat on the same mandate: the webhook stops the mandate by itself (§18.2, X27)
    let second = reversed_checkout(&http, &base, "sepa_return", Some(&mandate)).await;
    let all = check_json(
        s,
        "--json payments list --all: the repeat stopped the mandate",
        &["payments", "list", "--all"],
        0,
        |v| {
            no_error(v)?;
            let second = second.clone()?;
            let stopped = v["events"].as_array().is_some_and(|a| {
                a.iter().any(|e| {
                    e["checkout_id"] == second.as_str()
                        && e["action"] == azlin_token::payments::STOP_MANDATE
                })
            });
            if !stopped {
                return Err(format!("{v}"));
            }
            Ok("stopped by the repeat".into())
        },
    )
    .await;
    // a step whose setup failed is a failed check, not one that silently disappears
    // (TESTREVIEW27 refund_listed_and_stop_refused)
    let show = "--json payments show: the mandate is stopped and offers no stop again";
    match second.as_ref().ok().and_then(|c| event_of(&all, c)) {
        Some(second_id) => {
            let second_id = second_id.to_string();
            check_json(s, show, &["payments", "show", &second_id], 0, |v| {
                no_error(v)?;
                if v["mandate"]["stopped"] != true || v["actions"].to_string().contains("stop") {
                    return Err(format!("{v}"));
                }
                Ok(format!("{} reversals", v["mandate"]["reversals"]))
            })
            .await;
        }
        None => s.add(
            show,
            std::time::Instant::now(),
            Err(format!(
                "the second checkout ({second:?}) has no event in the list"
            )),
        ),
    }
    // a reversal without a mandate: nothing to stop
    let stop = "--json payments stop-mandate without a mandate is refused";
    match reversed_checkout(&http, &base, "refund", None).await {
        Ok(third) => {
            let list = check_json(
                s,
                "--json payments list --kind refund",
                &["payments", "list", "--kind", "refund"],
                0,
                |v| {
                    no_error(v)?;
                    Ok(format!("{} refunds", is_array(v, "events")?))
                },
            )
            .await;
            match event_of(&list, &third) {
                Some(third_id) => {
                    let third_id = third_id.to_string();
                    check_json(
                        s,
                        stop,
                        &["payments", "stop-mandate", &third_id, "--yes"],
                        1,
                        |v| {
                            if v["error"]["kind"] != "refused" {
                                return Err(format!("{v}"));
                            }
                            Ok("refused".into())
                        },
                    )
                    .await;
                }
                None => s.add(
                    stop,
                    std::time::Instant::now(),
                    Err(format!(
                        "the refund of {third} is not in `payments list --kind refund`"
                    )),
                ),
            }
        }
        Err(e) => s.add(
            stop,
            std::time::Instant::now(),
            Err(format!("a refunded checkout to stop: {e}")),
        ),
    }

    // an authority request from receipt to response
    let added = check_json(
        s,
        "--json authority add records a request",
        &[
            "authority",
            "add",
            "--authority",
            "LKA Berlin (cli test)",
            "--legal-basis",
            "§ 100j StPO",
            "--scope",
            "d_nope, d-devtest",
            "--deadline",
            "2030-01-01",
            "--gag-order",
        ],
        0,
        |v| {
            no_error(v)?;
            if v["done"] != true || !v["result"]["id"].is_i64() {
                return Err(format!("{v}"));
            }
            Ok(format!("request #{}", v["result"]["id"]))
        },
    )
    .await;
    let Some(rid) = added["result"]["id"].as_i64() else {
        return;
    };
    let rid = rid.to_string();
    check_json(
        s,
        "--json authority list shows it open",
        &["authority", "list"],
        0,
        |v| {
            no_error(v)?;
            let ours = find_by(v, "requests", "id", &rid)
                .ok_or_else(|| format!("no request {rid}: {v}"))?;
            if ours["status"] != "open" || ours["gag_order"] != true {
                return Err(format!("{ours}"));
            }
            Ok(format!("{} open", v["summary"]["open"]))
        },
    )
    .await;
    check_json(
        s,
        "--json authority show says what we hold for each id of the scope",
        &["authority", "show", &rid],
        0,
        |v| {
            no_error(v)?;
            is_array(v, "holdings")?;
            let holdings = v["holdings"].as_array().cloned().ok_or("no holdings")?;
            let drive = holdings.iter().find(|h| h["id"] == "d_nope");
            let bucket = holdings.iter().find(|h| h["id"] == "d-devtest");
            if drive.map(|h| h["exists"] == false) != Some(true)
                || bucket.map(|h| h["exists"] == true) != Some(true)
            {
                return Err(format!("holdings {holdings:?}"));
            }
            if !v["notes"].to_string().contains("gag order") {
                return Err(format!("notes {}", v["notes"]));
            }
            Ok(format!("{} holdings", holdings.len()))
        },
    )
    .await;
    let respond = [
        "authority",
        "respond",
        rid.as_str(),
        "--decision",
        "partially complied",
        "--provided",
        "the bucket's creation date and quota",
    ];
    let mut plan = respond.to_vec();
    plan.push("--dry-run");
    check_json(
        s,
        "--json authority respond --dry-run plans it",
        &plan,
        0,
        |v| {
            no_error(v)?;
            if v["dry_run"] != true || v["details"]["gag_order"] != true {
                return Err(format!("{v}"));
            }
            Ok(format!("{}", v["summary"]))
        },
    )
    .await;
    let mut run = respond.to_vec();
    run.push("--yes");
    check_json(
        s,
        "--json authority respond --yes records the response",
        &run,
        0,
        |v| {
            no_error(v)?;
            if v["done"] != true || !v["result"]["responded_at"].is_i64() {
                return Err(format!("{v}"));
            }
            Ok("answered".into())
        },
    )
    .await;
    check_json(
        s,
        "--json authority respond twice is refused",
        &run,
        1,
        |v| {
            if v["error"]["kind"] != "refused" {
                return Err(format!("{v}"));
            }
            Ok("refused".into())
        },
    )
    .await;
}

/// The token master's generations and the nodes' admin tokens (iso/STATUS.md §4.4): what the nodes
/// trust, an admin token rotated through its node, a token-master rotation that takes effect at once.
async fn keys_and_tokens(s: &mut Suite, dev: &DevView) {
    let b1 = dev.block.clone();
    let n1 = dev.nodes[0].name.clone();
    check_json(
        s,
        "--json secrets status names the generations and what every node trusts",
        &["secrets", "status"],
        0,
        |v| {
            no_error(v)?;
            let gens = is_array(v, "generations")?;
            if gens == 0 || !v["token_master"]["generation"].is_i64() {
                return Err(format!("{v}"));
            }
            is_array(v, "node_trust")?;
            let trust = v["node_trust"].as_array().cloned().ok_or("no node_trust")?;
            if trust.is_empty() || trust.iter().any(|t| t["mode"] != "anchored") {
                return Err(format!("node_trust {}", v["node_trust"]));
            }
            Ok(format!("{gens} generation(s), every node anchored"))
        },
    )
    .await;
    check_json(
        s,
        "--json secrets rotate node-admin <node> --dry-run is a plan",
        &["secrets", "rotate", "node-admin", &n1, "--dry-run"],
        0,
        |v| {
            no_error(v)?;
            if v["dry_run"] != true || v["details"]["nodes"][0]["token"] != "present" {
                return Err(format!("{v}"));
            }
            Ok(format!("{}", v["summary"]))
        },
    )
    .await;
    check_json(
        s,
        "--json secrets rotate node-admin <node> --yes rotates through the node",
        &["secrets", "rotate", "node-admin", &n1, "--yes"],
        0,
        |v| {
            no_error(v)?;
            let r = &v["result"]["nodes"][0];
            if v["done"] != true || r["rotated"] != true || r["verified"] != true {
                return Err(format!("{v}"));
            }
            Ok("rotated and verified".into())
        },
    )
    .await;
    check_json(
        s,
        "--json status <block> reaches the node with its new admin token",
        &["status", &b1],
        0,
        |v| {
            no_error(v)?;
            let ours = find_by(&v["blocks"][0], "nodes", "name", &n1);
            if ours.map(|n| n["live"].is_object()) != Some(true) {
                return Err(format!("{}", v["blocks"][0]["nodes"]));
            }
            Ok("live figures".into())
        },
    )
    .await;
    check_json(
        s,
        "--json secrets anchor --all --dry-run is a plan",
        &["secrets", "anchor", "--all", "--dry-run"],
        0,
        |v| {
            no_error(v)?;
            if v["dry_run"] != true || !v["details"]["generation"].is_i64() {
                return Err(format!("{v}"));
            }
            Ok(format!("{}", v["summary"]))
        },
    )
    .await;
    let before = azctl_json(&["secrets", "status"]).1["token_master"]["generation"].as_i64();
    // a long-lived key a Turso writer planted with a made-up signature (AZLINSEC17 F35): the nodes
    // refuse it, and the rotation must not sign it for them
    let ctl = dev::dev_ctl(&dev.dev);
    let planted = format!(
        "AZKFORGED{}",
        azlin_proto::random_id("").to_ascii_uppercase()
    );
    let plant = "insert into access_keys(id, bucket, secret_sealed, perms, created_at, expires_at, sig) values(?, ?, 'c2VhbGVk', 'rw', ?, ?, 'forged')";
    let t = azinit::util::now();
    let row = azlin_proto::args![planted.clone(), dev.dev.test_bucket.clone(), t, t + 86_400];
    let planted_ok = ctl
        .client
        .execute(plant, row)
        .await
        .map_err(|e| e.to_string());
    check_json(
        s,
        "--json secrets rotate token-master --yes takes effect at once",
        &["secrets", "rotate", "token-master", "--yes"],
        0,
        |v| {
            no_error(v)?;
            let to = v["result"]["generation"].as_i64();
            if v["done"] != true || to.is_none() || to != before.map(|g| g + 1) {
                return Err(format!("from {before:?}: {v}"));
            }
            Ok(format!("generation {}", to.unwrap_or(0)))
        },
    )
    .await;
    let sql = "select sig from access_keys where id = ?";
    let this = azlin_proto::args![planted.clone()];
    let after = ctl.client.query(sql, this.clone()).await;
    let gone = "delete from access_keys where id = ?";
    let _ = ctl.client.execute(gone, this).await;
    s.run_text(
        "the rotation leaves a planted long-lived key unsigned for the nodes",
        || async {
            planted_ok?;
            let rows = after.map_err(|e| e.to_string())?;
            let sig = rows
                .first()
                .map(|r| r.str("sig"))
                .ok_or_else(|| format!("no row of {planted}"))?;
            match sig.as_str() {
                "forged" => Ok(format!("{planted}: still the made-up signature")),
                other => Err(format!("{planted} was signed by the rotation: {other}")),
            }
        },
    )
    .await;
    check_json(
        s,
        "--json selftest with credentials of the new generation",
        &["selftest", "--size", "64KB"],
        0,
        |v| {
            no_error(v)?;
            if v["ok"] != true {
                return Err(format!("{v}"));
            }
            Ok("ok".into())
        },
    )
    .await;
}

/// The storage v1 commands (`cli-stage0`) against the running stage 0 environment.
pub async fn run_stage0(dev: &DevView) -> Suite {
    let mut s = Suite::new("cli-stage0");
    stage0(&mut s, dev).await;
    check(&mut s, "--version", &["--version"], 0, "azctl").await;
    s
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
            s.run_text("a drive from the token server", || async {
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
        "no active image at v-none",
    )
    .await;
    check(
        &mut s,
        "rollback to an unpublished release is refused",
        &["rollback", "v-none", "--dry-run"],
        1,
        "no active image at v-none",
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
    // every dev environment has a throwaway secrets repo with an age test identity of its own
    check(
        &mut s,
        "secrets list shows the environment's throwaway repo",
        &["secrets", "list"],
        0,
        "cloudflare.yaml.age",
    )
    .await;
    check(
        &mut s,
        "providers status --dry-run",
        &["providers", "status", "--dry-run"],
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
        "release key status names the dev key and the compiled-in keys",
        &["release", "key", "status"],
        0,
        "dev_key",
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
            "--profile",
            "kvm-x86-v3-virtio",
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
            "--profile",
            "kvm-x86-v3-virtio",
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
    // the environment has no provider until json_mode adds the one that lists servers (a plan
    // finds the new server through it: providers are configuration, 4515b837), and a dedicated
    // server's data disks are named (M59, e49e5ee9), so the plan has what it needs and says only
    // that the run refuses without the node's own node.toml
    json_mode(&mut s, dev).await;
    check(
        &mut s,
        "node move --dry-run without the node's toml plans and says the run refuses",
        &[
            "node",
            "move",
            &n1,
            "2345003",
            "--boot-disk",
            "/dev/sda",
            "--data-disk",
            "/dev/sdb",
            "--dry-run",
        ],
        0,
        "node.toml",
    )
    .await;
    payments_and_authority(&mut s, dev).await;
    webhook_signatures(&mut s, dev).await;
    d37_timing(&mut s, dev).await;
    forged_rows(&mut s, dev).await;
    keys_and_tokens(&mut s, dev).await;
    super::cli_dev::run(&mut s, dev).await;
    first_server(&mut s, dev).await;
    check(&mut s, "--version", &["--version"], 0, "azctl").await;
    s
}

/// The storage v1 commands on a stage 0 environment (one node, its disks under a signed map): the
/// map, the server and its disks, the cluster check, repair and scrub, the off-site copy, the Turso
/// backup through the throwaway secrets repo, and the operator's prices and finance views.
async fn stage0(s: &mut Suite, dev: &DevView) {
    let n1 = dev.nodes[0].name.clone();
    let id = dev.nodes[0].id.to_string();
    check(s, "map show", &["map", "show"], 0, "signed by map key").await;
    check(s, "map key show", &["map", "key", "show"], 0, "map key g0").await;
    check(
        s,
        "map progress",
        &["map", "progress"],
        0,
        "1 of 1 nodes hold it",
    )
    .await;
    check(s, "map draft (none)", &["map", "draft"], 0, "no draft").await;
    check(
        s,
        "map plan of an unchanged draft is not ready (exit 1)",
        &["map", "plan"],
        1,
        "changes nothing",
    )
    .await;
    check(s, "server list", &["server", "list"], 0, &n1).await;
    check(
        s,
        "server status",
        &["server", "status", &id],
        0,
        "data disks found",
    )
    .await;
    check(
        s,
        "server confirm --dry-run",
        &["server", "confirm", &id, "--dry-run"],
        0,
        "data disks found",
    )
    .await;
    check(s, "disk life", &["disk", "life", &n1], 0, "azlin-data0").await;
    check(s, "disk status", &["disk", "status", &n1], 0, "azlin-data0").await;
    check(s, "check", &["check"], 0, "map epoch").await;
    check(
        s,
        "repair status",
        &["repair", "status"],
        0,
        "to copy or rebuild",
    )
    .await;
    check(s, "repair pause", &["repair", "pause"], 0, "").await;
    check(s, "repair resume", &["repair", "resume"], 0, "").await;
    check(s, "scrub --help", &["scrub", "--help"], 0, "deep").await;
    check(
        s,
        "offsite status",
        &["offsite", "status", "--node", &n1],
        0,
        "lag",
    )
    .await;
    let out = std::env::temp_dir().join(format!("azlin-cli-backup-{}.azlb", std::process::id()));
    let path = out.display().to_string();
    check(
        s,
        "backup export",
        &["backup", "export", "--out", &path],
        0,
        "tables",
    )
    .await;
    check(
        s,
        "backup drill",
        &["backup", "drill", "--from", &path],
        0,
        "rows ok",
    )
    .await;
    let _ = std::fs::remove_file(&out);
    // off site: the stand-in answers as strictly as RFC 4918 lets a server, and the base is made
    let dir = std::env::temp_dir().join(format!("azlin-cli-backups-{}", std::process::id()));
    let folder = dir.display().to_string();
    let dav = format!("http://127.0.0.1:{}/cli-backups/", dev::port(8797));
    check(
        s,
        "backup export --offsite --dir: the target probed, the export copied",
        &[
            "backup",
            "export",
            "--offsite",
            "--to",
            &dav,
            "--dir",
            &folder,
        ],
        0,
        "copied to",
    )
    .await;
    let _ = std::fs::remove_dir_all(&dir);
    check(s, "prices show", &["prices", "show"], 0, "capacity").await;
    check(
        s,
        "prices compute",
        &["prices", "compute"],
        0,
        "the ladder function",
    )
    .await;
    check(
        s,
        "finance summary",
        &["finance", "summary"],
        0,
        "next deadlines",
    )
    .await;
    check(
        s,
        "finance deadlines",
        &["finance", "deadlines"],
        0,
        "ustva",
    )
    .await;
    check(s, "finance costs", &["finance", "costs"], 0, "EUR").await;
}

/// Waits up to three minutes until every node serves its own certificate, valid for two weeks
/// more and its renewal not failing: what `cert retire-shared` checks.
async fn own_certificates(dev: &DevView) -> Result<String, String> {
    let ctl = dev::dev_ctl(&dev.dev);
    let until = std::time::Instant::now() + Duration::from_secs(180);
    loop {
        let nodes = super::super::cert::current_nodes(&ctl)
            .await
            .map_err(|e| e.to_string())?;
        let blockers = super::super::cert::retire_blockers(&nodes, azinit::util::now());
        if blockers.is_empty() {
            return Ok(format!("{} node(s)", nodes.len()));
        }
        if std::time::Instant::now() >= until {
            return Err(blockers.join("; "));
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

/// TRIAL17: the commands of RUNBOOKS "The first dedicated server" that run without Let's Encrypt, Turso
/// Cloud or a provider's API - the plans, the refusals, and a certificate brought along.
async fn first_server(s: &mut Suite, dev: &DevView) {
    let b1 = dev.block.clone();
    check(
        s,
        "firewall sync --dry-run --admin-from plans 443, 7000 to peers, 9100 to the operator",
        &[
            "firewall",
            "sync",
            "--dry-run",
            "--admin-from",
            "198.51.100.7/32",
        ],
        0,
        "198.51.100.7/32",
    )
    .await;
    check(
        s,
        "node token renew --dry-run without a Turso platform says what is missing",
        &["node", "token", "renew", "--dry-run"],
        1,
        "turso_api_token",
    )
    .await;
    // the token server orders every node its own certificate from the mock CA; once each node
    // serves one, no block needs the shared certificate
    s.run_text("every node serves its own certificate", || async {
        own_certificates(dev).await
    })
    .await;
    check(
        s,
        "cert status: no block needs the shared certificate while every node serves its own",
        &["cert", "status"],
        0,
        "every node serves its own",
    )
    .await;
    check(
        s,
        "cert issue --dry-run plans the DNS-01 order",
        &["cert", "issue", "--dry-run"],
        0,
        "_acme-challenge.",
    )
    .await;
    // a certificate brought along (certbot's, here a self-signed one): sealed for every block
    let dir = std::env::temp_dir().join(format!("azlin-cli-cert-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let names = super::super::cert::cert_names(super::acme_mock::LOCAL_DOMAIN);
    let made = rcgen::generate_simple_self_signed(names).map(|c| {
        let cert = dir.join("chain.pem");
        let key = dir.join("key.pem");
        let _ = std::fs::write(&cert, c.cert.pem());
        let _ = std::fs::write(&key, c.signing_key.serialize_pem());
        (cert, key)
    });
    if let Ok((cert, key)) = made {
        let (c, k) = (cert.display().to_string(), key.display().to_string());
        let import = ["cert", "import", "--cert", c.as_str(), "--key", k.as_str()];
        check(
            s,
            "cert import seals a certificate into tls_certs",
            &import,
            0,
            "sealed",
        )
        .await;
        check(
            s,
            "cert status after the import",
            &["cert", "status"],
            0,
            &b1,
        )
        .await;
        let ctl = dev::dev_ctl(&dev.dev);
        let _ = ctl.client.execute("delete from tls_certs", vec![]).await;
    }
    let _ = std::fs::remove_dir_all(&dir);
}
