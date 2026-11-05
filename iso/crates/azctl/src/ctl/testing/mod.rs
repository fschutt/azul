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
#[cfg(test)]
pub(crate) mod cuts;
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

use std::collections::BTreeMap;
use std::time::Instant;

use azlin_proto::outcome::Evidence;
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
    /// A precondition ([`Suite::given`]) that did not hold: the scenario never reached the state
    /// in which the property it judges could fail, which is the scenario's fault and not the
    /// product's. It fails the run, and what would have passed after it is skipped (ARCH28 RF15
    /// step 2).
    Setup,
    /// Not run here, with why (a VM run cannot edit a node's files).
    Skipped,
    /// Not run yet: the environment lacks what it needs, or a known open bug holds it.
    Pending,
}

/// What a passing check rests on (ARCH28 RF15, class K30): a pass is an observation, not a
/// sentence. The summary counts each kind, so a run that passes on free text shows it.
///
/// No scenario returns [`Evidence`] yet (B30-ORACLES-A and -B move them file by file), so the
/// library build constructs only [`Basis::Text`]; the tests construct the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(not(test), allow(dead_code))]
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
    #[cfg_attr(not(test), allow(dead_code))]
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
    pub detail: String,
    pub ms: azlin_proto::units::Millis,
}

#[derive(Debug, Default, Serialize)]
pub struct Suite {
    pub name: String,
    pub checks: Vec<Check>,
    /// The first precondition that did not hold ([`Suite::given`]): a check that would pass after
    /// it is recorded as skipped.
    #[serde(skip)]
    setup: Option<String>,
}

impl Suite {
    pub fn new(name: &str) -> Suite {
        Suite {
            name: name.into(),
            checks: vec![],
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
            Ok(d) => self.record(name, started, Outcome::Passed, Some(Basis::Text), d),
            Err(e) => self.record(name, started, Outcome::Failed, None, e),
        }
    }

    /// Records a check that already ran and returned its [`Evidence`]: a pass rests on what it
    /// looked at, and an `Err` (also the "nothing observed" of `Evidence::looked(0, ..)`) fails.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn add_evidence(&mut self, name: &str, started: Instant, r: Result<Evidence, String>) {
        match r {
            Ok(e) => self.record(
                name,
                started,
                Outcome::Passed,
                Some(Basis::of(&e)),
                e.to_string(),
            ),
            Err(e) => self.record(name, started, Outcome::Failed, None, e),
        }
    }

    /// A check that was not run here, and why: it fails the run unless the reason is allowed.
    pub fn skip(&mut self, name: &str, why: &str) {
        self.record(
            name,
            Instant::now(),
            Outcome::Skipped,
            None,
            why.to_string(),
        );
    }

    /// A check that cannot run yet, and why: it fails the run unless the reason is allowed.
    pub fn pending(&mut self, name: &str, why: &str) {
        self.record(
            name,
            Instant::now(),
            Outcome::Pending,
            None,
            why.to_string(),
        );
    }

    fn record(
        &mut self,
        name: &str,
        started: Instant,
        outcome: Outcome,
        basis: Option<Basis>,
        detail: String,
    ) {
        let ms = azlin_proto::units::Millis::from_duration(started.elapsed());
        // a pass after a precondition that did not hold is no pass: the property could not have
        // failed there, so it is skipped, never passed (ARCH28 RF15 step 2)
        let (outcome, basis, detail) = match (&self.setup, outcome) {
            (Some(given), Outcome::Passed) => (
                Outcome::Skipped,
                None,
                format!(
                    "skipped: the precondition \"{given}\" did not hold, so this proves nothing"
                ),
            ),
            _ => (outcome, basis, detail),
        };
        let tag = match outcome {
            Outcome::Passed => "ok  ",
            Outcome::Failed => "FAIL",
            Outcome::Setup => "SETUP",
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
            basis,
            detail,
            ms,
        });
    }

    /// Runs a check and records it. It passes with the [`Evidence`] it returns and fails with the
    /// `Err` it returns, so a check that looked at nothing cannot pass: `Evidence::looked(0, ..)`
    /// is the failure "nothing observed", and only `Evidence::vacuous` passes over nothing, by a
    /// reason the summary lists (ARCH28 RF15, class K30).
    #[cfg_attr(not(test), allow(dead_code))]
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
                self.record(name, started, Outcome::Setup, None, why);
                self.setup.get_or_insert_with(|| name.to_string());
                false
            }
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

/// Whether `c` fails a run: it failed, or it did not run for a reason that is not allowed.
pub fn fails_run(c: &Check) -> bool {
    match c.outcome {
        Outcome::Passed => false,
        Outcome::Failed | Outcome::Setup => true,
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
