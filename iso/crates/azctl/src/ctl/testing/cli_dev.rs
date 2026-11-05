//! `azctl test cli`, the local environment for testing apps (ctl/devenv.rs): `dev status --quick`,
//! `dev up` and `dev down` as action documents, `dev keys`, a test drive created, used through its
//! S3 key, listed masked and revealed, deleted; `dev use-local` and `dev use-default` on a
//! throwaway shared config (`AZLIN_CONFIG` names a temporary file: never the user's own). The
//! environment the suite brought up stays up: `dev down` is only planned or refused.

use std::path::Path;
use std::time::Duration;

use serde_json::{json, Value};

use super::super::dev;
use super::super::devenv::MASK;
use super::dev_helpers::DevView;
use super::Suite;

/// `azctl --env dev --json <args>` with `vars`: the exit code, stdout as one document (`Null`
/// when it is not one), both streams for the failure message.
fn azctl_json(args: &[&str], vars: &[(&str, &str)]) -> (i32, Value, String) {
    let mut cmd = crate::ctx::self_command();
    cmd.args(["--env", dev::DEV_ENV, "--json"])
        .args(args)
        .env("AZLIN_KEYCHAIN_PASSPHRASE", "cli-test");
    for (k, v) in vars {
        cmd.env(k, v);
    }
    match cmd.output() {
        Ok(o) => {
            let stdout = String::from_utf8_lossy(&o.stdout).to_string();
            let v = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
            let both = format!("{stdout}{}", String::from_utf8_lossy(&o.stderr));
            (o.status.code().unwrap_or(-1), v, both)
        }
        Err(e) => (-1, Value::Null, e.to_string()),
    }
}

/// One check with `vars`: `args` answers a document of contract 1 with exit `want`, and `check`
/// likes it.
async fn check_with(
    s: &mut Suite,
    name: &str,
    args: &[&str],
    vars: &[(&str, &str)],
    want: i32,
    check: impl FnOnce(&Value) -> Result<String, String>,
) -> Value {
    let (code, v, raw) = azctl_json(args, vars);
    let verdict = if v.is_null() {
        let shown: String = raw.chars().take(400).collect();
        Err(format!(
            "exit {code}: stdout is not one JSON document: {shown}"
        ))
    } else if v["contract"] != 1 {
        Err(format!("contract {} in {v}", v["contract"]))
    } else if code != want {
        let shown: String = v.to_string().chars().take(400).collect();
        Err(format!("exit {code} (want {want}): {shown}"))
    } else {
        check(&v)
    };
    s.run_text(name, || async { verdict }).await;
    v
}

/// [`check_with`] without variables.
async fn check(
    s: &mut Suite,
    name: &str,
    args: &[&str],
    want: i32,
    f: impl FnOnce(&Value) -> Result<String, String>,
) -> Value {
    check_with(s, name, args, &[], want, f).await
}

/// An error document of `kind`.
fn error_of(v: &Value, kind: &str) -> Result<String, String> {
    if v["error"]["kind"] == kind {
        Ok(format!("{kind}: {}", v["error"]["message"]))
    } else {
        Err(format!("want an error of kind {kind}: {v}"))
    }
}

/// A finished action document (`done`, not a plan).
fn done(v: &Value) -> Result<(), String> {
    if v.get("error").is_some() || v["done"] != true || v["dry_run"] != false {
        return Err(format!("not a finished action: {v}"));
    }
    Ok(())
}

/// A plan (`dry_run`, nothing done).
fn plan(v: &Value) -> Result<(), String> {
    if v.get("error").is_some() || v["dry_run"] != true || v["done"] != false {
        return Err(format!("not a plan: {v}"));
    }
    Ok(())
}

/// The running state of `dev status --quick`.
fn running(v: &Value) -> Result<String, String> {
    if v["state"] != "running" || v["quick"] != true {
        return Err(format!("not running: {v}"));
    }
    if v["nodes_up"] != v["nodes_total"] || v["nodes_total"].as_u64().unwrap_or(0) < 3 {
        return Err(format!("nodes {} of {}", v["nodes_up"], v["nodes_total"]));
    }
    Ok(format!("running, {} nodes", v["nodes_total"]))
}

/// A client of a test drive's long-lived key, from `dev keys`' entry: every field named (an
/// empty key was a client that was refused for its own emptiness).
fn key_client(drive: &Value) -> Result<azlin_proto::s3req::S3Client, String> {
    let field = |k: &str| {
        drive[k]
            .as_str()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("no {k} in {drive}"))
    };
    Ok(azlin_proto::s3req::S3Client::with_static_keys(
        field("endpoint")?,
        field("bucket")?,
        field("access_key_id")?,
        field("secret_access_key")?,
    ))
}

/// A put and a get of a small object through the load balancer with a test drive's long-lived
/// key (the nodes take a new key at their next poll: a few tries).
async fn key_works(drive: &Value) -> Result<String, String> {
    let s3 = key_client(drive)?;
    let http = super::http_client();
    let body = b"a test drive's first object".to_vec();
    let mut last = String::new();
    for _ in 0..20 {
        let now = azinit::util::now();
        let put = s3.put_object(now, "cli-test.txt", body.clone(), "text/plain", vec![]);
        match super::send(&http, put).await {
            Ok((200, _, _)) => {
                let get = s3.get_object(azinit::util::now(), "cli-test.txt", None, vec![]);
                return match super::send(&http, get).await {
                    Ok((200, _, got)) if got == body => Ok("put and get with its key".into()),
                    Ok((status, _, _)) => Err(format!("get: http {status}")),
                    Err(e) => Err(format!("get: {e}")),
                };
            }
            Ok((status, _, reply)) => {
                last = format!("put: http {status} {}", String::from_utf8_lossy(&reply));
            }
            Err(e) => last = format!("put: {e}"),
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Err(last)
}

/// Whether `drive`'s S3 key stops working within the nodes' poll (TESTREVIEW27 cli_dev.rs:276):
/// a deleted test drive's key must be refused (403), not merely gone from `dev keys`.
async fn key_refused(drive: &Value) -> Result<String, String> {
    let s3 = key_client(drive)?;
    let http = super::http_client();
    let mut last = String::new();
    // the nodes poll the control plane every few seconds in the dev environment
    for _ in 0..60 {
        let get = s3.get_object(azinit::util::now(), "cli-test.txt", None, vec![]);
        match super::send(&http, get).await {
            Ok((403, _, _)) => return Ok("its key is refused".into()),
            Ok((status, _, _)) => last = format!("get: http {status}"),
            Err(e) => last = format!("get: {e}"),
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Err(format!("the deleted drive's key still answers: {last}"))
}

/// The shared config `dev use-local` wrote: the local profile, the environment's token server,
/// the look untouched.
fn local_config(path: &Path, token: &str) -> Result<String, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let e = &v["endpoints"];
    if e["profile"] != "local" || e["token"] != token || v["mode"] != "dark" {
        return Err(format!("the config after use-local: {text}"));
    }
    Ok(format!("profile local, token {token}, the look kept"))
}

/// The local environment for testing apps, against the running environment `dev`.
pub async fn run(s: &mut Suite, dev: &DevView) {
    let quick = ["dev", "status", "--quick"];
    check(s, "dev status --quick", &quick, 0, running).await;
    check(s, "dev up when it is up", &["dev", "up"], 0, |v| {
        done(v)?;
        if v["result"]["already_up"] != true {
            return Err(format!("already_up: {v}"));
        }
        let env = &v["result"]["environment"];
        let n = env["nodes"].as_array().map_or(0, Vec::len);
        let log = env["nodes"][0]["log"].as_str().unwrap_or("");
        if n == 0 || !log.ends_with("s3d.log") {
            return Err(format!("the environment: {v}"));
        }
        Ok(format!("already up, {n} nodes with their logs"))
    })
    .await;
    let up_plan = ["dev", "up", "--dry-run"];
    check(s, "dev up --dry-run", &up_plan, 0, |v| {
        plan(v)?;
        let up = v["warnings"].to_string().contains("already up");
        up.then(|| "a plan: already up".to_string())
            .ok_or_else(|| format!("no 'already up' warning: {v}"))
    })
    .await;
    let wipe = ["dev", "down", "--wipe"];
    check(s, "dev down --wipe asks first", &wipe, 1, |v| {
        error_of(v, "needs_confirmation")
    })
    .await;
    let down_plan = ["dev", "down", "--dry-run"];
    check(s, "dev down --dry-run", &down_plan, 0, |v| {
        plan(v)?;
        let n = v["details"]["processes"].as_array().map_or(0, Vec::len);
        (n >= 3)
            .then(|| format!("{n} processes to stop"))
            .ok_or_else(|| format!("processes: {v}"))
    })
    .await;
    check(s, "still running", &quick, 0, running).await;
    let keys = ["dev", "keys"];
    let (token_url, endpoint) = (dev.dev.token_url.as_str(), dev.dev.endpoint.as_str());
    check(s, "dev keys", &keys, 0, |v| {
        if v["token_url"] != token_url || v["s3_endpoint"] != endpoint {
            return Err(format!("endpoints: {v}"));
        }
        let nodes = v["nodes"].as_array().map_or(0, Vec::len);
        (nodes == dev.nodes.len())
            .then(|| format!("token {token_url}, {nodes} nodes"))
            .ok_or_else(|| format!("nodes: {v}"))
    })
    .await;

    // a test drive: created, used through its key, listed masked and revealed, deleted
    let create = [
        "dev",
        "drive",
        "create",
        "--tier",
        "100GB",
        "--name",
        "cli test drive",
    ];
    let created = check(s, "dev drive create", &create, 0, |v| {
        done(v)?;
        let d = &v["result"]["drive"];
        if !d["id"].is_string() || d["secret_access_key"] != MASK || d["drive_token"] != MASK {
            return Err(format!("the drive, masked: {v}"));
        }
        Ok(format!("{} bucket {}", d["id"], d["bucket"]))
    })
    .await;
    let id = created["result"]["drive"]["id"]
        .as_str()
        .unwrap_or("d_none")
        .to_string();
    check(
        s,
        "dev keys lists it masked",
        &keys,
        0,
        |v| match drive_of(v, &id) {
            Some(d) if d["secret_access_key"] == MASK => Ok("masked".into()),
            other => Err(format!("{id}: {other:?}")),
        },
    )
    .await;
    let reveal = ["dev", "keys", "--show-secrets"];
    let revealed = check(s, "dev keys --show-secrets", &reveal, 0, |v| {
        let secret = drive_of(v, &id).and_then(|d| d["secret_access_key"].as_str());
        match secret {
            Some(x) if x != MASK && !x.is_empty() => Ok("revealed".into()),
            other => Err(format!("{id}: {other:?}")),
        }
    })
    .await;
    let drive = drive_of(&revealed, &id).cloned().unwrap_or(Value::Null);
    let works = key_works(&drive).await;
    s.run_text(
        "a test drive's S3 key works through the endpoint",
        || async { works },
    )
    .await;
    let delete = ["dev", "drive", "delete", id.as_str()];
    check(s, "dev drive delete asks first", &delete, 1, |v| {
        error_of(v, "needs_confirmation")
    })
    .await;
    let delete_plan = ["dev", "drive", "delete", id.as_str(), "--dry-run"];
    check(s, "dev drive delete --dry-run", &delete_plan, 0, |v| {
        plan(v)?;
        (v["destructive"] == true)
            .then(|| "a destructive plan".to_string())
            .ok_or_else(|| format!("{v}"))
    })
    .await;
    let delete_yes = ["dev", "drive", "delete", id.as_str(), "--yes"];
    check(s, "dev drive delete --yes", &delete_yes, 0, |v| {
        done(v).map(|()| format!("deleted {id}"))
    })
    .await;
    check(
        s,
        "dev keys no longer lists it",
        &keys,
        0,
        |v| match drive_of(v, &id) {
            None => Ok("gone".into()),
            Some(d) => Err(format!("still listed: {d}")),
        },
    )
    .await;
    let refused = key_refused(&drive).await;
    s.run_text("a deleted test drive's S3 key is refused", || async {
        refused
    })
    .await;

    // the shared Azlin config: a throwaway file, never the user's own
    let dir = std::env::temp_dir().join(format!("azctl-cli-config-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let config = dir.join("config.json");
    let before = json!({"mode": "dark", "endpoints": {"profile": "production"}});
    let _ = std::fs::write(&config, format!("{before:#}\n"));
    let path = config.display().to_string();
    let vars = [("AZLIN_CONFIG", path.as_str())];
    let token = dev.dev.token_url.clone();
    let local_plan = ["dev", "use-local", "--dry-run"];
    check_with(s, "dev use-local --dry-run", &local_plan, &vars, 0, |v| {
        plan(v)?;
        let after = &v["details"]["after"];
        if v["details"]["before"]["profile"] != "production" || after["profile"] != "local" {
            return Err(format!("before and after: {v}"));
        }
        Ok(format!("after {after}"))
    })
    .await;
    let unchanged = std::fs::read_to_string(&config)
        .unwrap_or_else(|e| format!("{} cannot be read: {e}", config.display()));
    s.run_text("a plan leaves the config alone", || async {
        if unchanged.contains("production") && !unchanged.contains("local") {
            Ok("unchanged".to_string())
        } else {
            Err(unchanged)
        }
    })
    .await;
    let use_local = ["dev", "use-local"];
    check_with(s, "dev use-local asks first", &use_local, &vars, 1, |v| {
        error_of(v, "needs_confirmation")
    })
    .await;
    let use_local_yes = ["dev", "use-local", "--yes"];
    check_with(s, "dev use-local --yes", &use_local_yes, &vars, 0, |v| {
        done(v)?;
        local_config(&config, &token)
    })
    .await;
    let backup = dir.join("config.json.before-local");
    let saved = std::fs::read_to_string(&backup)
        .unwrap_or_else(|e| format!("{} cannot be read: {e}", backup.display()));
    s.run_text("use-local keeps a copy of the file before", || async {
        if saved.contains("production") {
            Ok(format!("{} holds the production profile", backup.display()))
        } else {
            Err(format!("the copy: {saved:?}"))
        }
    })
    .await;
    check_with(s, "the light: the apps use local", &quick, &vars, 0, |v| {
        let apps = &v["apps_config"];
        (apps["uses_local"] == true)
            .then(|| "apps_config.uses_local".to_string())
            .ok_or_else(|| format!("apps_config: {apps}"))
    })
    .await;
    let back = ["dev", "use-default", "--yes"];
    check_with(s, "dev use-default --yes", &back, &vars, 0, |v| {
        done(v)?;
        let text = std::fs::read_to_string(&config).map_err(|e| e.to_string())?;
        let after: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        if after["endpoints"] != before["endpoints"] || after["mode"] != "dark" {
            return Err(format!("the config after use-default: {text}"));
        }
        if backup.exists() {
            return Err("the copy is still there".into());
        }
        Ok("the production profile is back, the copy gone".into())
    })
    .await;
    let _ = std::fs::remove_dir_all(&dir);

    // AzDrive is planned, never started (it would open a window)
    let open = ["dev", "open-azdrive", "--dry-run"];
    let (code, v, raw) = azctl_json(&open, &[]);
    s.run_text("dev open-azdrive --dry-run", || async {
        if code == 0 && v["dry_run"] == true {
            Ok(v["steps"][0]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(120)
                .collect())
        } else if code == 1 && v["error"]["kind"] == "not_found" {
            Ok(format!("no azul build here: {}", v["error"]["message"]))
        } else {
            Err(raw.chars().take(400).collect())
        }
    })
    .await;
    let logs = ["dev", "logs", "--lines", "3"];
    check(s, "dev logs has sqld's", &logs, 0, |v| {
        let names = v["files"].to_string();
        names
            .contains("\"sqld\"")
            .then(|| "sqld, lb, token, the nodes".to_string())
            .ok_or_else(|| format!("files: {names}"))
    })
    .await;
}

/// The test drive `id` of a `dev keys` document.
fn drive_of<'a>(keys: &'a Value, id: &str) -> Option<&'a Value> {
    keys["drives"].as_array()?.iter().find(|d| d["id"] == id)
}
