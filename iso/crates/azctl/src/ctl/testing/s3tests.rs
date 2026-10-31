//! `azctl test s3tests --processes` (§16.5): the subset of Ceph's `s3-tests` that matches §6, run with
//! pytest against the dev cluster. The suite creates buckets, which our API does not offer (buckets
//! come from the token server), so the dev nodes accept CreateBucket / DeleteBucket under
//! `AZLIN_TEST_HOOKS` for a long-lived key bound to `*` (the wildcard key exists only there). The test
//! list lives in `iso/tests/s3tests-subset.txt`; a line is a pytest node id or a `-k` expression.

use std::path::PathBuf;

use super::super::build::{cache_dir, iso_dir};
use super::super::control::Ctl;
use super::super::dev::{self, DevJson};
use super::Suite;

pub const S3TESTS_REPO: &str = "https://github.com/ceph/s3-tests.git";

fn checkout() -> anyhow::Result<PathBuf> {
    let dir = cache_dir().join("s3-tests");
    if !dir.join("s3tests_boto3").exists() {
        let st = crate::ctx::command("git")
            .args(["clone", "-q", "--depth", "1", S3TESTS_REPO])
            .arg(&dir)
            .status()?;
        anyhow::ensure!(st.success(), "git clone {S3TESTS_REPO} failed (network?)");
    }
    let venv = dir.join(".venv");
    if !venv.join("bin").join("pytest").exists() {
        let st = crate::ctx::command("python3")
            .args(["-m", "venv"])
            .arg(&venv)
            .status()?;
        anyhow::ensure!(st.success(), "python3 -m venv failed");
        let st = crate::ctx::command(venv.join("bin").join("pip"))
            .args(["install", "-q", "-r"])
            .arg(dir.join("requirements.txt"))
            .status()?;
        anyhow::ensure!(st.success(), "pip install -r requirements.txt failed");
    }
    Ok(dir)
}

/// Two wildcard keys (main and alt users) on the dev block, as the suite expects.
async fn wildcard_keys(ctl: &Ctl, d: &DevJson) -> anyhow::Result<[(String, String); 2]> {
    let block = ctl.block_by_name(&d.block).await?;
    // the wildcard "bucket" row the keys reference (test hooks only)
    let star = match ctl
        .buckets(Some(block.id))
        .await?
        .into_iter()
        .find(|b| b.name == "*")
    {
        Some(b) => b,
        None => {
            ctl.bucket_create(
                "*",
                &block,
                azlin_proto::units::ByteSize::tb(1),
                false,
                azlin_proto::units::Days::new(14),
            )
            .await?
        }
    };
    let mut out = Vec::new();
    for _ in 0..2 {
        let (id, secret) = ctl
            .key_create(&star, &block, azlin_proto::creds::Perms::Rw, 86_400)
            .await?;
        out.push((id, secret));
    }
    Ok([out.remove(0), out.remove(0)])
}

fn config(d: &DevJson, main: &(String, String), alt: &(String, String)) -> String {
    let (host, port) = d
        .endpoint
        .trim_start_matches("http://")
        .split_once(':')
        .map(|(h, p)| (h.to_string(), p.to_string()))
        .unwrap_or(("127.0.0.1".into(), "9000".into()));
    format!(
        "[DEFAULT]\nhost = {host}\nport = {port}\nis_secure = False\nssl_verify = False\n\n[fixtures]\nbucket prefix = s3t-{{random}}-\n\n[s3 main]\ndisplay_name = azlin-main\nuser_id = azlin-main\nemail = main@example.invalid\napi_name = default\naccess_key = {}\nsecret_key = {}\nlc_debug_interval = 2\n\n[s3 alt]\ndisplay_name = azlin-alt\nuser_id = azlin-alt\nemail = alt@example.invalid\naccess_key = {}\nsecret_key = {}\n\n[s3 tenant]\ndisplay_name = azlin-tenant\nuser_id = azlin-tenant\nemail = tenant@example.invalid\naccess_key = {}\nsecret_key = {}\ntenant = azlin\n\n[iam]\naccess_key = {}\nsecret_key = {}\n",
        main.0, main.1, alt.0, alt.1, alt.0, alt.1, main.0, main.1
    )
}

pub async fn run(ctl: &Ctl) -> Suite {
    let mut suite = Suite::new("s3tests");
    let d = match dev::load_dev() {
        Ok(d) => d,
        Err(e) => {
            suite
                .run("dev environment", || async { Err(e.to_string()) })
                .await;
            return suite;
        }
    };
    let dir = match checkout() {
        Ok(d) => d,
        Err(e) => {
            suite
                .run("ceph/s3-tests checkout", || async { Err(e.to_string()) })
                .await;
            return suite;
        }
    };
    let _ = ctl.node_config_set("s3tests_bucket_prefix", "s3t-").await;
    let keys = match wildcard_keys(ctl, &d).await {
        Ok(k) => k,
        Err(e) => {
            suite
                .run("wildcard keys", || async { Err(e.to_string()) })
                .await;
            return suite;
        }
    };
    tokio::time::sleep(std::time::Duration::from_secs(3)).await; // the nodes poll the new keys
    let conf = dir.join("azlin.conf");
    let _ = std::fs::write(&conf, config(&d, &keys[0], &keys[1]));
    let subset = std::fs::read_to_string(
        iso_dir()
            .map(|i| i.join("tests").join("s3tests-subset.txt"))
            .unwrap_or_default(),
    )
    .unwrap_or_default();
    let selectors: Vec<String> = subset
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect();
    let expr = selectors
        .iter()
        .map(|s| format!("({s})"))
        .collect::<Vec<_>>()
        .join(" or ");
    let out = crate::ctx::command(dir.join(".venv").join("bin").join("pytest"))
        .current_dir(&dir)
        .env("S3TEST_CONF", &conf)
        .args([
            "-q",
            "-p",
            "no:cacheprovider",
            "--timeout",
            "120",
            "-k",
            &expr,
            "s3tests_boto3/functional/test_s3.py",
        ])
        .output();
    match out {
        Ok(o) => {
            let text = format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
            let summary = text
                .lines()
                .rev()
                .find(|l| l.contains("passed") || l.contains("failed") || l.contains("error"))
                .unwrap_or("")
                .trim()
                .to_string();
            let failed: Vec<String> = text
                .lines()
                .filter(|l| l.starts_with("FAILED "))
                .map(|l| {
                    l.trim_start_matches("FAILED ")
                        .split(" - ")
                        .next()
                        .unwrap_or(l)
                        .to_string()
                })
                .collect();
            suite
                .run(
                    &format!("{} selected tests", selectors.len()),
                    || async move {
                        if o.status.success() {
                            Ok(summary)
                        } else {
                            Err(format!("{summary}; failed: {}", failed.join(", ")))
                        }
                    },
                )
                .await;
        }
        Err(e) => suite.run("pytest", || async { Err(e.to_string()) }).await,
    }
    suite
}
