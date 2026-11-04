//! `azctl test ...` (§16.2): every suite is a list of named checks with evidence, printed as one screen,
//! and the exit code is non-zero on any failure. CI and the Mac run the same commands.
// the harness reads the answers of the nodes and mocks it runs itself, in full: what it checks
// (ARCH27 RF9: the bound is for the product's reads)
#![allow(clippy::disallowed_methods)]

pub mod acme_mock;
pub mod chaos;
pub mod chaos_ops;
pub mod chaos_tls;
pub mod chaos_v1;
pub mod cli;
pub mod cli_dev;
pub mod contract;
pub mod dev_helpers;
pub mod differential;
pub mod e2e;
pub mod e2e_archive;
pub mod fake_dns;
pub mod gui;
pub mod image_store;
pub mod invariants;
pub mod isolation;
pub mod kernel;
pub mod linearizability;
pub mod load;
pub mod money;
pub mod overflow;
pub mod proof;
pub mod purchase;
pub mod s3tests;
#[cfg(feature = "dev")]
pub mod sim;
#[cfg(feature = "dev")]
pub mod sim_store;
pub mod soak;
pub mod store_view;
pub mod warp;

use std::time::Instant;

use azlin_proto::s3req::{S3Client, SignedRequest};
use serde::Serialize;

/// How a check ended. Only `Passed` passes a run: a skipped or pending check fails it unless its
/// reason is allowed ([`proof::allowed_unrun`]), so a scenario that did not run is never counted
/// as one that passed (ARCH27 RF11: "skipped" and "pending" read as passes, and CI stayed green
/// over scenarios that never ran).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Passed,
    Failed,
    /// Not run here, with why (a VM run cannot edit a node's files).
    Skipped,
    /// Not run yet: the environment lacks what it needs, or a known open bug holds it.
    Pending,
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub name: String,
    /// The check passed (`outcome` is `Passed`).
    pub ok: bool,
    pub outcome: Outcome,
    pub detail: String,
    pub ms: azlin_proto::units::Millis,
}

#[derive(Debug, Default, Serialize)]
pub struct Suite {
    pub name: String,
    pub checks: Vec<Check>,
}

impl Suite {
    pub fn new(name: &str) -> Suite {
        Suite {
            name: name.into(),
            checks: vec![],
        }
    }

    pub fn add(&mut self, name: &str, started: Instant, r: Result<String, String>) {
        let (outcome, detail) = match r {
            Ok(d) => (Outcome::Passed, d),
            Err(e) => (Outcome::Failed, e),
        };
        self.record(name, started, outcome, detail);
    }

    /// A check that was not run here, and why: it fails the run unless the reason is allowed.
    pub fn skip(&mut self, name: &str, why: &str) {
        self.record(name, Instant::now(), Outcome::Skipped, why.to_string());
    }

    /// A check that cannot run yet, and why: it fails the run unless the reason is allowed.
    pub fn pending(&mut self, name: &str, why: &str) {
        self.record(name, Instant::now(), Outcome::Pending, why.to_string());
    }

    fn record(&mut self, name: &str, started: Instant, outcome: Outcome, detail: String) {
        let ms = azlin_proto::units::Millis::from_duration(started.elapsed());
        let tag = match outcome {
            Outcome::Passed => "ok  ",
            Outcome::Failed => "FAIL",
            Outcome::Skipped if proof::allowed_unrun(&detail).is_some() => "skip",
            Outcome::Pending if proof::allowed_unrun(&detail).is_some() => "pend",
            Outcome::Skipped => "SKIP",
            Outcome::Pending => "PEND",
        };
        say!(
            "  {tag} {:<52} {:>6} ms  {}",
            name,
            ms.get(),
            truncate(&detail, 90)
        );
        self.checks.push(Check {
            name: name.into(),
            ok: outcome == Outcome::Passed,
            outcome,
            detail,
            ms,
        });
    }

    pub async fn run<F, Fut>(&mut self, name: &str, f: F)
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<String, String>>,
    {
        let started = Instant::now();
        let r = f().await;
        self.add(name, started, r);
    }

    /// Checks that failed (what a scenario's later steps depend on).
    pub fn failed(&self) -> usize {
        self.checks
            .iter()
            .filter(|c| c.outcome == Outcome::Failed)
            .count()
    }

    /// Checks that fail the run: the failed ones, and the skipped or pending ones whose reason is
    /// not allowed.
    pub fn failing(&self) -> usize {
        self.checks.iter().filter(|c| fails_run(c)).count()
    }
}

/// Whether `c` fails a run: it failed, or it did not run for a reason that is not allowed.
pub fn fails_run(c: &Check) -> bool {
    match c.outcome {
        Outcome::Passed => false,
        Outcome::Failed => true,
        Outcome::Skipped | Outcome::Pending => proof::allowed_unrun(&c.detail).is_none(),
    }
}

pub fn truncate(s: &str, n: usize) -> String {
    let s = s.replace('\n', " ");
    if s.chars().count() <= n {
        s
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

/// What says nothing ran: no suite at all, or a suite without a single check.
pub fn nothing_ran(suites: &[Suite]) -> Vec<String> {
    if suites.is_empty() {
        return vec!["no suite ran".into()];
    }
    suites
        .iter()
        .filter(|s| s.checks.is_empty())
        .map(|s| format!("{}: no check ran", s.name))
        .collect()
}

/// One-screen summary and the exit code.
pub fn summary(suites: &[Suite]) -> i32 {
    say!();
    say!("{:<34} {:>6} {:>6}", "suite", "passed", "failed");
    let mut failed = 0;
    for s in suites {
        let f = s.failing();
        failed += f;
        let passed = s.checks.iter().filter(|c| c.ok).count();
        say!(
            "{:<34} {:>6} {:>6}{}",
            s.name,
            passed,
            f,
            if f > 0 { "  <--" } else { "" }
        );
    }
    // nothing ran is no pass: no suite (an `--only` that matched none), or a suite without a
    // check (TESTREVIEW27 an_only_that_matches_nothing_fails)
    let empty = nothing_ran(suites);
    for e in &empty {
        say!("{e}  <--");
    }
    failed += empty.len();
    // a load nobody stopped had its writes never checked (ARCH27 RF11: two scenarios never
    // called finish, and their invariants never ran)
    let unchecked = load::unfinished();
    if unchecked > 0 {
        failed += unchecked;
        say!("{unchecked} load(s) were never finished: their writes were never checked  <--");
    }
    say!();
    for c in suites.iter().flat_map(|s| &s.checks).filter(|c| !c.ok) {
        if let Some(why) = proof::allowed_unrun(&c.detail).filter(|_| !fails_run(c)) {
            say!(
                "  not run (allowed: {why}): {}: {}",
                c.name,
                truncate(&c.detail, 200)
            );
        }
    }
    if failed == 0 {
        say!("result: ok ({} suites)", suites.len());
        0
    } else {
        say!("result: FAILED ({failed} checks)");
        for s in suites {
            for c in s.checks.iter().filter(|c| fails_run(c)) {
                say!("  {} / {}: {}", s.name, c.name, truncate(&c.detail, 600));
            }
        }
        1
    }
}

pub type Reply = (u16, Vec<(String, String)>, Vec<u8>);

/// Sends a signed request: azinit's sender, the one implementation (REVIEW-AZCTL D1).
pub async fn send(http: &reqwest::Client, r: SignedRequest) -> anyhow::Result<Reply> {
    azinit::util::http::send_signed_any(http, r).await
}

pub fn header<'a>(h: &'a [(String, String)], name: &str) -> Option<&'a str> {
    h.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// The process's HTTP client ([`crate::ctl::http::shared`]).
pub fn http_client() -> reqwest::Client {
    super::http::shared()
}

/// What a suite runs against.
#[derive(Clone)]
pub struct Target {
    pub endpoint: String,
    pub nodes: Vec<String>,
    pub bucket: String,
    pub client: S3Client,
    pub http: reqwest::Client,
    pub now: fn() -> i64,
    pub token_url: Option<String>,
}

impl Target {
    pub fn for_node(&self, url: &str) -> S3Client {
        let mut c = self.client.clone();
        c.endpoint = url.trim_end_matches('/').to_string();
        c
    }
}

#[cfg(test)]
mod summary_tests {
    use super::*;

    /// TESTREVIEW27 testing/mod.rs:125: no suite, or a suite without a check, read
    /// "result: ok" and exited 0.
    #[test]
    fn an_only_that_matches_nothing_fails() {
        assert_eq!(nothing_ran(&[]), vec!["no suite ran".to_string()]);
        assert_eq!(summary(&[]), 1);
        let empty = Suite::new("e2e/empty");
        assert_eq!(nothing_ran(std::slice::from_ref(&empty)).len(), 1);
        assert_eq!(summary(&[empty]), 1);
        let mut one = Suite::new("e2e/one");
        one.add("a check", Instant::now(), Ok("fine".into()));
        assert!(nothing_ran(&[one]).is_empty());
    }
}

/// ARCH27 RF1/RF11 acceptance gates over the harness's own sources.
#[cfg(test)]
mod gate_tests {
    /// Every `.rs` file under ctl/testing, with its text (test-only files left out).
    fn harness_sources() -> Vec<(String, String)> {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).expect("the harness").flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs")
                    && !p.to_string_lossy().ends_with("_tests.rs")
                {
                    out.push(p);
                }
            }
        }
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ctl/testing");
        let mut files = Vec::new();
        walk(&root, &mut files);
        files
            .into_iter()
            .map(|p| {
                let name = p
                    .strip_prefix(&root)
                    .unwrap_or(&p)
                    .to_string_lossy()
                    .to_string();
                let text = std::fs::read_to_string(&p).expect("a harness file");
                // the production code: a test module at the end is cut off
                let code = text
                    .find("#[cfg(test)]\nmod ")
                    .map_or(text.as_str(), |at| &text[..at])
                    .to_string();
                (name, code)
            })
            .collect()
    }

    /// ARCH27 RF11: no harness observation defaults to empty. An observation that was missing
    /// (a field of a node's or the token server's answer, a status that did not come) read as
    /// "none", and a check for "none" passed over nothing. What is left are inputs and the
    /// simulation's own state, each named here with why; a new `unwrap_or_default` fails this
    /// until it is either an error or listed.
    #[test]
    fn rf11_no_harness_observation_defaults_to_empty() {
        const ALLOWED: &[(&str, &str, &str)] = &[
            ("sim_store.rs", "                .unwrap_or_default();", "a server's key in the simulation's own setup (3 uses: the key map, the strays of a disk the simulation holds)"),
            ("sim_store.rs", "let rows = self.rows.get(from..).unwrap_or_default();", "a slice from at most its length"),
            ("chaos_ops.rs", "let half = original.get(..original.len() / 2).unwrap_or_default();", "the half of the harness's own node.toml text"),
            ("kernel.rs", "let console = || std::fs::read_to_string(dir.join(\"console.log\")).unwrap_or_default();", "the console's lines are only looked for: an unreadable console finds none, which fails"),
            ("load.rs", "whole.get(s..e).map(<[u8]>::to_vec).unwrap_or_default()", "a range of the load's own body"),
            ("acme_mock.rs", "                        .unwrap_or_default();", "the mock CA reading a request"),
            ("contract.rs", "        .unwrap_or_default()", "an absent list of names (no switches) is the contract's empty list"),
            ("dev_helpers.rs", "let text = r.text().await.unwrap_or_default();", "the body of a refusal, only shown"),
            ("warp.rs", "let out = out_dir().unwrap_or_default().join(\"warp\");", "a build directory, an input"),
            ("chaos_v1/ops.rs", "        .unwrap_or_default();", "parsing the harness's own endpoint"),
            ("chaos_v1/ops.rs", "let addr = rest.split(['/', '?']).next().unwrap_or_default();", "parsing the harness's own endpoint"),
            ("e2e.rs", "                        .unwrap_or_default(),", "a client's absent session token for a tool's environment (2 uses)"),
            ("chaos_v1/review27.rs", "let asked = crate::ctx::var(RUN_OPEN_ENV).unwrap_or_default();", "an environment switch, an input"),
        ];
        let mut found = Vec::new();
        for (name, text) in harness_sources() {
            for line in text.lines() {
                if line.contains("unwrap_or_default") && !line.trim_start().starts_with("//") {
                    found.push((name.replace('\\', "/"), line.to_string()));
                }
            }
        }
        let unlisted: Vec<&(String, String)> = found
            .iter()
            .filter(|(f, l)| {
                !ALLOWED
                    .iter()
                    .any(|(af, al, _)| f == af && l.trim() == al.trim())
            })
            .collect();
        assert!(
            unlisted.is_empty(),
            "observations that default to empty (make them errors, or list an input with why): {unlisted:#?}"
        );
        // the list is no wider than the code: 15 uses
        assert_eq!(found.len(), 15, "{found:#?}");
    }

    /// ARCH27 RF1: the harness reads a node's admin documents through their types
    /// (azlin_proto::admin_doc), never a `Value` by field name: no admin path's answer is parsed
    /// into a `Value` within the statements that fetch it, and `admin_json` is gone.
    #[test]
    fn rf1_no_admin_document_is_read_as_a_value() {
        let mut bad = Vec::new();
        for (name, text) in harness_sources() {
            assert!(
                !text.contains("fn admin_json"),
                "{name}: admin_json is back"
            );
            let flat: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let stmts: Vec<&str> = flat.split(';').collect();
            for (i, s) in stmts.iter().enumerate() {
                let fetches = s.contains("\"/admin/")
                    && (s.contains("admin_post(") || s.contains(".admin(") || s.contains(".get("));
                if !fetches {
                    continue;
                }
                let window = stmts[i..(i + 3).min(stmts.len())].join(";");
                for value in [
                    ": Value =",
                    ": serde_json::Value =",
                    "::<Value>",
                    "::<serde_json::Value>",
                    "admin_doc::<Value>",
                ] {
                    if window.contains(value) {
                        bad.push(format!(
                            "{name}: {}",
                            s.chars().take(160).collect::<String>()
                        ));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "admin documents read as a Value: {bad:#?}");
    }
}
