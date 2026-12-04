//! Scheduling for assertions whose measurement belongs to the whole process.
//!
//! Most scenarios can run concurrently because each owns its window and clock.
//! `assert_memory_growth` is different: its baseline and final value are process
//! RSS, so another scenario's allocations would be charged to it. Ordinary
//! scenarios share a read guard; a scenario containing that assertion takes the
//! write guard for its entire run, from its first snapshot through its verdict.

use std::sync::RwLock;

use super::E2eTest;

/// Keeps process-RSS measurements exclusive without serializing other tests.
#[derive(Debug, Default)]
pub struct ProcessRssScenarioGate(RwLock<()>);

impl ProcessRssScenarioGate {
    /// Run one scenario under the sharing policy its operations require.
    pub fn run<R>(&self, test: &E2eTest, f: impl FnOnce() -> R) -> R {
        if test.steps.iter().any(|s| s.op == "assert_memory_growth") {
            let _guard = self.0.write().unwrap_or_else(std::sync::PoisonError::into_inner);
            f()
        } else {
            let _guard = self.0.read().unwrap_or_else(std::sync::PoisonError::into_inner);
            f()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            mpsc::{self, Receiver, RecvTimeoutError, Sender},
            Arc,
        },
        thread::{self, JoinHandle},
        time::Duration,
    };

    use super::*;

    const ENTER: Duration = Duration::from_secs(5);
    const BLOCKED: Duration = Duration::from_millis(100);

    fn scenario(steps: serde_json::Value) -> E2eTest {
        serde_json::from_value(serde_json::json!({
            "name": "schedule",
            "steps": steps,
        }))
        .expect("the scheduling fixture is valid")
    }

    fn ordinary() -> E2eTest {
        scenario(serde_json::json!([{ "op": "wait_frame" }]))
    }

    fn repeated_memory_assertion() -> E2eTest {
        scenario(serde_json::json!([
            { "op": "snapshot_resources", "as": "base" },
            { "op": "assert_memory_growth", "vs": "base", "max_bytes": 67108864, "repeat": 2 },
        ]))
    }

    struct Held {
        entered: Receiver<()>,
        release: Sender<()>,
        thread: Option<JoinHandle<()>>,
    }

    impl Held {
        fn start(gate: &Arc<ProcessRssScenarioGate>, test: E2eTest) -> Self {
            let gate = Arc::clone(gate);
            let (entered_tx, entered) = mpsc::channel();
            let (release, released) = mpsc::channel();
            let thread = thread::spawn(move || {
                gate.run(&test, || {
                    let _ = entered_tx.send(());
                    let _ = released.recv_timeout(ENTER);
                });
            });
            Self {
                entered,
                release,
                thread: Some(thread),
            }
        }

        fn enter(&self) {
            assert_eq!(self.entered.recv_timeout(ENTER), Ok(()));
        }

        fn assert_blocked(&self) {
            assert_eq!(self.entered.recv_timeout(BLOCKED), Err(RecvTimeoutError::Timeout));
        }

        fn release(mut self) {
            let _ = self.release.send(());
            self.thread
                .take()
                .expect("the held scenario is joined once")
                .join()
                .expect("the held scenario did not panic");
        }
    }

    #[test]
    fn ordinary_scenarios_share_the_gate() {
        let gate = Arc::new(ProcessRssScenarioGate::default());
        let first = Held::start(&gate, ordinary());
        first.enter();
        let second = Held::start(&gate, ordinary());
        second.enter();

        first.release();
        second.release();
    }

    #[test]
    fn an_expanded_memory_assertion_excludes_an_ordinary_scenario() {
        let memory = repeated_memory_assertion();
        assert_eq!(memory.steps.len(), 3);
        assert_eq!(memory.steps[1].params["max_bytes"], 67108864);
        assert!(memory.steps.iter().all(|s| s.repeat.is_none()));

        let gate = Arc::new(ProcessRssScenarioGate::default());
        let exclusive = Held::start(&gate, memory);
        exclusive.enter();
        let ordinary = Held::start(&gate, ordinary());
        ordinary.assert_blocked();

        exclusive.release();
        ordinary.enter();
        ordinary.release();
    }

    #[test]
    fn an_ordinary_scenario_excludes_a_memory_measurement() {
        let gate = Arc::new(ProcessRssScenarioGate::default());
        let ordinary = Held::start(&gate, ordinary());
        ordinary.enter();
        let memory = Held::start(&gate, repeated_memory_assertion());
        memory.assert_blocked();

        ordinary.release();
        memory.enter();
        memory.release();
    }

    #[test]
    fn memory_measurements_do_not_overlap_each_other() {
        let gate = Arc::new(ProcessRssScenarioGate::default());
        let first = Held::start(&gate, repeated_memory_assertion());
        first.enter();
        let second = Held::start(&gate, repeated_memory_assertion());
        second.assert_blocked();

        first.release();
        second.enter();
        second.release();
    }
}
