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

/// The commit of s3-tests the subset is run at (TESTREVIEW27 s3tests.rs:16: it was upstream's
/// HEAD of the day): 2026-10-12, "README: document the move into ceph/ceph", older than the
/// 14 days the supply chain waits. Its suite lives in `s3tests/` (upstream renamed
/// `s3tests_boto3` in 2025-10, which the old path never noticed).
pub const S3TESTS_PIN: &str = "5b3987116eca0b4b8fa57d6b10f3db57bab196b6";

/// The suite's file the subset selects from.
pub const S3TESTS_FILE: &str = "s3tests/functional/test_s3.py";

fn checkout() -> anyhow::Result<PathBuf> {
    let dir = cache_dir().join(format!("s3-tests-{}", &S3TESTS_PIN[..12]));
    let git = |args: &[&str]| -> anyhow::Result<std::process::Output> {
        Ok(crate::ctx::command("git")
            .arg("-C")
            .arg(&dir)
            .args(args)
            .output()?)
    };
    if !dir.join(S3TESTS_FILE).exists() {
        std::fs::create_dir_all(&dir)?;
        anyhow::ensure!(git(&["init", "-q"])?.status.success(), "git init failed");
        let fetched = git(&["fetch", "-q", "--depth", "1", S3TESTS_REPO, S3TESTS_PIN])?;
        anyhow::ensure!(
            fetched.status.success(),
            "git fetch {S3TESTS_REPO} {S3TESTS_PIN} failed (network?): {}",
            String::from_utf8_lossy(&fetched.stderr).trim()
        );
        anyhow::ensure!(
            git(&["checkout", "-q", "FETCH_HEAD"])?.status.success(),
            "git checkout {S3TESTS_PIN} failed"
        );
    }
    let head = git(&["rev-parse", "HEAD"])?;
    let head = String::from_utf8_lossy(&head.stdout).trim().to_string();
    anyhow::ensure!(
        head == S3TESTS_PIN,
        "{} is at {head}, not the pinned {S3TESTS_PIN}",
        dir.display()
    );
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
            .key_create(
                &star,
                &block,
                azlin_proto::creds::Perms::Rw,
                azlin_proto::units::Secs::hours(24),
            )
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
                .run_text("dev environment", || async { Err(e.to_string()) })
                .await;
            return suite;
        }
    };
    let dir = match checkout() {
        Ok(d) => d,
        Err(e) => {
            suite
                .run_text("ceph/s3-tests checkout", || async { Err(e.to_string()) })
                .await;
            return suite;
        }
    };
    let _ = ctl.node_config_set("s3tests_bucket_prefix", "s3t-").await;
    let keys = match wildcard_keys(ctl, &d).await {
        Ok(k) => k,
        Err(e) => {
            suite
                .run_text("wildcard keys", || async { Err(e.to_string()) })
                .await;
            return suite;
        }
    };
    tokio::time::sleep(std::time::Duration::from_secs(3)).await; // the nodes poll the new keys
    let conf = dir.join("azlin.conf");
    let _ = std::fs::write(&conf, config(&d, &keys[0], &keys[1]));
    // the subset as the repository has it: a missing or empty list selected everything or nothing
    let subset = iso_dir()
        .map(|i| i.join("tests").join("s3tests-subset.txt"))
        .map_err(|e| e.to_string())
        .and_then(|p| std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display())));
    let selectors: Vec<String> = match subset {
        Ok(text) => text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(String::from)
            .collect(),
        Err(e) => {
            suite.add("the s3-tests subset", std::time::Instant::now(), Err(e));
            return suite;
        }
    };
    if selectors.is_empty() {
        suite.add(
            "the s3-tests subset",
            std::time::Instant::now(),
            Err("it names no test".into()),
        );
        return suite;
    }
    // each selector selects a test of the checkout: a test renamed upstream shrank the subset
    // without a word (TESTREVIEW27 every_subset_selector_selects_a_test)
    let pytest = dir.join(".venv").join("bin").join("pytest");
    let mut empty = Vec::new();
    for sel in &selectors {
        let collected = crate::ctx::command(&pytest)
            .current_dir(&dir)
            .env("S3TEST_CONF", &conf)
            .args([
                "--collect-only",
                "-q",
                "-p",
                "no:cacheprovider",
                "-k",
                sel,
                S3TESTS_FILE,
            ])
            .output();
        let n = collected
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .filter(|l| l.contains("::"))
                    .count()
            })
            .unwrap_or(0);
        if n == 0 {
            empty.push(sel.clone());
        }
    }
    suite.add(
        "every selector of the subset selects a test of the checkout",
        std::time::Instant::now(),
        if empty.is_empty() {
            Ok(format!("{} selectors", selectors.len()))
        } else {
            Err(format!("selecting nothing: {empty:?}"))
        },
    );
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
            S3TESTS_FILE,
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
            // at least one test passed per selector
            let words: Vec<&str> = summary
                .split(|c: char| c.is_whitespace() || c == ',')
                .filter(|w| !w.is_empty())
                .collect();
            let passed: usize = words
                .windows(2)
                .find(|w| w[1] == "passed")
                .and_then(|w| w[0].parse().ok())
                .unwrap_or(0);
            let want = selectors.len();
            suite
                .run_text(
                    &format!("{} selected tests", selectors.len()),
                    || async move {
                        if !o.status.success() {
                            Err(format!("{summary}; failed: {}", failed.join(", ")))
                        } else if passed < want {
                            Err(format!("{summary}: {passed} passed for {want} selectors"))
                        } else {
                            Ok(summary)
                        }
                    },
                )
                .await;
        }
        Err(e) => {
            suite
                .run_text("pytest", || async { Err(e.to_string()) })
                .await
        }
    }
    suite
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TESTREVIEW27 s3tests.rs:16: the suite is fetched at one commit, named in full, and the
    /// file it runs is the one that commit has (`s3tests/`, not the `s3tests_boto3/` upstream
    /// renamed away); a checkout at another commit is refused by `checkout`.
    #[test]
    fn s3tests_run_at_their_pin() {
        assert_eq!(S3TESTS_PIN.len(), 40);
        assert!(S3TESTS_PIN
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()));
        assert!(S3TESTS_FILE.starts_with("s3tests/") && !S3TESTS_FILE.contains("boto3"));
        let (clones_head, runs_naming_the_file) = pin_findings(include_str!("s3tests.rs"));
        assert!(!clones_head, "a clone of upstream's HEAD");
        assert_eq!(
            runs_naming_the_file, 2,
            "both pytest runs name the pinned file"
        );
    }

    /// What the pin test reads of a source file's code - test items and comments blanked wherever they
    /// stand (`pins::gate::code`), so the code below a test module is read and a test module's own
    /// text is not: whether it clones upstream's HEAD, and how many of its calls name the pinned file.
    fn pin_findings(src: &str) -> (bool, usize) {
        let code = azlin_proto::pins::gate::code(src);
        (
            code.contains("\"--depth\", \"1\", S3TESTS_REPO]"),
            code.matches("S3TESTS_FILE,").count(),
        )
    }

    /// X-DELTA-OPS-CMD-10: the pin test's reader reads the code below a test module and not what is in
    /// one. The cut it replaced (a `find` of the module's header on the file's text) ended the file at
    /// the first test module, so a clone of upstream's HEAD below one passed (the planted violations).
    #[test]
    fn x_delta_ops_cmd_10_the_pin_reader_reads_past_a_test_module_and_not_into_one() {
        let clone = "git(&[\"clone\", \"--depth\", \"1\", S3TESTS_REPO]);";
        // planted: the clone below a declared test module, and below an inline one
        for tests in [
            "#[cfg(test)]\nmod tests;\n",
            "#[cfg(test)]\nmod tests {\n    fn t() {}\n}\n",
        ] {
            let src = format!("{tests}fn fetch() {{\n    {clone}\n}}\n");
            assert_eq!(pin_findings(&src), (true, 0), "{tests:?}");
        }
        // in a test module only, or in a comment: not the code's
        let inside = format!(
            "fn fetch() {{}}\n#[cfg(test)]\nmod tests {{\n    fn t() {{\n        {clone}\n        run(S3TESTS_FILE, 1);\n    }}\n}}\n// {clone}\n"
        );
        assert_eq!(pin_findings(&inside), (false, 0));
        // two test modules with the pinned runs between and around them, a crate attribute that names
        // test above (no test module)
        let between = "#![cfg_attr(test, allow(dead_code))]\n#[cfg(test)]\nmod a {}\nfn one() { run(S3TESTS_FILE, 1); }\n#[cfg(test)]\nmod b { fn t() { run(S3TESTS_FILE, 9); } }\nfn two() { run(S3TESTS_FILE, 2); }\n";
        assert_eq!(pin_findings(between), (false, 2));
        // clean: the pinned clone, no unpinned one
        assert_eq!(
            pin_findings("fn fetch() { git(&[\"clone\", S3TESTS_REPO]); }\n"),
            (false, 0)
        );
    }
}
