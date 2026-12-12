use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// Runs `lasts` steps and is gone after that.
struct Fake {
    name: &'static str,
    lasts: usize,
    ran: AtomicUsize,
}

fn fake(name: &'static str, lasts: usize) -> Fake {
    Fake { name, lasts, ran: AtomicUsize::new(0) }
}

impl Runner for Fake {
    fn name(&self) -> &str {
        self.name
    }

    fn run(&self, _step: usize, command: &str) -> Result<Outcome, Gone> {
        if self.ran.fetch_add(1, Ordering::SeqCst) >= self.lasts {
            return Err(Gone { what: "unplugged".to_string(), job: None });
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        Ok(Outcome { job: None, passed: true, millis: 5, ending: command.to_string() })
    }

    fn why(&self, gone: &Gone) -> Option<String> {
        Some(format!("{} was {}", self.name, gone.what))
    }
}

fn steps(count: usize) -> Vec<String> {
    (0..count).map(|n| format!("step {n}")).collect()
}

#[test]
fn every_step_runs_once_and_comes_back_in_order() {
    let runners = [fake("a", 100), fake("b", 100)];
    let steps = steps(7);
    let outcomes = spread(&runners, 1, &steps, |_| {});
    let endings: Vec<&str> = outcomes.iter().map(|o| o.ending.as_str()).collect();
    assert_eq!(endings, steps);
    let ran: usize = runners.iter().map(|r| r.ran.load(Ordering::SeqCst)).sum();
    assert_eq!(ran, 7);
}

#[test]
fn the_step_of_a_runner_that_drops_out_runs_elsewhere() {
    let runners = [fake("drops", 1), fake("stays", 100)];
    let mut lost = Vec::new();
    let outcomes = spread(&runners, 1, &steps(6), |event| {
        if let Event::Lost { runner, .. } = event {
            lost.push(runner.to_string());
        }
    });
    assert!(outcomes.iter().all(|o| o.passed));
    assert!(lost.len() <= 1 && lost.iter().all(|r| r == "drops"), "{lost:?}");
}

#[test]
fn a_lost_runner_is_asked_why_once() {
    let runners = [fake("drops", 0), fake("stays", 100)];
    let mut why = Vec::new();
    // two slots each: both slots of the lost runner may fail
    let outcomes = spread(&runners, 2, &steps(8), |event| {
        if let Event::Why { why: reason, .. } = event {
            why.push(reason.clone());
        }
    });
    assert!(outcomes.iter().all(|o| o.passed));
    assert!(why.len() <= 1 && why.iter().all(|w| w == "drops was unplugged"), "{why:?}");
}

#[test]
fn with_no_runner_left_the_rest_fails() {
    let runners = [fake("a", 2)];
    let outcomes = spread(&runners, 1, &steps(4), |_| {});
    assert_eq!(outcomes.iter().filter(|o| o.passed).count(), 2);
    assert_eq!(outcomes[3].ending, "no node left");
}
