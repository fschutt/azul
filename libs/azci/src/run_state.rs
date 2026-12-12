//! What a step, a job and a run came to, and never a false green.
//!
//! A step is a pass, a fail, a pass (approximated) or not run. A step that ran with a workaround that keeps the result
//! the same is a plain pass or fail. One that ran with an approximate workaround is a pass (approximated) or a fail.
//! A step that could not run is not run, never a pass, and a job with such a step is not green. A publisher step
//! (release, deploy, registry upload, notarize) never runs in best effort: only when it is asked for, with the
//! real secrets. `--strict` makes every approximation a failure.

use std::collections::BTreeSet;

use serde_json::{json, Value};

use crate::{step_class::Class, workaround::Keeps};

/// How a step came out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StepResult {
    Pass,
    PassApproximated,
    Fail,
    NotRun,
}

impl StepResult {
    pub const ALL: [StepResult; 4] = [StepResult::Pass, StepResult::PassApproximated, StepResult::Fail, StepResult::NotRun];

    /// The words the user reads.
    pub fn name(self) -> &'static str {
        match self {
            StepResult::Pass => "pass",
            StepResult::PassApproximated => "pass (approximated)",
            StepResult::Fail => "fail",
            StepResult::NotRun => "not run",
        }
    }

    /// The word of a file or a table.
    pub fn key(self) -> &'static str {
        match self {
            StepResult::Pass => "pass",
            StepResult::PassApproximated => "approximated",
            StepResult::Fail => "fail",
            StepResult::NotRun => "not_run",
        }
    }

    pub fn parse(key: &str) -> Option<StepResult> {
        StepResult::ALL.into_iter().find(|r| r.key() == key)
    }
}

/// How the run treats approximations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// An approximation is a pass (approximated). The default on the owner's own machines.
    #[default]
    BestEffort,
    /// An approximation is a failure.
    Strict,
}

impl Mode {
    /// From the flags `--strict` and `--best-effort`. Both is an error.
    pub fn from_flags(strict: bool, best_effort: bool) -> Result<Mode, String> {
        match (strict, best_effort) {
            (true, true) => Err("--strict and --best-effort do not go together".to_string()),
            (true, false) => Ok(Mode::Strict),
            _ => Ok(Mode::BestEffort),
        }
    }
}

/// A workaround that a step ran with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Used {
    pub id: String,
    pub keeps: Keeps,
}

/// What is known of a step when its result is decided.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StepRun {
    /// `Some(true)`: it ran and exited 0. `Some(false)`: it ran and did not. `None`: it did not run.
    pub ran: Option<bool>,
    /// Why it did not run, for the user.
    pub no_way: Option<String>,
    pub class: Option<Class>,
    /// The workarounds it ran with, or would have run with.
    pub used: Vec<Used>,
    /// A workaround that matches and is not available yet.
    pub blocked_by: Vec<String>,
    /// The user asked for publisher steps to run.
    pub publish_asked: bool,
}

/// The result of a step, and the sentence that says why when it is not a plain pass.
pub fn decide(step: &StepRun, mode: Mode) -> (StepResult, Option<String>) {
    if step.class == Some(Class::Publisher) && !step.publish_asked {
        return (StepResult::NotRun, Some("a publisher step runs only when it is asked for, with the real secrets".to_string()));
    }
    if let Some(id) = step.blocked_by.first() {
        return (StepResult::NotRun, Some(format!("it needs {id}, which is not available yet")));
    }
    match step.ran {
        None => (StepResult::NotRun, Some(step.no_way.clone().unwrap_or_else(|| "there is no way to run it".to_string()))),
        Some(false) => (StepResult::Fail, None),
        Some(true) => {
            let approximate: Vec<&str> = step.used.iter().filter(|u| u.keeps == Keeps::Approximate).map(|u| u.id.as_str()).collect();
            if approximate.is_empty() {
                (StepResult::Pass, None)
            } else if mode == Mode::Strict {
                (StepResult::Fail, Some(format!("approximated by {}, and --strict is on", approximate.join(", "))))
            } else {
                (StepResult::PassApproximated, Some(format!("approximated by {}", approximate.join(", "))))
            }
        }
    }
}

/// How a job came out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum JobResult {
    Green,
    GreenApproximated,
    Red,
    /// A step did not run: the job is not green.
    Incomplete,
}

impl JobResult {
    pub const ALL: [JobResult; 4] = [JobResult::Green, JobResult::GreenApproximated, JobResult::Red, JobResult::Incomplete];

    pub fn name(self) -> &'static str {
        match self {
            JobResult::Green => "green",
            JobResult::GreenApproximated => "green (approximated)",
            JobResult::Red => "red",
            JobResult::Incomplete => "not green: a step did not run",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            JobResult::Green => "green",
            JobResult::GreenApproximated => "approximated",
            JobResult::Red => "red",
            JobResult::Incomplete => "incomplete",
        }
    }

    /// Only a job without a failed step and without a step that did not run is green.
    pub fn is_green(self) -> bool {
        matches!(self, JobResult::Green | JobResult::GreenApproximated)
    }
}

/// The result of a job from the results of its steps. A job without steps is green.
pub fn job_result(steps: &[StepResult]) -> JobResult {
    if steps.contains(&StepResult::Fail) {
        JobResult::Red
    } else if steps.contains(&StepResult::NotRun) {
        JobResult::Incomplete
    } else if steps.contains(&StepResult::PassApproximated) {
        JobResult::GreenApproximated
    } else {
        JobResult::Green
    }
}

/// What a run came to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub steps: [usize; 4],
    pub jobs: [usize; 4],
    /// Each workaround once, and whether it kept the result the same.
    pub workarounds: Vec<Used>,
}

fn at<T: Copy + PartialEq>(all: &[T], one: T) -> usize {
    all.iter().position(|x| *x == one).unwrap_or(0)
}

impl Summary {
    /// `jobs`: for each job, the results of its steps. `used`: the workaround of each step.
    pub fn of(jobs: &[Vec<StepResult>], used: &[Used]) -> Summary {
        let mut summary = Summary::default();
        for steps in jobs {
            for step in steps {
                summary.steps[at(&StepResult::ALL, *step)] += 1;
            }
            summary.jobs[at(&JobResult::ALL, job_result(steps))] += 1;
        }
        let mut seen = BTreeSet::new();
        for u in used {
            if seen.insert(u.id.clone()) {
                summary.workarounds.push(u.clone());
            }
        }
        summary.workarounds.sort_by(|a, b| a.id.cmp(&b.id));
        summary
    }

    pub fn steps_of(&self, result: StepResult) -> usize {
        self.steps[at(&StepResult::ALL, result)]
    }

    pub fn jobs_of(&self, result: JobResult) -> usize {
        self.jobs[at(&JobResult::ALL, result)]
    }

    /// Whether the run as a whole is green: every job is.
    pub fn is_green(&self) -> bool {
        self.jobs_of(JobResult::Red) == 0 && self.jobs_of(JobResult::Incomplete) == 0
    }

    /// `ran with 3 workarounds (2 same, 1 approximated)`.
    pub fn workaround_line(&self) -> String {
        let same = self.workarounds.iter().filter(|u| u.keeps == Keeps::Same).count();
        let approximate = self.workarounds.len() - same;
        match self.workarounds.len() {
            0 => "ran with no workarounds".to_string(),
            1 => format!("ran with 1 workaround ({})", if same == 1 { "same" } else { "approximated" }),
            n => format!("ran with {n} workarounds ({same} same, {approximate} approximated)"),
        }
    }

    /// The line of steps and the line of jobs.
    pub fn text(&self) -> String {
        let steps: Vec<String> = StepResult::ALL.iter().filter(|r| self.steps_of(**r) > 0).map(|r| format!("{} {}", self.steps_of(*r), r.name())).collect();
        let jobs: Vec<String> = JobResult::ALL.iter().filter(|r| self.jobs_of(**r) > 0).map(|r| format!("{} {}", self.jobs_of(*r), r.name())).collect();
        format!("steps: {}\njobs: {}\n{}", steps.join(", "), jobs.join(", "), self.workaround_line())
    }

    pub fn json(&self) -> Value {
        json!({
            "steps": StepResult::ALL.iter().map(|r| (r.key().to_string(), Value::from(self.steps_of(*r)))).collect::<serde_json::Map<String, Value>>(),
            "jobs": JobResult::ALL.iter().map(|r| (r.key().to_string(), Value::from(self.jobs_of(*r)))).collect::<serde_json::Map<String, Value>>(),
            "green": self.is_green(),
            "workarounds": self.workarounds.iter().map(|u| json!({"id": u.id, "keeps": u.keeps.name()})).collect::<Vec<_>>(),
            "line": self.workaround_line(),
        })
    }
}

#[cfg(test)]
#[path = "run_state_test.rs"]
mod tests;
