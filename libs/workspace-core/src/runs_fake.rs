//! The stand-in runs of [`crate::runs`], in memory, for the tests, the sample run and the pictures: a push that runs, a push that
//! failed, one that passed with most jobs unchanged, and a command on another machine. Every name is invented.

use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::runs::{Run, RunJob, RunState, RunStep, RunsBackend, RunsError};

#[derive(Debug, Default)]
struct State {
    runs: Vec<Run>,
    steps: Vec<(String, Vec<RunStep>)>,
    logs: Vec<(String, String)>,
    calls: Vec<String>,
}

/// The stand-in. The state is behind one lock inside the struct; nothing is global.
#[derive(Debug, Default)]
pub struct FakeRuns {
    state: Mutex<State>,
}

fn job(name: &str, state: RunState, code: &str, node: &str, seconds: u64, reason: &str) -> RunJob {
    RunJob { name: name.to_string(), state, code: Some(code.to_string()).filter(|c| !c.is_empty()), node: node.to_string(), seconds, reason: reason.to_string() }
}

fn step(label: &str, state: RunState, seconds: u64, code: &str) -> RunStep {
    RunStep { label: label.to_string(), state, seconds, code: Some(code.to_string()).filter(|c| !c.is_empty()), reason: String::new() }
}

fn run(code: &str, title: &str, branch: &str, state: RunState, started_at: u64, seconds: u64, jobs: Vec<RunJob>) -> Run {
    let repository = if branch.is_empty() { "" } else { "web-shop" };
    Run { code: code.to_string(), title: title.to_string(), repository: repository.to_string(), branch: branch.to_string(), state, started_at, seconds, jobs, notes: Vec::new() }
}

const TEST_LOG: &str = "\
    Finished `test` profile in 18.42s
     Running unittests src/lib.rs

running 42 tests
test cart::an_empty_cart_costs_nothing ... ok
test cart::a_voucher_is_used_once ... ok
test checkout::the_total_has_the_shipping ... FAILED
test checkout::an_address_needs_a_city ... ok
test orders::an_order_keeps_its_prices ... ok

failures:

---- checkout::the_total_has_the_shipping stdout ----
thread 'checkout::the_total_has_the_shipping' panicked at src/checkout.rs:118:9:
assertion `left == right` failed
  left: 4990
 right: 5480

test result: FAILED. 41 passed; 1 failed; 0 ignored; finished in 0.87s
error: test failed, to rerun pass `--lib`
";

impl FakeRuns {
    /// No runs.
    #[must_use]
    pub fn new() -> FakeRuns {
        FakeRuns::default()
    }

    /// The runs of the pictures, the newest a few seconds old at `now`.
    #[must_use]
    pub fn sample(now: u64) -> FakeRuns {
        use RunState::{Failed, Passed, Running, Skipped, Unchanged, Waiting};
        let ago = |seconds: u64| now.saturating_sub(seconds);
        let fake = FakeRuns::new();
        {
            let mut state = fake.state();
            state.runs = vec![
                run("k7m-q2xw-9bn", "ci:push", "checkout-fix", Failed, ago(110), 96, vec![
                    job("build", Passed, "a3f-7kqp-2mw", "Build runner 1", 41, ""),
                    job("lint", Unchanged, "", "", 0, ""),
                    job("test", Failed, "p39-cfmb-ge8", "Test runner", 55, "step 3 cargo test: exit 101"),
                    job("publish", Skipped, "", "", 0, "test failed"),
                ]),
                run("84a-he6g-uqu", "ci:push", "main", Running, ago(200), 200, vec![
                    job("build", Passed, "w5r-2nkt-8hc", "Build runner 1", 38, ""),
                    job("lint", Passed, "d6y-m4pe-3qa", "", 12, ""),
                    job("test", Running, "h2u-9wga-5tk", "Test runner", 149, ""),
                    job("publish", Waiting, "", "", 0, ""),
                ]),
                run("2us-gxe4-5k6", "ci:pr", "price-list", Passed, ago(2_460), 4, vec![
                    job("build", Unchanged, "", "", 0, ""),
                    job("lint", Passed, "n8c-3fyd-7ru", "", 4, ""),
                    job("test", Unchanged, "", "", 0, ""),
                ]),
                run("t4b-6pme-c9w", "cargo bench -p prices", "", Passed, ago(9_300), 212, vec![job("cargo bench -p prices", Passed, "t4b-6pme-c9w", "Build runner 2", 212, "")]),
                run("3k8-syc9-3mq", "ci:push", "main", Passed, ago(90_000), 134, vec![
                    job("build", Passed, "f7g-u2hx-4en", "Build runner 1", 44, ""),
                    job("lint", Passed, "r9q-5dam-k6t", "", 13, ""),
                    job("test", Passed, "m3w-8cyp-g2f", "Test runner", 58, ""),
                    job("publish", Skipped, "", "", 0, "it publishes"),
                ]),
            ];
            state.steps = vec![
                ("p39-cfmb-ge8".to_string(), vec![
                    step("Checkout", Passed, 1, ""),
                    step("Install the toolchain", Passed, 6, "b5t-7wne-q3h"),
                    step("cargo test", Failed, 48, "e8k-4rcg-m7y"),
                    step("Upload the report", Skipped, 0, ""),
                ]),
                ("h2u-9wga-5tk".to_string(), vec![step("Checkout", Passed, 1, ""), step("Install the toolchain", Passed, 6, "y6d-2hpu-9ka")]),
            ];
            state.logs = vec![
                ("e8k-4rcg-m7y".to_string(), TEST_LOG.to_string()),
                ("t4b-6pme-c9w".to_string(), "price_list/1000   time: [1.21 ms 1.22 ms 1.24 ms]\nprice_list/10000  time: [12.4 ms 12.5 ms 12.7 ms]\n".to_string()),
                ("y6d-2hpu-9ka".to_string(), "info: component rust-std is up to date\n".to_string()),
            ];
        }
        // the newest first, as the real one lists them
        fake.state().runs.sort_by(|a, b| b.started_at.cmp(&a.started_at));
        fake
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What was asked, in order (`stop k7m-q2xw-9bn`).
    #[must_use]
    pub fn calls(&self) -> Vec<String> {
        self.state().calls.clone()
    }
}

impl RunsBackend for FakeRuns {
    fn runs(&self, most: usize) -> Result<Vec<Run>, RunsError> {
        Ok(self.state().runs.iter().take(most).cloned().collect())
    }

    fn steps(&self, code: &str) -> Result<Vec<RunStep>, RunsError> {
        Ok(self.state().steps.iter().find(|(c, _)| c == code).map(|(_, s)| s.clone()).unwrap_or_default())
    }

    fn log(&self, code: &str, most: u64) -> Result<String, RunsError> {
        let state = self.state();
        let text = state.logs.iter().find(|(c, _)| c == code).map_or("", |(_, text)| text.as_str());
        let from = text.len().saturating_sub(usize::try_from(most).unwrap_or(usize::MAX));
        Ok(text.get(from..).unwrap_or(text).to_string())
    }

    fn stop(&self, code: &str) -> Result<(), RunsError> {
        let mut state = self.state();
        state.calls.push(format!("stop {code}"));
        let run = state.runs.iter_mut().find(|r| r.code == code).ok_or_else(|| RunsError::Failed(format!("there is no run {code}")))?;
        if run.state.is_going() {
            run.state = RunState::Cancelled;
            for job in run.jobs.iter_mut().filter(|j| j.state.is_going()) {
                job.state = RunState::Cancelled;
            }
        }
        Ok(())
    }
}
