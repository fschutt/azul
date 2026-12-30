//! `azctl test ...` (§16.2): every suite is a list of named checks with evidence, printed as one screen,
//! and the exit code is non-zero on any failure. CI and the Mac run the same commands.
// the harness reads the answers of the nodes and mocks it runs itself, in full: what it checks
// (ARCH27 RF9: the bound is for the product's reads)
#![allow(clippy::disallowed_methods)]

pub mod acme_mock;
pub mod burglar;
pub mod chaos;
pub mod chaos_ops;
pub mod chaos_tls;
pub mod chaos_v1;
pub mod cli;
pub mod cli_dev;
pub mod contract;
#[cfg(test)]
pub(crate) mod cuts;
#[cfg(test)]
mod desync;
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
#[cfg(all(feature = "dev", feature = "native-test"))]
pub mod native_e2e;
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
pub mod window;

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Instant;

use azlin_proto::outcome::Evidence;
use azlin_proto::s3req::{S3Client, SignedRequest};
use serde::Serialize;

use proof::Unrun;
use window::Verdict;

/// How a check ended. Only `Passed` passes a run: a skipped or pending check fails it unless its
/// call site names a reason from the closed list ([`Unrun`]; X-AR3-NE2: the sentence is never
/// read), so a scenario that did not run is never counted as one that passed (ARCH27 RF11:
/// "skipped" and "pending" read as passes, and CI stayed green over scenarios that never ran).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Passed,
    Failed,
    /// A precondition ([`Suite::given`]) that did not hold: the scenario never reached the state
    /// in which the property it judges could fail, which is the scenario's fault and not the
    /// product's. It fails the run, and what would have passed after it is skipped (ARCH28 RF15
    /// step 2).
    Setup,
    /// Not run here, with why (a VM run cannot edit a node's files).
    Skipped,
    /// Not run yet: the environment lacks what it needs, or a known open bug holds it.
    Pending,
    /// An oracle that found nothing inside the window of a fault that fired ([`Verdict::NotRun`]):
    /// the check never reached the state in which its property could fail. It is never a pass, it
    /// fails the run, and the summary counts it (ARCH31-2).
    NotRun,
}

/// What a passing check rests on (ARCH28 RF15, class K30): a pass is an observation, not a
/// sentence. The summary counts each kind, so a run that passes on free text shows it.
///
/// The scenarios return [`Evidence`] file by file (B30-ORACLES-A and -B); until they do, most
/// passes are [`Basis::Text`] and the summary says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    /// It looked at this many things and found what its detail says ([`Evidence::looked`]).
    Observed(u64),
    /// It looked at nothing, on purpose, and says why ([`Evidence::vacuous`]); the summary lists
    /// the reasons.
    Vacuous(&'static str),
    /// A sentence and no count: the legacy form ([`Suite::run_text`], [`Suite::add`]). It is
    /// counted per file by `ar3_3_legacy_passes_only_shrink`, which only goes down as the scenarios
    /// move to [`Suite::run`].
    Text,
}

impl Basis {
    /// What the evidence of a check says it rests on.
    fn of(e: &Evidence) -> Basis {
        if e.is_vacuous() {
            Basis::Vacuous(e.of())
        } else {
            Basis::Observed(e.seen())
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub name: String,
    /// The check passed (`outcome` is `Passed`).
    pub ok: bool,
    pub outcome: Outcome,
    /// What a pass rests on; none for a check that did not pass. A pass recorded without one
    /// (a hand-made `Check`) counts as free text.
    pub basis: Option<Basis>,
    /// Why a check that did not run may stay unrun without failing the run: the reason the call
    /// site named ([`Suite::skip_for`], [`Suite::pending_for`]). None for every other check, and
    /// a skipped or pending check without one fails the run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unrun: Option<Unrun>,
    pub detail: String,
    pub ms: azlin_proto::units::Millis,
}

#[derive(Debug, Default, Serialize)]
pub struct Suite {
    pub name: String,
    pub checks: Vec<Check>,
    /// The ways the environment this suite ran against differs from production
    /// (`DevJson::shape`, REVIEW28 X-AR4-9, X-AR4-13): a result obtained here was obtained under
    /// these. Empty against an environment that was not announced ([`announce_shape`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shape: Vec<&'static str>,
    /// Whether the line that names the shape was printed.
    #[serde(skip)]
    told: bool,
    /// The first precondition that did not hold ([`Suite::given`]): a check that would pass after
    /// it is recorded as skipped.
    #[serde(skip)]
    setup: Option<String>,
}

/// The shape of the environment the test command loaded, set by [`announce_shape`].
static ANNOUNCED_SHAPE: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// The test command has loaded its environment: every suite made from now on names the ways it
/// differs from production, as its first line (`DevJson::shape`; the local stack is the one
/// environment of the machine, so the shape is the process's, not a run's).
pub fn announce_shape(dev: &super::dev::DevJson) {
    *ANNOUNCED_SHAPE.lock().unwrap_or_else(|p| p.into_inner()) = dev.shape();
}

/// The line that opens a suite's output when its environment differs from production.
fn shape_line(name: &str, shape: &[&str]) -> String {
    format!("== {name}  not production: {}", shape.join(", "))
}

impl Suite {
    pub fn new(name: &str) -> Suite {
        let shape = ANNOUNCED_SHAPE
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        Suite::under(name, shape)
    }

    /// A suite that ran against an environment of this shape ([`Suite::new`] takes the announced
    /// one).
    pub(crate) fn under(name: &str, shape: Vec<&'static str>) -> Suite {
        Suite {
            name: name.into(),
            checks: vec![],
            shape,
            told: false,
            setup: None,
        }
    }

    /// The first precondition of the suite that did not hold, if one did not.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn setup_failed(&self) -> Option<&str> {
        self.setup.as_deref()
    }

    /// Records a check that already ran, on a sentence: the legacy form. An `Ok` is a pass whose
    /// basis is [`Basis::Text`] (counted by `ar3_3_legacy_passes_only_shrink`); an `Err` is a
    /// failure and costs nothing. A check that looked at something goes through
    /// [`Suite::add_evidence`].
    pub fn add(&mut self, name: &str, started: Instant, r: Result<String, String>) {
        match r {
            Ok(d) => self.record(name, started, Outcome::Passed, Some(Basis::Text), d, None),
            Err(e) => self.record(name, started, Outcome::Failed, None, e, None),
        }
    }

    /// Records a check that already ran and returned its [`Evidence`]: a pass rests on what it
    /// looked at, and an `Err` (also the "nothing observed" of `Evidence::looked(0, ..)`) fails.
    pub fn add_evidence(&mut self, name: &str, started: Instant, r: Result<Evidence, String>) {
        match r {
            Ok(e) => self.record(
                name,
                started,
                Outcome::Passed,
                Some(Basis::of(&e)),
                e.to_string(),
                None,
            ),
            Err(e) => self.record(name, started, Outcome::Failed, None, e, None),
        }
    }

    /// A check that was not run here, and why: it FAILS the run. No sentence is a reason; a check
    /// that may stay unrun by design names one of [`Unrun`] through [`Suite::skip_for`].
    pub fn skip(&mut self, name: &str, why: &str) {
        self.record(
            name,
            Instant::now(),
            Outcome::Skipped,
            None,
            why.to_string(),
            None,
        );
    }

    /// A check that was not run here, by design: `why` is one of the closed list ([`Unrun`]),
    /// `detail` says what, in words. It does not fail the run, and the summary lists it.
    pub fn skip_for(&mut self, name: &str, why: Unrun, detail: &str) {
        self.record(
            name,
            Instant::now(),
            Outcome::Skipped,
            None,
            detail.to_string(),
            Some(why),
        );
    }

    /// A check that cannot run yet, and why: it FAILS the run, unless it is held for a reason of
    /// the closed list ([`Suite::pending_for`]).
    pub fn pending(&mut self, name: &str, why: &str) {
        self.record(
            name,
            Instant::now(),
            Outcome::Pending,
            None,
            why.to_string(),
            None,
        );
    }

    /// A check held back by design: `why` is one of the closed list ([`Unrun`]) (a mode that is
    /// not built, an open finding that holds its scenario). It does not fail the run.
    pub fn pending_for(&mut self, name: &str, why: Unrun, detail: &str) {
        self.record(
            name,
            Instant::now(),
            Outcome::Pending,
            None,
            detail.to_string(),
            Some(why),
        );
    }

    fn record(
        &mut self,
        name: &str,
        started: Instant,
        outcome: Outcome,
        basis: Option<Basis>,
        detail: String,
        unrun: Option<Unrun>,
    ) {
        let ms = azlin_proto::units::Millis::from_duration(started.elapsed());
        // a pass after a precondition that did not hold is no pass: the property could not have
        // failed there, so it is skipped, never passed (ARCH28 RF15 step 2)
        let (outcome, basis, detail, unrun) = match (&self.setup, outcome) {
            (Some(given), Outcome::Passed) => (
                Outcome::Skipped,
                None,
                format!(
                    "skipped: the precondition \"{given}\" did not hold, so this proves nothing"
                ),
                None,
            ),
            _ => (outcome, basis, detail, unrun),
        };
        let tag = match outcome {
            Outcome::Passed => "ok  ",
            Outcome::Failed => "FAIL",
            Outcome::Setup => "SETUP",
            Outcome::Skipped if unrun.is_some() => "skip",
            Outcome::Pending if unrun.is_some() => "pend",
            Outcome::Skipped => "SKIP",
            Outcome::Pending => "PEND",
            Outcome::NotRun => "NOTRUN",
        };
        // the first line of the suite's output says what it ran against
        if !self.told && !self.shape.is_empty() {
            say!("{}", shape_line(&self.name, &self.shape));
        }
        self.told = true;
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
            basis,
            unrun,
            detail,
            ms,
        });
    }

    /// Runs a check and records it. It passes with the [`Evidence`] it returns and fails with the
    /// `Err` it returns, so a check that looked at nothing cannot pass: `Evidence::looked(0, ..)`
    /// is the failure "nothing observed", and only `Evidence::vacuous` passes over nothing, by a
    /// reason the summary lists (ARCH28 RF15, class K30).
    pub async fn run<F, Fut>(&mut self, name: &str, f: F)
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<Evidence, String>>,
    {
        let started = Instant::now();
        let r = f().await;
        self.add_evidence(name, started, r);
    }

    /// The legacy form of [`Suite::run`]: the check returns a sentence, and any sentence passes,
    /// also one about nothing. It is kept so a scenario moves to [`Suite::run`] file by file, and
    /// counted: `ar3_3_legacy_passes_only_shrink` lists the calls per file and only lets the
    /// number fall. A new check uses [`Suite::run`].
    pub async fn run_text<F, Fut>(&mut self, name: &str, f: F)
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<String, String>>,
    {
        let started = Instant::now();
        let r = f().await;
        self.add(name, started, r);
    }

    /// A precondition: the state in which the property of the checks after it could fail, said
    /// as a check ("the compaction is still running", "a repair is pending"). It runs like
    /// [`Suite::run`] and returns whether it held (and no earlier precondition failed); a
    /// precondition that holds is a pass like any other. One that does not hold is recorded as
    /// `SETUP` and fails the run: the scenario never reached the state it claims to judge. Nothing after it can pass either - what would have
    /// passed is recorded as skipped, naming the precondition, which fails the run too - so a
    /// check cannot pass over a state in which its property could not fail. A scenario returns at
    /// once on `false`, or goes on to clean up after itself (ARCH28 RF15 step 2).
    #[cfg_attr(not(test), allow(dead_code))]
    pub async fn given<F, Fut>(&mut self, name: &str, f: F) -> bool
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<Evidence, String>>,
    {
        let started = Instant::now();
        match f().await {
            Ok(e) => {
                self.add_evidence(name, started, Ok(e));
                self.setup.is_none()
            }
            Err(why) => {
                self.record(name, started, Outcome::Setup, None, why, None);
                self.setup.get_or_insert_with(|| name.to_string());
                false
            }
        }
    }

    /// Records the verdict of an oracle over what it observed inside a fault's window
    /// ([`window::Window`]; ARCH31-2). `Held` passes, resting on the observations it carries;
    /// `Violated` fails with `detail`; `NotRun` is a check that did not run - nothing was observed
    /// where the property could fail - which is never a pass: it fails the run and the summary
    /// counts it.
    pub fn judge(&mut self, name: &str, started: Instant, v: Verdict, detail: impl Into<String>) {
        let detail = detail.into();
        match v {
            Verdict::Held(o) => self.record(
                name,
                started,
                Outcome::Passed,
                Some(Basis::Observed(o.n())),
                format!(
                    "{detail} ({} observed inside fault window {})",
                    o.n(),
                    o.window_id()
                ),
                None,
            ),
            Verdict::Violated(o) => self.record(
                name,
                started,
                Outcome::Failed,
                None,
                format!(
                    "{detail} ({} observed inside fault window {})",
                    o.n(),
                    o.window_id()
                ),
                None,
            ),
            Verdict::NotRun(why) => self.record(
                name,
                started,
                Outcome::NotRun,
                None,
                format!("NOT RUN: {why}: {detail}"),
                None,
            ),
        }
    }

    /// Checks that failed, and preconditions that did not hold (what a scenario's later steps
    /// depend on).
    pub fn failed(&self) -> usize {
        self.checks
            .iter()
            .filter(|c| matches!(c.outcome, Outcome::Failed | Outcome::Setup))
            .count()
    }

    /// Checks that fail the run: the failed ones, and the skipped or pending ones whose reason is
    /// not allowed.
    pub fn failing(&self) -> usize {
        self.checks.iter().filter(|c| fails_run(c)).count()
    }
}

/// Whether `c` fails a run: it failed, or it did not run and its call site named no reason of the
/// closed list. What its detail says is never read.
pub fn fails_run(c: &Check) -> bool {
    match c.outcome {
        Outcome::Passed => false,
        Outcome::Failed | Outcome::Setup | Outcome::NotRun => true,
        Outcome::Skipped | Outcome::Pending => c.unrun.is_none(),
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

/// What the passes of a run rest on (ARCH28 RF15): how many looked at something and how many
/// things in all, how many looked at nothing on purpose (by reason), and how many are a sentence.
/// The summary prints it, so a run that is green on free text says so.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Tally {
    /// Passes that looked at something ([`Basis::Observed`]).
    pub observed: usize,
    /// The things those passes looked at, summed.
    pub things: u64,
    /// Passes that looked at nothing on purpose, by their reason ([`Basis::Vacuous`]).
    pub vacuous: BTreeMap<&'static str, usize>,
    /// Passes on a sentence ([`Basis::Text`], and a pass with no basis).
    pub text: usize,
}

impl Tally {
    /// The passes of `suites`, by what they rest on.
    pub fn of(suites: &[Suite]) -> Tally {
        let mut t = Tally::default();
        for c in suites.iter().flat_map(|s| &s.checks).filter(|c| c.ok) {
            match c.basis {
                Some(Basis::Observed(n)) => {
                    t.observed += 1;
                    t.things = t.things.saturating_add(n);
                }
                Some(Basis::Vacuous(why)) => *t.vacuous.entry(why).or_default() += 1,
                Some(Basis::Text) | None => t.text += 1,
            }
        }
        t
    }

    /// All the passes.
    pub fn passed(&self) -> usize {
        self.observed + self.vacuous.values().sum::<usize>() + self.text
    }

    /// The summary's lines: the counts, then each vacuous reason.
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![format!(
            "{} passed: {} on evidence ({} things looked at), {} vacuous, {} on free text",
            self.passed(),
            self.observed,
            self.things,
            self.vacuous.values().sum::<usize>(),
            self.text
        )];
        for (why, n) in &self.vacuous {
            out.push(format!("  vacuous x{n}: {why}"));
        }
        out
    }
}

/// The checks that did not run for want of an observation inside a fault's window
/// ([`Suite::judge`] of a [`Verdict::NotRun`]): suite and check, with why.
pub fn not_run(suites: &[Suite]) -> Vec<String> {
    suites
        .iter()
        .flat_map(|s| {
            s.checks
                .iter()
                .filter(|c| c.outcome == Outcome::NotRun)
                .map(move |c| format!("{} / {}: {}", s.name, c.name, truncate(&c.detail, 200)))
        })
        .collect()
}

/// One-screen summary and the exit code.
pub fn summary(suites: &[Suite]) -> i32 {
    summary_of(suites, load::unfinished())
}

/// [`summary`] of a run in which `unchecked` loads ended without their ledger being judged
/// ([`load::unfinished`]).
pub fn summary_of(suites: &[Suite], unchecked: usize) -> i32 {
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
    for line in Tally::of(suites).lines() {
        say!("{line}");
    }
    // nothing ran is no pass: no suite (an `--only` that matched none), or a suite without a
    // check (TESTREVIEW27 an_only_that_matches_nothing_fails)
    let empty = nothing_ran(suites);
    for e in &empty {
        say!("{e}  <--");
    }
    failed += empty.len();
    // a load nobody judged had its writes never checked (ARCH27 RF11: two scenarios never
    // called finish, and their invariants never ran; REVIEW28 C3-1: `stop()` is not judging)
    if unchecked > 0 {
        failed += unchecked;
        say!("{unchecked} load(s) were never finished: their writes were never checked  <--");
    }
    // an oracle that observed nothing inside its fault's window did not run, which is no pass
    // (each one already fails its suite above: this line is the count)
    let unobserved = not_run(suites);
    if !unobserved.is_empty() {
        say!(
            "{} check(s) NOT RUN: nothing was observed inside the window of a fault that fired  <--",
            unobserved.len()
        );
    }
    say!();
    for c in suites.iter().flat_map(|s| &s.checks).filter(|c| !c.ok) {
        if let Some(why) = c.unrun.filter(|_| !fails_run(c)) {
            say!(
                "  not run (allowed: {}): {}: {}",
                why.why(),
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

/// The slice of a paced upload that leaves at a time.
const PACE_SLICE: azlin_proto::units::ByteSize = azlin_proto::units::ByteSize::mib(1);

/// When each slice of an upload of `len` bytes at `rate` (bytes a second) leaves: its offset in
/// the body and the time after the upload began. The last slice leaves `len / rate` less one slice
/// after the start, so the upload lasts at least that, however fast the node takes it.
pub fn pace_plan(
    len: azlin_proto::units::ByteSize,
    rate: azlin_proto::units::ByteSize,
) -> Vec<(usize, std::time::Duration)> {
    let per_second = rate.get().max(1) as f64;
    (0..len.to_usize())
        .step_by(PACE_SLICE.to_usize())
        .map(|offset| {
            let due = std::time::Duration::from_secs_f64(offset as f64 / per_second);
            (offset, due)
        })
        .collect()
}

/// [`send`] with the body handed to the connection at `rate` ([`pace_plan`]), its length sent
/// ahead as the signature covers it. A scenario that kills a node "during" a PUT needs the PUT to
/// still run when the node dies: 150 MiB took under a second against a local stack (TESTROUND29
/// big-object-kill, block and store).
pub async fn send_paced(
    http: &reqwest::Client,
    r: SignedRequest,
    rate: azlin_proto::units::ByteSize,
) -> anyhow::Result<Reply> {
    use futures::StreamExt;
    let method = reqwest::Method::from_bytes(r.method.as_bytes())?;
    let mut req = http.request(method, &r.url);
    for (k, v) in &r.headers {
        req = req.header(k, v);
    }
    let body = bytes::Bytes::from(r.body);
    let len = body.len();
    let plan = pace_plan(azlin_proto::units::ByteSize::of_len(len), rate);
    let began = tokio::time::Instant::now();
    let slices = futures::stream::iter(plan).then(move |(offset, due)| {
        let end = offset.saturating_add(PACE_SLICE.to_usize()).min(len);
        let slice = body.slice(offset..end);
        async move {
            tokio::time::sleep_until(began + due).await;
            Ok::<bytes::Bytes, std::io::Error>(slice)
        }
    });
    let resp = req
        .header(reqwest::header::CONTENT_LENGTH, len)
        .body(reqwest::Body::wrap_stream(slices))
        .send()
        .await?;
    let status = resp.status().as_u16();
    let headers: Vec<(String, String)> = resp
        .headers()
        .iter()
        // collapse-ok: a header value that is not text shows as empty; what a scenario judges is
        // the status and the body
        .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
        .collect();
    let answer = azinit::util::http::read_capped(resp, azinit::util::http::SUITE_BODY_MAX)
        .await
        .map_err(anyhow::Error::msg)?
        .to_vec();
    Ok((status, headers, answer))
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

    /// ARCH31-2: a verdict is recorded by what it observed inside the window of a fault that fired.
    /// `Held` passes and counts its observations, `Violated` fails, and `NotRun` - nothing observed
    /// there - is no pass: it fails the run, shows as NOTRUN and is counted by the summary.
    #[test]
    fn arch31_2_a_verdict_over_nothing_is_not_a_pass_and_a_held_one_counts_what_it_observed() {
        use azlin_proto::units::Millis;
        let w = window::Window::in_tests(0, 1_000);
        let at = |ms: u64| Millis::new(ms);
        let mut s = Suite::new("verdicts");
        s.judge(
            "held",
            Instant::now(),
            w.judge(&[at(5), at(6)], true, "none"),
            "the property held",
        );
        assert_eq!(s.checks[0].outcome, Outcome::Passed);
        assert_eq!(s.checks[0].basis, Some(Basis::Observed(2)));
        assert_eq!(
            summary_of(std::slice::from_ref(&s), 0),
            0,
            "a held verdict is a pass"
        );

        s.judge(
            "violated",
            Instant::now(),
            w.judge(&[at(7)], false, "none"),
            "the property broke",
        );
        assert_eq!(s.checks[1].outcome, Outcome::Failed);

        s.judge(
            "not run",
            Instant::now(),
            w.judge(
                &[at(5_000)],
                true,
                "no write was acknowledged in the window",
            ),
            "the load had gone quiet",
        );
        let c = &s.checks[2];
        assert_eq!(c.outcome, Outcome::NotRun);
        assert!(!c.ok && c.basis.is_none() && fails_run(c));
        assert!(
            c.detail
                .starts_with("NOT RUN: no write was acknowledged in the window"),
            "{}",
            c.detail
        );
        assert_eq!(
            s.failing(),
            2,
            "the violated and the not-run check fail the run"
        );
        assert_eq!(not_run(std::slice::from_ref(&s)).len(), 1);

        // a suite whose only other check passed still fails for the one that did not run
        let mut only = Suite::new("only");
        only.judge(
            "not run",
            Instant::now(),
            window::Window::in_tests(0, 10).judge(&[], true, "nothing"),
            "",
        );
        assert_eq!(summary_of(&[only], 0), 1);
    }

    /// REVIEW28 C3-1: a run in which a load ended without its ledger being judged fails, whatever
    /// every check says - `stop()` is not judging.
    #[test]
    fn c3_1_a_run_with_an_unjudged_load_fails_though_every_check_passed() {
        let mut ok = Suite::new("e2e/fine");
        ok.add("a check", Instant::now(), Ok("fine".into()));
        assert_eq!(summary_of(std::slice::from_ref(&ok), 0), 0);
        assert_eq!(summary_of(&[ok], 1), 1);
    }

    /// RF15 (ARCH28, class K30): a check passes on what it looked at. One that looked at nothing
    /// fails (`Evidence::looked(0, ..)` is "nothing observed"), a vacuous pass names why, and a
    /// sentence is the legacy `run_text` pass; the summary counts each kind apart.
    #[tokio::test]
    async fn rf15_a_check_passes_on_what_it_looked_at_and_the_tally_counts_what_each_pass_rests_on()
    {
        let mut s = Suite::new("rf15");
        s.run("looked at disks", || async {
            Evidence::looked(12, "disks", "all healthy")
        })
        .await;
        s.run("looked at no disk", || async {
            Evidence::looked(0, "disks", "all healthy")
        })
        .await;
        s.run("a step with nothing to look at", || async {
            Ok(Evidence::vacuous("no load is needed to see the refusal"))
        })
        .await;
        s.run_text("a sentence", || async { Ok("fine".to_string()) })
            .await;
        let seen: Vec<(Outcome, Option<Basis>)> =
            s.checks.iter().map(|c| (c.outcome, c.basis)).collect();
        assert_eq!(
            seen,
            vec![
                (Outcome::Passed, Some(Basis::Observed(12))),
                (Outcome::Failed, None),
                (
                    Outcome::Passed,
                    Some(Basis::Vacuous("no load is needed to see the refusal"))
                ),
                (Outcome::Passed, Some(Basis::Text)),
            ]
        );
        assert_eq!(s.checks[0].detail, "all healthy (12 disks looked at)");
        assert_eq!(s.checks[1].detail, "nothing observed: no disks");
        assert_eq!(s.failed(), 1);
        let tally = Tally::of(std::slice::from_ref(&s));
        assert_eq!((tally.observed, tally.things, tally.text), (1, 12, 1));
        assert_eq!(
            tally.vacuous.get("no load is needed to see the refusal"),
            Some(&1)
        );
        assert_eq!(
            tally.lines(),
            vec![
                "3 passed: 1 on evidence (12 things looked at), 1 vacuous, 1 on free text"
                    .to_string(),
                "  vacuous x1: no load is needed to see the refusal".to_string(),
            ]
        );
        // a pass recorded by hand without a basis is a sentence
        let mut by_hand = Suite::new("by hand");
        by_hand.checks.push(Check {
            name: "x".into(),
            ok: true,
            outcome: Outcome::Passed,
            basis: None,
            unrun: None,
            detail: "d".into(),
            ms: azlin_proto::units::Millis::new(1),
        });
        assert_eq!(Tally::of(&[by_hand]).text, 1);
    }

    /// RF15 step 2 (ARCH28): a precondition that does not hold is SETUP, which fails the run, and
    /// nothing after it passes: a check that would have passed is skipped by name, never passed
    /// over a state in which its property could not fail. A failure after it stays a failure.
    #[tokio::test]
    async fn rf15_a_precondition_that_does_not_hold_is_setup_and_what_depends_on_it_is_skipped_not_passed(
    ) {
        let mut s = Suite::new("given");
        assert!(
            s.given("the job is running", || async {
                Evidence::looked(1, "jobs", "running")
            })
            .await
        );
        assert_eq!(s.setup_failed(), None);
        assert!(
            !s.given("a repair is pending", || async {
                Evidence::looked(0, "repairs", "pending")
            })
            .await
        );
        assert_eq!(s.setup_failed(), Some("a repair is pending"));
        s.run("the repair finishes in time", || async {
            Evidence::looked(1, "repairs", "done")
        })
        .await;
        s.run_text("every object reads back", || async {
            Ok("fine".to_string())
        })
        .await;
        s.run_text("a failure stays one", || async {
            Err("wrong bytes".to_string())
        })
        .await;
        // a precondition that holds after a red one does not make the suite whole again
        assert!(
            !s.given("the disks are back", || async {
                Evidence::looked(12, "disks", "all in")
            })
            .await
        );
        let seen: Vec<Outcome> = s.checks.iter().map(|c| c.outcome).collect();
        assert_eq!(
            seen,
            vec![
                Outcome::Passed,
                Outcome::Setup,
                Outcome::Skipped,
                Outcome::Skipped,
                Outcome::Failed,
                Outcome::Skipped,
            ]
        );
        assert_eq!(s.checks[1].detail, "nothing observed: no repairs");
        assert!(
            s.checks[2]
                .detail
                .contains("the precondition \"a repair is pending\" did not hold"),
            "{}",
            s.checks[2].detail
        );
        // all but the first fail the run; only the setup and the failure count as failed
        assert_eq!(s.failing(), 5);
        assert_eq!(s.failed(), 2);
        assert!(s.checks.iter().skip(1).all(fails_run));
        // the tally counts the one pass
        assert_eq!(Tally::of(std::slice::from_ref(&s)).observed, 1);
    }

    /// X-AR3-NE2: a check that did not run fails the run unless its call site names a reason of
    /// the closed list. What the sentence says is never read: the words of the old list ("skipped
    /// in VM mode", "needs Linux", "needs mode_a (P7 mode (a))") written as free text name no
    /// reason and fail the run.
    #[test]
    fn x_ar3_ne2_only_a_named_reason_lets_a_check_stay_unrun_and_a_sentence_never_does() {
        let mut s = Suite::new("unrun");
        s.skip_for("vm", Unrun::VmMode, "the files live inside the guest");
        s.pending_for(
            "mode a",
            Unrun::ModeA,
            "pending: needs mode_a (P7 mode (a))",
        );
        s.skip(
            "vm text",
            "skipped in VM mode (the files live inside the guest)",
        );
        s.pending("mode a text", "pending: needs mode_a (P7 mode (a))");
        s.skip(
            "linux text",
            "skipped: prlimit needs Linux (the VM drill covers memory caps)",
        );
        s.skip("bare", "skipped");
        let fails: Vec<bool> = s.checks.iter().map(fails_run).collect();
        assert_eq!(fails, vec![false, false, true, true, true, true]);
        assert_eq!(s.failing(), 4);
        assert_eq!(s.failed(), 0, "not run is not failed");
        assert_eq!(s.checks[0].unrun, Some(Unrun::VmMode));
        assert_eq!(s.checks[1].unrun, Some(Unrun::ModeA));
        assert_eq!(s.checks[2].unrun, None);
        // a check's JSON carries the id of its reason, and no key when it has none
        let json = serde_json::to_value(&s.checks).unwrap();
        assert_eq!(json[0]["unrun"], "vm_mode");
        assert_eq!(json[1]["unrun"], "mode_a");
        assert!(json[2].get("unrun").is_none(), "{}", json[2]);
        // a suite of allowed ones and a pass fails nothing
        let mut ok = Suite::new("allowed");
        ok.skip_for("one node", Unrun::OneNode, "one node: nothing to compare");
        ok.add("a pass", Instant::now(), Ok("fine".into()));
        assert_eq!(ok.failing(), 0);
        // and the run ends red for the first
        assert_eq!(summary(&[s]), 1);
    }

    /// X-AR3-NE2: the store catalogue's wait for the environment is by design for one thing only,
    /// the client-side coding mode that is not built - alone, and with every stage it needs. A
    /// feature that is also missing, or a stage that is not there, is not: the run fails on it.
    #[test]
    fn x_ar3_ne2_a_wait_is_by_design_only_for_the_mode_that_is_not_built() {
        let list = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let mode_a = list(&["mode_a"]);
        assert_eq!(chaos_v1::by_design(&mode_a, false), Some(Unrun::ModeA));
        assert_eq!(chaos_v1::by_design(&list(&["mode_a", "gc"]), false), None);
        assert_eq!(chaos_v1::by_design(&list(&["gc"]), false), None);
        assert_eq!(chaos_v1::by_design(&mode_a, true), None, "a stage is short");
        assert_eq!(
            chaos_v1::by_design(&[], false),
            None,
            "it waits for nothing"
        );
        // recorded: the one by design does not fail the run, the other does
        let by_design = chaos_v1::Waiting {
            words: "pending: needs mode_a (P7 mode (a))".into(),
            allowed: chaos_v1::by_design(&mode_a, false),
        };
        let lacking = chaos_v1::Waiting {
            words: "pending: needs gc (P6 garbage)".into(),
            allowed: chaos_v1::by_design(&list(&["gc"]), false),
        };
        let (mut a, mut b) = (Suite::new("a"), Suite::new("b"));
        by_design.record(&mut a);
        lacking.record(&mut b);
        assert_eq!((a.failing(), b.failing()), (0, 1));
        assert_eq!(a.checks[0].outcome, Outcome::Pending);
        assert_eq!(a.checks[0].unrun, Some(Unrun::ModeA));
    }

    /// REVIEW28 X-AR4-9, X-AR4-13: a suite names the ways its environment differs from production
    /// as the first line of its output (`DevJson::shape`), and its JSON carries them; a suite of an
    /// environment nobody announced says nothing.
    #[test]
    fn x_ar4_13_a_suite_opens_with_the_ways_its_environment_differs_from_production() {
        let dev = super::super::dev::DevJson {
            fast_raft: true,
            ..Default::default()
        };
        let shape = dev.shape();
        assert!(!shape.is_empty(), "the stack's own rows are always named");
        let mut s = Suite::under("chaos-store/r07", shape.clone());
        assert!(!s.told, "nothing printed before the first check");
        s.add("a check", Instant::now(), Ok("fine".into()));
        assert!(s.told, "the line came before the first check's");
        assert_eq!(
            shape_line("chaos-store/r07", &shape),
            format!("== chaos-store/r07  not production: {}", shape.join(", "))
        );
        let json = serde_json::to_value(&s).unwrap();
        assert_eq!(json["shape"].as_array().map(Vec::len), Some(shape.len()));
        let bare = Suite::under("e2e/x", Vec::new());
        assert!(serde_json::to_value(&bare).unwrap().get("shape").is_none());
    }

    /// TESTROUND29 big-object-kill (block and store): a 150 MiB PUT to a local stack ended in
    /// under a second, before the kill 1 s in. Sent at the scenario's rate it cannot: its last
    /// slice leaves more than two kill delays after it began.
    #[test]
    fn a_paced_150_mib_put_outlasts_the_kill_by_a_wide_margin() {
        use azlin_proto::units::ByteSize;
        use std::time::Duration;
        let plan = pace_plan(ByteSize::mib(150), chaos::BIG_PUT_RATE);
        assert_eq!(plan.len(), 150, "a slice a MiB");
        assert_eq!(plan.first(), Some(&(0, Duration::ZERO)));
        let (offset, last) = plan.last().copied().unwrap();
        assert_eq!(offset, 149 << 20);
        assert!(
            last > 2 * chaos::BIG_KILL_AFTER,
            "the last slice leaves {last:?} in, the kill {:?}",
            chaos::BIG_KILL_AFTER
        );
        assert!(
            plan.windows(2).all(|w| w[1].1 > w[0].1),
            "slices leave in order"
        );
        assert_eq!(pace_plan(ByteSize::new(10), chaos::BIG_PUT_RATE).len(), 1);
        assert!(pace_plan(ByteSize::ZERO, chaos::BIG_PUT_RATE).is_empty());
    }

    /// `send_paced` hands the body over whole, with its length ahead and no faster than its rate:
    /// 3 MiB at 2 MiB a second leave at 0, 0.5 and 1 s, and the answer is read.
    #[tokio::test]
    async fn send_paced_delivers_the_whole_body_no_faster_than_its_rate() {
        use azlin_proto::units::ByteSize;
        use std::time::Duration;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut got = Vec::new();
            let mut buf = vec![0u8; 64 * 1024];
            let (head_end, len) = loop {
                let n = s.read(&mut buf).await.unwrap();
                got.extend_from_slice(&buf[..n]);
                if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&got[..at]).to_lowercase();
                    let len = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length: "))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .expect("a content-length");
                    break (at + 4, len);
                }
            };
            while got.len() < head_end + len {
                let n = s.read(&mut buf).await.unwrap();
                got.extend_from_slice(&buf[..n]);
            }
            let answer = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok";
            s.write_all(answer.as_bytes()).await.unwrap();
            got[head_end..].to_vec()
        });
        let body: Vec<u8> = (0..3 * 1024 * 1024).map(|i| (i % 251) as u8).collect();
        let r = SignedRequest {
            method: "PUT".into(),
            url: format!("http://127.0.0.1:{port}/k"),
            headers: vec![("x-test".into(), "1".into())],
            body: body.clone(),
        };
        let http = crate::ctl::http::client(Duration::from_secs(30)).unwrap();
        let began = Instant::now();
        let reply = send_paced(&http, r, ByteSize::mib(2)).await.unwrap();
        assert!(
            began.elapsed() >= Duration::from_millis(900),
            "{:?}",
            began.elapsed()
        );
        assert_eq!(reply.0, 200);
        assert_eq!(reply.2, b"ok");
        assert_eq!(server.await.unwrap(), body);
    }
}

/// ARCH28 RF15 gates over the harness's own sources (the free-text passes that only shrink).
#[cfg(test)]
#[path = "harness_gates_tests.rs"]
pub(crate) mod harness_gates_tests;

/// ARCH27 RF1 acceptance gate over the harness's own sources. (RF11's, that no observation defaults
/// to empty, is `harness_gates_tests::rf11_no_harness_observation_defaults_to_empty`: one reader
/// of the harness's code, `pins::gate`, for both.)
#[cfg(test)]
mod gate_tests {
    use super::harness_gates_tests::harness_files;

    /// ARCH27 RF1: the harness reads a node's admin documents through their types
    /// (azlin_proto::admin_doc), never a `Value` by field name: no admin path's answer is parsed
    /// into a `Value` within the statements that fetch it, and `admin_json` is gone.
    #[test]
    fn rf1_no_admin_document_is_read_as_a_value() {
        let mut bad = Vec::new();
        for file in harness_files() {
            let (name, text) = (&file.rel, &file.text);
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
