//! How a step, a job and a run end, and what each end means to whoever asks: the exit code, the word, the mark beside a commit, the answer of
//! the API of GitHub, `steps.X.outcome`, `needs.X.result`, whether the job may be remembered.
//!
//! GitHub knows done, failed, cancelled and skipped. azci has one end more: it left something out that GitHub would have run ([`Cause`]). Such an
//! end is never a pass. It becomes one only when azci.json names the step (`pass_without`) and the owner of this machine approved that line.
//!
//! [`judge`] is the only place that makes a [`Verdict`], for a job out of its steps and for a run out of its jobs. Every reader is a full `match`
//! beside the type: a new end does not compile until each of them has said what it means. The words stand in this file only; between programs an
//! end travels as its word, and a word that is not known here is never good.

use serde_json::{json, Value};

use crate::{
    action_context::Outcome,
    forge_source::Mark,
    job::{Code, Status},
    terminal::plain,
};

/// The exit code of a job or a run that left something out. This is the one place that decides it: main chose 3 as the default on 23 December 2026,
/// and the owner may still want another one.
pub const LEFT_OUT_EXIT: u8 = 3;
/// The exit code when something had to run and could not, and of a run without a job.
pub const NOT_RUN_EXIT: u8 = 3;
/// The exit code of what was cancelled.
pub const CANCELLED_EXIT: u8 = 130;

/// The most of a reason that is read from another machine.
const MOST_TEXT: usize = 1000;
/// The most parts that one list of another machine names.
const MOST_LEFT: usize = 2000;

// ---------------------------------------------------------------------------------------------------------------
// what was left out

/// Why azci leaves something out that runs on GitHub. This is the one list for all of azci.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cause {
    /// It sends something out: a release, a package, a signature.
    Publishes,
    /// `actions/deploy-pages`, and the run brings its pages nowhere.
    DeploysPages,
    /// It writes to GitHub, and nobody answers for GitHub here.
    NoAnswerHere,
    /// It sends something out and does more than that: a build, a test, a program that is not known. None of it ran.
    SendsAndMore,
    /// Only a run on GitHub has what it reads.
    OnlyOnGitHub,
    /// Its `if` is not known, and `--unknown skip` leaves such a step out.
    IfUnknown,
    /// Whether the workflow is for this commit follows from a branch that is not known.
    BranchUnknown,
    /// azci has nothing that stands in for it.
    NotSupported,
    /// The pages were made and azci.json names their site, and no job deploys them.
    NoDeployStep,
    /// The files that it made did not all arrive.
    FilesNotHere,
    /// It needs what a step or a job gives that azci left out. It has a cause of its own, whatever that one does: a build that reads the tag of a
    /// release publishes nothing itself.
    NeedsLeftOut,
}

impl Cause {
    pub const ALL: [Cause; 11] = [
        Cause::Publishes,
        Cause::DeploysPages,
        Cause::NoAnswerHere,
        Cause::SendsAndMore,
        Cause::OnlyOnGitHub,
        Cause::IfUnknown,
        Cause::BranchUnknown,
        Cause::NotSupported,
        Cause::NoDeployStep,
        Cause::FilesNotHere,
        Cause::NeedsLeftOut,
    ];

    /// Its name between programs.
    pub fn word(self) -> &'static str {
        match self {
            Cause::Publishes => "publishes",
            Cause::DeploysPages => "deploys-pages",
            Cause::NoAnswerHere => "no-answer-here",
            Cause::SendsAndMore => "sends-and-more",
            Cause::OnlyOnGitHub => "only-on-github",
            Cause::IfUnknown => "if-unknown",
            Cause::BranchUnknown => "branch-unknown",
            Cause::NotSupported => "not-supported",
            Cause::NoDeployStep => "no-deploy-step",
            Cause::FilesNotHere => "files-not-here",
            Cause::NeedsLeftOut => "needs-left-out",
        }
    }

    pub fn named(word: &str) -> Option<Cause> {
        Cause::ALL.into_iter().find(|cause| cause.word() == word)
    }

    /// The reason for a person.
    pub fn sentence(self) -> &'static str {
        match self {
            Cause::Publishes => "it publishes, and a run here never does",
            Cause::DeploysPages => "it deploys the pages, and this run has no place for them",
            Cause::NoAnswerHere => "it writes to GitHub, and nobody answers for GitHub here",
            Cause::SendsAndMore => "it sends something out, and what else it does did not run either",
            Cause::OnlyOnGitHub => "only GitHub runs it",
            Cause::IfUnknown => "its `if` is not known",
            Cause::BranchUnknown => "whether it is for this branch is not known",
            Cause::NotSupported => "azci has nothing that stands in for it",
            Cause::NoDeployStep => "the pages stay here: no job deploys them",
            Cause::FilesNotHere => "its files did not all arrive",
            Cause::NeedsLeftOut => "it needs something that was left out",
        }
    }

    /// Whether the step sends something away. Such a step does not run here, so it needs nothing here.
    pub fn sends(self) -> bool {
        self.only_sends() || self == Cause::SendsAndMore
    }

    /// Whether the step only sends something away: the files of the job are the same without it. Only such a step can be named in azci.json, and only
    /// such a step leaves the caches of the job whole.
    pub fn only_sends(self) -> bool {
        match self {
            Cause::Publishes | Cause::DeploysPages | Cause::NoAnswerHere => true,
            Cause::SendsAndMore | Cause::OnlyOnGitHub | Cause::IfUnknown | Cause::BranchUnknown | Cause::NotSupported | Cause::NoDeployStep | Cause::FilesNotHere | Cause::NeedsLeftOut => false,
        }
    }
}

/// Whether the owner has said that a job passes without it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agreed {
    No,
    /// `pass_without` of azci.json names it, and the line was approved.
    InAzciJson,
}

/// One thing that azci left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Left {
    /// The number of the step in its job; `None` for what is no step (a whole job, a workflow, files).
    pub number: Option<usize>,
    /// The name of the step or of what it is.
    pub step: String,
    pub cause: Cause,
    /// What azci saw: the command, the action, the secret.
    pub what: String,
    pub agreed: Agreed,
}

impl Left {
    pub fn to_json(&self) -> Value {
        json!({"n": self.number, "step": self.step, "cause": self.cause.word(), "what": self.what, "agreed": match self.agreed { Agreed::No => false, Agreed::InAzciJson => true }})
    }

    fn of_json(value: &Value) -> Result<Left, String> {
        let text = |name: &str| value[name].as_str().map(|text| plain(&crate::textfmt::cut(text, MOST_TEXT))).ok_or_else(|| format!("what was left out has no {name}"));
        let number = match &value["n"] {
            Value::Null => None,
            number => Some(number.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or("the number of a step that was left out is none")?),
        };
        let cause = text("cause")?;
        let agreed = match value["agreed"].as_bool() {
            Some(true) => Agreed::InAzciJson,
            Some(false) => Agreed::No,
            None => return Err("what was left out does not say whether it was agreed".to_string()),
        };
        Ok(Left { number, step: text("step")?, cause: Cause::named(&cause).ok_or_else(|| format!("the cause {cause:?} is not known here"))?, what: text("what")?, agreed })
    }

    /// Says whether azci.json agrees to it: it names its step. Only a step that sends something out can be named there. What the machine that ran the job
    /// says about that does not count.
    pub fn agree(&mut self, named: &[String]) {
        self.agreed = if self.cause.only_sends() && named.contains(&self.step) { Agreed::InAzciJson } else { Agreed::No };
    }

    /// `step 4 Publish: cargo publish sends to the registry`
    pub fn told(&self) -> String {
        let front = match self.number {
            Some(number) if self.step.is_empty() || self.step == format!("step {number}") => format!("step {number}"),
            Some(number) => format!("step {number} {}", self.step),
            None => self.step.clone(),
        };
        let what = if self.what.is_empty() { self.cause.sentence() } else { &self.what };
        plain(&if front.is_empty() { what.to_string() } else { format!("{front}: {what}") })
    }
}

/// A list of what was left out, for a line of text.
pub fn told(left: &[Left]) -> String {
    left.iter().map(Left::told).collect::<Vec<_>>().join("; ")
}

pub fn left_to_json(left: &[Left]) -> Value {
    Value::Array(left.iter().map(Left::to_json).collect())
}

/// The list as another program wrote it. A list that is missing or cannot be read is an error and no empty list.
pub fn left_of_json(value: &Value) -> Result<Vec<Left>, String> {
    let list = value.as_array().ok_or("it does not say what was left out")?;
    if list.len() > MOST_LEFT {
        return Err(format!("it names {} parts that were left out; the most is {MOST_LEFT}", list.len()));
    }
    list.iter().map(Left::of_json).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// what of this machine was used up

/// What was used up when azci or the kernel ended a command. The numbers are megabytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Full {
    /// The memory that the step may have.
    Memory(u64),
    /// The memory that all steps of azci on this machine have together. The step itself was below its own limit.
    MemoryTogether(u64),
    /// The memory of the machine, and azci does not know who took it.
    MemoryOfMachine,
    /// The disk of the store.
    Disk,
}

impl Full {
    /// Its name with the number, for a line of a file.
    pub fn tag(self) -> String {
        match self {
            Full::Memory(mb) => format!("memory {mb}"),
            Full::MemoryTogether(mb) => format!("memory-together {mb}"),
            Full::MemoryOfMachine => "memory-of-machine".to_string(),
            Full::Disk => "disk".to_string(),
        }
    }

    pub fn of_tag(tag: &str) -> Option<Full> {
        match tag.split_once(' ') {
            Some(("memory", mb)) => mb.parse().ok().map(Full::Memory),
            Some(("memory-together", mb)) => mb.parse().ok().map(Full::MemoryTogether),
            None if tag == Full::MemoryOfMachine.tag() => Some(Full::MemoryOfMachine),
            None if tag == Full::Disk.tag() => Some(Full::Disk),
            Some(_) | None => None,
        }
    }

    /// The end of a step that this ended.
    pub fn end(self) -> StepEnd {
        match self {
            Full::Memory(_) => StepEnd::OutOfMemory,
            Full::MemoryTogether(_) => StepEnd::OutOfMemoryTogether,
            Full::MemoryOfMachine => StepEnd::OutOfMemoryOfMachine,
            Full::Disk => StepEnd::DiskFull,
        }
    }

    /// The reason of the step.
    pub fn text(self) -> String {
        match self {
            Full::Memory(mb) => format!("it used more than {} of memory and was ended", crate::job_memory::shown(mb)),
            Full::MemoryTogether(mb) => format!("the steps of this machine together used up its memory, {} for all of them, and this one was ended", crate::job_memory::shown(mb)),
            Full::MemoryOfMachine => "the memory of this machine was used up, and the kernel ended the step".to_string(),
            Full::Disk => "the disk of this machine is full, and the step was ended".to_string(),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// a step

/// How a step ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepEnd {
    Passed,
    Failed,
    /// It failed or its time was over, and `continue-on-error` lets that pass: the outcome is a failure, the conclusion a success.
    LetPass,
    /// It ended, and what it did says nothing (a program was not there, a secret had to be kept back). `continue-on-error` does not let that pass.
    NoResult,
    /// Its own limit of time ended it.
    TimedOut,
    /// It used more memory than a step may have ([`Full::Memory`]). `continue-on-error` does not let that pass, and neither the next three: the step
    /// did not end by itself.
    OutOfMemory,
    /// All steps of this machine together used up their memory ([`Full::MemoryTogether`]).
    OutOfMemoryTogether,
    /// The kernel ended it, and the memory of the machine was used up ([`Full::MemoryOfMachine`]).
    OutOfMemoryOfMachine,
    /// The disk of the machine was full ([`Full::Disk`]).
    DiskFull,
    /// Its files or its log took more than a job may take. `continue-on-error` does not let that pass: azci ended it.
    OverLimit,
    /// The `timeout-minutes` of the job ended it, or were over before it began.
    JobTimedOut,
    Cancelled,
    /// What an earlier job made was given from a folder, and that job did not run here.
    Assumed,
    /// azci did it in its own way: the checkout, a cache, a toolchain, the artifact of a job of this run.
    Provided,
    Collected,
    /// The workflow leaves it out: its `if` is false.
    Skipped,
    /// A step before it failed, and its `if` does not ask for that. GitHub skips it too.
    Held,
    /// A step before it could not run here, or the time of the job was over: nobody came as far as this one.
    NotReached,
    LeftOut(Cause),
    CouldNotRun,
}

impl StepEnd {
    /// Every end without a cause.
    const PLAIN: [StepEnd; 19] = [
        StepEnd::Passed,
        StepEnd::Failed,
        StepEnd::LetPass,
        StepEnd::NoResult,
        StepEnd::TimedOut,
        StepEnd::OutOfMemory,
        StepEnd::OutOfMemoryTogether,
        StepEnd::OutOfMemoryOfMachine,
        StepEnd::DiskFull,
        StepEnd::OverLimit,
        StepEnd::JobTimedOut,
        StepEnd::Cancelled,
        StepEnd::Assumed,
        StepEnd::Provided,
        StepEnd::Collected,
        StepEnd::Skipped,
        StepEnd::Held,
        StepEnd::NotReached,
        StepEnd::CouldNotRun,
    ];

    pub fn all() -> impl Iterator<Item = StepEnd> {
        StepEnd::PLAIN.into_iter().chain(Cause::ALL.into_iter().map(StepEnd::LeftOut))
    }

    pub fn word(self) -> &'static str {
        match self {
            StepEnd::Passed => "passed",
            StepEnd::Failed => "failed",
            StepEnd::LetPass => "failed, let pass",
            StepEnd::NoResult => "no result",
            StepEnd::TimedOut => "timed out",
            StepEnd::OutOfMemory => "out of memory",
            StepEnd::OutOfMemoryTogether => "out of memory together",
            StepEnd::OutOfMemoryOfMachine => "machine out of memory",
            StepEnd::DiskFull => "disk full",
            StepEnd::OverLimit => "over its limit",
            StepEnd::JobTimedOut => "job timed out",
            StepEnd::Cancelled => "cancelled",
            StepEnd::Assumed => "assumed",
            StepEnd::Provided => "provided",
            StepEnd::Collected => "collected",
            StepEnd::Skipped => "skipped",
            StepEnd::Held => "not run",
            StepEnd::NotReached => "not reached",
            StepEnd::LeftOut(_) => "left out",
            StepEnd::CouldNotRun => "could not run",
        }
    }

    /// The end with its cause as one word, for a line of a file.
    pub fn tag(self) -> String {
        match self {
            StepEnd::LeftOut(cause) => format!("{}:{}", self.word(), cause.word()),
            other => other.word().to_string(),
        }
    }

    /// The end that a [`StepEnd::tag`] names. `None`: a word that this azci does not know, which is no end of any kind.
    pub fn of_tag(tag: &str) -> Option<StepEnd> {
        StepEnd::all().find(|end| end.tag() == tag)
    }

    /// Whether a program of the step ran.
    pub fn has_run(self) -> bool {
        match self {
            StepEnd::Passed
            | StepEnd::Failed
            | StepEnd::LetPass
            | StepEnd::NoResult
            | StepEnd::TimedOut
            | StepEnd::OutOfMemory
            | StepEnd::OutOfMemoryTogether
            | StepEnd::OutOfMemoryOfMachine
            | StepEnd::DiskFull
            | StepEnd::OverLimit
            | StepEnd::JobTimedOut
            | StepEnd::Cancelled => true,
            StepEnd::Assumed | StepEnd::Provided | StepEnd::Collected | StepEnd::Skipped | StepEnd::Held | StepEnd::NotReached | StepEnd::LeftOut(_) | StepEnd::CouldNotRun => false,
        }
    }

    /// Whether the steps after it see a failure, unless `continue-on-error` lets it pass.
    pub fn is_failure(self) -> bool {
        match self {
            StepEnd::Failed
            | StepEnd::NoResult
            | StepEnd::TimedOut
            | StepEnd::OutOfMemory
            | StepEnd::OutOfMemoryTogether
            | StepEnd::OutOfMemoryOfMachine
            | StepEnd::DiskFull
            | StepEnd::OverLimit
            | StepEnd::JobTimedOut
            | StepEnd::Cancelled => true,
            StepEnd::Passed
            | StepEnd::LetPass
            | StepEnd::Assumed
            | StepEnd::Provided
            | StepEnd::Collected
            | StepEnd::Skipped
            | StepEnd::Held
            | StepEnd::NotReached
            | StepEnd::LeftOut(_)
            | StepEnd::CouldNotRun => false,
        }
    }

    /// Whether `continue-on-error` can let it pass.
    pub fn may_be_let_pass(self) -> bool {
        match self {
            StepEnd::Failed | StepEnd::TimedOut => true,
            StepEnd::Passed
            | StepEnd::LetPass
            | StepEnd::NoResult
            | StepEnd::OutOfMemory
            | StepEnd::OutOfMemoryTogether
            | StepEnd::OutOfMemoryOfMachine
            | StepEnd::DiskFull
            | StepEnd::OverLimit
            | StepEnd::JobTimedOut
            | StepEnd::Cancelled
            | StepEnd::Assumed
            | StepEnd::Provided
            | StepEnd::Collected
            | StepEnd::Skipped
            | StepEnd::Held
            | StepEnd::NotReached
            | StepEnd::LeftOut(_)
            | StepEnd::CouldNotRun => false,
        }
    }

    /// Whether it stands in the list of what keeps the job from passing here.
    pub fn is_a_blocker(self) -> bool {
        match self {
            StepEnd::Failed
            | StepEnd::LetPass
            | StepEnd::NoResult
            | StepEnd::TimedOut
            | StepEnd::OutOfMemory
            | StepEnd::OutOfMemoryTogether
            | StepEnd::OutOfMemoryOfMachine
            | StepEnd::DiskFull
            | StepEnd::OverLimit
            | StepEnd::JobTimedOut
            | StepEnd::Cancelled
            | StepEnd::CouldNotRun => true,
            // what is held or not reached follows from another step, and what is left out has a list of its own
            StepEnd::Passed
            | StepEnd::Assumed
            | StepEnd::Provided
            | StepEnd::Collected
            | StepEnd::Skipped
            | StepEnd::Held
            | StepEnd::NotReached
            | StepEnd::LeftOut(_) => false,
        }
    }

    /// `steps.X.outcome`. `None`: nobody knows it here, and an expression that reads it is not known either.
    pub fn outcome(self) -> Option<Outcome> {
        match self {
            StepEnd::Passed | StepEnd::Assumed | StepEnd::Provided | StepEnd::Collected => Some(Outcome::Success),
            StepEnd::Failed
            | StepEnd::LetPass
            | StepEnd::NoResult
            | StepEnd::TimedOut
            | StepEnd::OutOfMemory
            | StepEnd::OutOfMemoryTogether
            | StepEnd::OutOfMemoryOfMachine
            | StepEnd::DiskFull
            | StepEnd::OverLimit => Some(Outcome::Failure),
            StepEnd::JobTimedOut | StepEnd::Cancelled => Some(Outcome::Cancelled),
            StepEnd::Skipped | StepEnd::Held => Some(Outcome::Skipped),
            StepEnd::NotReached | StepEnd::LeftOut(_) | StepEnd::CouldNotRun => None,
        }
    }

    pub fn standing(self) -> Standing {
        match self {
            StepEnd::Passed | StepEnd::Assumed | StepEnd::Provided | StepEnd::Collected => Standing::Passed,
            StepEnd::Failed
            | StepEnd::LetPass
            | StepEnd::NoResult
            | StepEnd::OutOfMemory
            | StepEnd::OutOfMemoryTogether
            | StepEnd::OutOfMemoryOfMachine
            | StepEnd::DiskFull
            | StepEnd::OverLimit => Standing::Failed,
            StepEnd::TimedOut | StepEnd::JobTimedOut => Standing::TimedOut,
            StepEnd::Cancelled => Standing::Cancelled,
            StepEnd::Skipped | StepEnd::Held => Standing::Skipped,
            StepEnd::LeftOut(_) => Standing::LeftOut,
            StepEnd::NotReached | StepEnd::CouldNotRun => Standing::Blocked,
        }
    }

    /// What it counts for its job. `left` makes the entry of a step that was left out.
    pub fn part(self, left: impl FnOnce(Cause) -> Left) -> Part {
        match self {
            StepEnd::Passed | StepEnd::LetPass | StepEnd::Assumed | StepEnd::Provided | StepEnd::Collected => Part::Passed,
            StepEnd::Failed
            | StepEnd::NoResult
            | StepEnd::TimedOut
            | StepEnd::OutOfMemory
            | StepEnd::OutOfMemoryTogether
            | StepEnd::OutOfMemoryOfMachine
            | StepEnd::DiskFull
            | StepEnd::OverLimit => Part::Failed,
            StepEnd::JobTimedOut => Part::TimedOut,
            StepEnd::Cancelled => Part::Cancelled,
            // the step that failed stands in the list itself, and it can be one that `continue-on-error` lets pass
            StepEnd::Skipped | StepEnd::Held => Part::Skipped,
            StepEnd::NotReached | StepEnd::CouldNotRun => Part::NotRun,
            StepEnd::LeftOut(cause) => Part::LeftOut(left(cause)),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the verdict of a job and of a run

/// What one step counts for its job, and one job for its run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Passed,
    /// The workflow leaves it out.
    Skipped,
    Failed,
    TimedOut,
    LeftOut(Left),
    /// It had to run and could not.
    NotRun,
    Cancelled,
    /// Whoever ran it is gone, and nobody knows how it ended.
    Lost,
}

/// How a job or a run ended.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// All of it was done, or what is missing is what azci.json names: `without`.
    Passed { without: Vec<Left> },
    /// Nothing failed, and azci left something out that azci.json does not name.
    Partly(Vec<Left>),
    Failed,
    /// `timeout-minutes` of the job ended it.
    TimedOut,
    /// Something had to run and could not, or there was nothing at all.
    NotRun,
    Cancelled,
    Lost,
}

/// The parts that end a verdict at once, the worst last.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Worst {
    Nothing,
    NotRun,
    Lost,
    TimedOut,
    Failed,
    Cancelled,
}

/// The verdict of a job out of its steps, and of a run out of its jobs. Nothing else in azci makes one.
pub fn judge(parts: impl IntoIterator<Item = Part>) -> Verdict {
    let (mut any, mut worst, mut left) = (false, Worst::Nothing, Vec::new());
    for part in parts {
        any = true;
        let one = match part {
            Part::Passed | Part::Skipped => Worst::Nothing,
            Part::LeftOut(one) => {
                left.push(one);
                Worst::Nothing
            }
            Part::NotRun => Worst::NotRun,
            Part::Lost => Worst::Lost,
            Part::TimedOut => Worst::TimedOut,
            Part::Failed => Worst::Failed,
            Part::Cancelled => Worst::Cancelled,
        };
        worst = worst.max(one);
    }
    match worst {
        Worst::Cancelled => Verdict::Cancelled,
        Worst::Failed => Verdict::Failed,
        Worst::TimedOut => Verdict::TimedOut,
        Worst::Lost => Verdict::Lost,
        Worst::NotRun => Verdict::NotRun,
        Worst::Nothing if !any => Verdict::NotRun,
        Worst::Nothing if left.iter().any(|one| one.agreed == Agreed::No) => Verdict::Partly(left),
        Worst::Nothing => Verdict::Passed { without: left },
    }
}

impl Verdict {
    /// The exit code of `azci job` and of `azci run`.
    pub fn exit_code(&self) -> u8 {
        match self {
            Verdict::Passed { .. } => 0,
            Verdict::Partly(_) => LEFT_OUT_EXIT,
            Verdict::Failed | Verdict::TimedOut | Verdict::Lost => 1,
            Verdict::NotRun => NOT_RUN_EXIT,
            Verdict::Cancelled => CANCELLED_EXIT,
        }
    }

    pub fn word(&self) -> &'static str {
        self.standing().word()
    }

    /// The verdict in a sentence, with what was left out.
    pub fn text(&self) -> String {
        match self {
            Verdict::Passed { without } if without.is_empty() => self.word().to_string(),
            Verdict::Passed { without } => format!("{} without: {}", self.word(), told(without)),
            Verdict::Partly(left) => format!("{}, left out: {}", self.word(), told(left)),
            Verdict::Failed | Verdict::TimedOut | Verdict::NotRun | Verdict::Cancelled | Verdict::Lost => self.word().to_string(),
        }
    }

    pub fn standing(&self) -> Standing {
        match self {
            Verdict::Passed { .. } => Standing::Passed,
            Verdict::Partly(_) => Standing::Partly,
            Verdict::Failed => Standing::Failed,
            Verdict::TimedOut => Standing::TimedOut,
            Verdict::NotRun => Standing::Blocked,
            Verdict::Cancelled => Standing::Cancelled,
            Verdict::Lost => Standing::Lost,
        }
    }

    /// The state of the job of the store that shows it.
    pub fn status(&self) -> Status {
        match self {
            Verdict::Passed { .. } => Status::Passed,
            Verdict::Partly(_) => Status::Partly,
            Verdict::Failed | Verdict::TimedOut | Verdict::NotRun => Status::Failed,
            Verdict::Cancelled => Status::Cancelled,
            Verdict::Lost => Status::Lost,
        }
    }

    /// What stands beside the commit. A verdict that says nothing about the change itself is an error and no failure.
    pub fn mark(&self) -> Mark {
        match self {
            Verdict::Passed { .. } => Mark::Success,
            Verdict::Failed | Verdict::TimedOut => Mark::Failure,
            Verdict::Partly(_) | Verdict::NotRun | Verdict::Cancelled | Verdict::Lost => Mark::Error,
        }
    }

    /// `needs.X.result`. `None`: nobody knows here what GitHub would say.
    pub fn result(&self) -> Option<Outcome> {
        match self {
            Verdict::Passed { .. } => Some(Outcome::Success),
            Verdict::Failed => Some(Outcome::Failure),
            Verdict::TimedOut | Verdict::Cancelled => Some(Outcome::Cancelled),
            Verdict::Partly(_) | Verdict::NotRun | Verdict::Lost => None,
        }
    }

    /// Whether the files that the job leaves are whole, so that a cache may keep them.
    pub fn keeps_files(&self) -> bool {
        match self {
            Verdict::Passed { .. } => true,
            Verdict::Partly(left) => left.iter().all(|one| one.cause.only_sends()),
            Verdict::Failed | Verdict::TimedOut | Verdict::NotRun | Verdict::Cancelled | Verdict::Lost => false,
        }
    }

    /// Everything that was left out, agreed or not.
    pub fn left(&self) -> &[Left] {
        match self {
            Verdict::Passed { without } => without,
            Verdict::Partly(left) => left,
            Verdict::Failed | Verdict::TimedOut | Verdict::NotRun | Verdict::Cancelled | Verdict::Lost => &[],
        }
    }
}

/// What a result rests on besides the steps that ran here. It makes no verdict better or worse, and it is said.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Basis {
    /// The files of another job were given from a folder, and that job did not run here.
    pub assumed: bool,
    /// Something stood in for what GitHub has, or the `if` of a step was not known.
    pub approximated: bool,
    /// A step asked GitHub or a host: the answer can be another one the next time.
    pub asked: bool,
}

impl Basis {
    /// `(assumed, approximated)`; empty when the result rests on nothing else.
    pub fn text(self) -> String {
        let words: Vec<&str> = [(self.assumed, "assumed"), (self.approximated, "approximated"), (self.asked, "it asked GitHub or a host")].into_iter().filter(|(is, _)| *is).map(|(_, word)| word).collect();
        if words.is_empty() { String::new() } else { format!("({})", words.join(", ")) }
    }

    pub fn put_into(self, value: &mut Value) {
        for (name, is) in [("assumed", self.assumed), ("approximated", self.approximated), ("asked", self.asked)] {
            value[name] = json!(is);
        }
    }

    pub fn of_json(value: &Value) -> Result<Basis, String> {
        let is = |name: &str| value[name].as_bool().ok_or_else(|| format!("it does not say whether it was {name}"));
        Ok(Basis { assumed: is("assumed")?, approximated: is("approximated")?, asked: is("asked")? })
    }
}

/// The verdict that the report of `azci job --json` stands for. Its steps are judged again: a report whose word is another one than its steps make,
/// or that has a word which is not known here, says nothing.
pub fn of_report(report: &Value) -> Result<Verdict, String> {
    let word = report["result"].as_str().ok_or("it gave no report of its steps")?;
    let steps = report["steps"].as_array().ok_or("its report has no steps")?;
    let mut left = left_of_json(&report["left_out"]).map_err(|why| format!("its report cannot be read: {why}"))?;
    let mut parts = Vec::new();
    for step in steps {
        let (number, state) = (step["n"].as_u64().and_then(|n| usize::try_from(n).ok()), step["state"].as_str().unwrap_or(""));
        let end = StepEnd::of_tag(state).ok_or_else(|| format!("its report has a step with the state {:?}, which is not known here", crate::textfmt::cut(state, 80)))?;
        parts.push(match end {
            StepEnd::LeftOut(cause) => {
                let at = left.iter().position(|one| one.number == number && one.cause == cause).ok_or("its report does not say what it left out")?;
                Part::LeftOut(left.remove(at))
            }
            other => other.part(|cause| Left { number, step: String::new(), cause, what: String::new(), agreed: Agreed::No }),
        });
    }
    let none = parts.is_empty();
    // what is no step: files that did not arrive
    parts.extend(left.into_iter().map(Part::LeftOut));
    let verdict = if none { Verdict::NotRun } else { judge(parts) };
    if verdict.word() != word {
        return Err(format!("its report says {:?}, and its steps say {:?}", crate::textfmt::cut(word, 80), verdict.word()));
    }
    Ok(verdict)
}

/// The verdict that the summary of a run stands for (`run.json`). Its jobs are judged again: a summary whose word is another one than its jobs make
/// says nothing.
pub fn of_run(summary: &Value) -> Result<Verdict, String> {
    let word = summary["state"].as_str().ok_or("the summary of the run does not say how it ended")?;
    // the one who cancelled it is not among the jobs
    if word == Verdict::Cancelled.word() {
        return Ok(Verdict::Cancelled);
    }
    let mut parts = Vec::new();
    for row in summary["jobs"].as_array().ok_or("the summary of the run has no jobs")? {
        let (end, without) = Final::of_row(row)?;
        parts.extend(end.parts(row["id"].as_str().unwrap_or("a job"), &without));
    }
    parts.extend(left_of_json(&summary["left_out"])?.into_iter().map(Part::LeftOut));
    parts.extend(summary["missing"].as_array().ok_or("the summary of the run does not say what is missing")?.iter().map(|_| Part::Failed));
    let verdict = judge(parts);
    if verdict.word() != word {
        return Err(format!("the summary of the run says {:?}, and its jobs say {:?}", crate::textfmt::cut(word, 80), verdict.word()));
    }
    Ok(verdict)
}

// ---------------------------------------------------------------------------------------------------------------
// a job of a run

/// What `azci job` says of the job that it ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Judged {
    pub end: Final,
    /// What it passed without, as azci.json says.
    pub without: Vec<Left>,
    pub basis: Basis,
}

impl Judged {
    pub fn failed(why: String) -> Judged {
        Judged { end: Final::Failed(why), without: Vec::new(), basis: Basis::default() }
    }
}

/// The first step of a report that ended in one of these ways: `step 4 Build: exit 1`.
fn first_step(report: &Value, is: impl Fn(StepEnd) -> bool) -> Option<String> {
    let step = report["steps"].as_array()?.iter().find(|step| step["state"].as_str().and_then(StepEnd::of_tag).is_some_and(&is))?;
    let reason = step["reason"].as_str().filter(|reason| !reason.is_empty()).map_or(String::new(), |reason| format!(": {reason}"));
    Some(plain(&crate::textfmt::cut(&format!("step {} {}{reason}", step["n"], step["label"].as_str().unwrap_or("")), MOST_TEXT)))
}

/// How a job of a run ended, out of the exit code of `azci job` and its report. The two have to say the same: a code without its report, or a
/// report that says something else, is a failure and never a pass.
pub fn of_job(exit: Option<i32>, report: &Value) -> Judged {
    let said = exit.map_or_else(|| "a signal".to_string(), |code| format!("exit {code}"));
    let verdict = match of_report(report) {
        Ok(verdict) => verdict,
        Err(_) if exit == Some(i32::from(CANCELLED_EXIT)) => Verdict::Cancelled,
        Err(why) => return Judged::failed(format!("azci job ended with {said}, but {why}")),
    };
    if exit != Some(i32::from(verdict.exit_code())) {
        return Judged::failed(format!("azci job ended with {said}, and its report says {:?}", verdict.word()));
    }
    // one that was cancelled may have no report at all
    let basis = match (Basis::of_json(report), &verdict) {
        (Ok(basis), _) => basis,
        (Err(_), Verdict::Cancelled) => Basis::default(),
        (Err(why), Verdict::Passed { .. } | Verdict::Partly(_) | Verdict::Failed | Verdict::TimedOut | Verdict::NotRun | Verdict::Lost) => return Judged::failed(format!("azci job ended with {said}, but its report cannot be read: {why}")),
    };
    let why = match &verdict {
        Verdict::Passed { .. } | Verdict::Partly(_) | Verdict::Cancelled => String::new(),
        Verdict::Failed => first_step(report, |end| end.part(|cause| Left { number: None, step: String::new(), cause, what: String::new(), agreed: Agreed::No }) == Part::Failed).unwrap_or_else(|| "a step failed".to_string()),
        Verdict::TimedOut => first_step(report, |end| end == StepEnd::JobTimedOut).unwrap_or_else(|| "the time of the job was over".to_string()),
        Verdict::NotRun => first_step(report, |end| end == StepEnd::CouldNotRun).unwrap_or_else(|| "none of its steps could run here".to_string()),
        Verdict::Lost => "nobody knows how its steps ended".to_string(),
    };
    let (end, without) = Final::of(verdict, why);
    Judged { end, without, basis }
}

/// Whether a job had begun on a machine that says nothing any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HadBegun {
    Yes,
    /// It was sent whole, and no answer came.
    NotKnown,
}

impl HadBegun {
    pub fn word(self) -> &'static str {
        match self {
            HadBegun::Yes => "yes",
            HadBegun::NotKnown => "not-known",
        }
    }

    /// Every other word is "not known".
    pub fn of_word(word: &str) -> HadBegun {
        if word == HadBegun::Yes.word() { HadBegun::Yes } else { HadBegun::NotKnown }
    }
}

/// A machine that stopped answering while it had a job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Silent {
    pub machine: String,
    /// The last time that it answered, in milliseconds since 1970; `None` when nobody noted it.
    pub last_ms: Option<u64>,
    pub began: HadBegun,
    /// What went wrong last; empty when it only was silent.
    pub why: String,
}

impl Silent {
    pub fn text(&self) -> String {
        let last = self.last_ms.map_or("nobody noted its last contact".to_string(), |ms| format!("its last contact was at {}", crate::clock::iso_time(ms)));
        let why = if self.why.is_empty() { String::new() } else { format!(" ({})", self.why) };
        let began = match self.began {
            HadBegun::Yes => "The job had begun there and is not started again by itself",
            HadBegun::NotKnown => "It is not known whether the job began there, so it is not started again by itself",
        };
        format!("{} stopped answering, {last}{why}. {began}", self.machine)
    }

    fn to_json(&self) -> Value {
        json!({"machine": self.machine, "last_ms": self.last_ms, "began": self.began.word(), "why": self.why})
    }

    fn of_json(value: &Value) -> Result<Option<Silent>, String> {
        if value.is_null() {
            return Ok(None);
        }
        let machine = plain(value["machine"].as_str().ok_or("a job went to a machine that stopped answering, and the machine is not named")?);
        Ok(Some(Silent { machine, last_ms: value["last_ms"].as_u64(), began: HadBegun::of_word(value["began"].as_str().unwrap_or("")), why: plain(value["why"].as_str().unwrap_or("")) }))
    }
}

/// How a job of a run ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Final {
    Passed,
    /// It ran, nothing failed, and azci left something of it out.
    Partly(Vec<Left>),
    Failed(String),
    TimedOut(String),
    Cancelled,
    /// It began on a machine that lost it, stopped it or gave an answer that does not hold.
    Lost(String),
    /// The machine that ran it, or was to run it, stopped answering: nobody knows here how it ended.
    StoppedAnswering(Silent),
    /// The workflow leaves it out: its `if:`, or a job that it needs.
    Skipped(String),
    /// azci leaves all of it out.
    LeftOut(Cause, String),
    /// It cannot run on any machine of the run.
    Blocked(String),
    /// The same job passed on this node in the run with this code: it was not started again.
    Unchanged(Code),
}

impl Final {
    /// The end of a job with this verdict, and what it passed without. `why`: what stopped it.
    fn of(verdict: Verdict, why: String) -> (Final, Vec<Left>) {
        let end = match verdict {
            Verdict::Passed { without } => return (Final::Passed, without),
            Verdict::Partly(left) => Final::Partly(left),
            Verdict::Failed => Final::Failed(why),
            Verdict::TimedOut => Final::TimedOut(why),
            Verdict::NotRun => Final::Blocked(why),
            Verdict::Cancelled => Final::Cancelled,
            Verdict::Lost => Final::Lost(why),
        };
        (end, Vec::new())
    }

    pub fn standing(&self) -> Standing {
        match self {
            Final::Passed => Standing::Passed,
            Final::Partly(_) => Standing::Partly,
            Final::Failed(_) => Standing::Failed,
            Final::TimedOut(_) => Standing::TimedOut,
            Final::Cancelled => Standing::Cancelled,
            Final::Lost(_) | Final::StoppedAnswering(_) => Standing::Lost,
            Final::Skipped(_) => Standing::Skipped,
            Final::LeftOut(..) => Standing::LeftOut,
            Final::Blocked(_) => Standing::Blocked,
            Final::Unchanged(_) => Standing::Unchanged,
        }
    }

    pub fn word(&self) -> &'static str {
        self.standing().word()
    }

    /// What happened, for a sentence about a job that another one needs.
    pub fn past(&self) -> &'static str {
        match self {
            Final::Passed => "passed",
            Final::Partly(_) => "ran in part",
            Final::Failed(_) => "failed",
            Final::TimedOut(_) => "ran out of time",
            Final::Cancelled => "was cancelled",
            Final::Lost(_) => "was lost",
            Final::StoppedAnswering(_) => "went to a machine that stopped answering",
            Final::Skipped(_) => "was skipped",
            Final::LeftOut(..) => "was left out",
            Final::Blocked(_) => "could not run",
            Final::Unchanged(_) => "was unchanged",
        }
    }

    /// Why it ended so; empty for a pass.
    pub fn reason(&self) -> String {
        match self {
            Final::Passed | Final::Unchanged(_) | Final::Cancelled => String::new(),
            Final::Partly(left) => format!("left out: {}", told(left)),
            Final::Failed(why) | Final::TimedOut(why) | Final::Lost(why) | Final::Skipped(why) | Final::LeftOut(_, why) | Final::Blocked(why) => why.clone(),
            Final::StoppedAnswering(silent) => silent.text(),
        }
    }

    /// What the job left out, agreed or not. `without`: what it passed without.
    pub fn left_with<'a>(&'a self, without: &'a [Left]) -> &'a [Left] {
        match self {
            Final::Partly(left) => left,
            Final::Passed => without,
            Final::Failed(_) | Final::TimedOut(_) | Final::Cancelled | Final::Lost(_) | Final::StoppedAnswering(_) | Final::Skipped(_) | Final::LeftOut(..) | Final::Blocked(_) | Final::Unchanged(_) => &[],
        }
    }

    /// Whether a job that needs it starts.
    pub fn starts_the_next(&self) -> bool {
        match self {
            // the files of a job that ran in part are there; what it says of `needs.X.result` is not known
            Final::Passed | Final::Unchanged(_) | Final::Partly(_) => true,
            Final::Failed(_) | Final::TimedOut(_) | Final::Cancelled | Final::Lost(_) | Final::StoppedAnswering(_) | Final::Skipped(_) | Final::LeftOut(..) | Final::Blocked(_) => false,
        }
    }

    /// The end of a job that needs this one and does not start for it.
    pub fn of_the_next(&self, why: String) -> Final {
        match self {
            // GitHub skips it too
            Final::Failed(_) | Final::TimedOut(_) | Final::Cancelled | Final::Lost(_) | Final::StoppedAnswering(_) | Final::Skipped(_) => Final::Skipped(why),
            Final::LeftOut(..) => Final::LeftOut(Cause::NeedsLeftOut, why),
            // on GitHub it would run
            Final::Blocked(_) => Final::Blocked(why),
            Final::Passed | Final::Unchanged(_) | Final::Partly(_) => Final::Blocked(why),
        }
    }

    /// Whether the memory of the run keeps it, so that the same job is not started again.
    pub fn may_be_remembered(&self) -> bool {
        match self {
            Final::Passed => true,
            Final::Partly(_)
            | Final::Failed(_)
            | Final::TimedOut(_)
            | Final::Cancelled
            | Final::Lost(_)
            | Final::StoppedAnswering(_)
            | Final::Skipped(_)
            | Final::LeftOut(..)
            | Final::Blocked(_)
            | Final::Unchanged(_) => false,
        }
    }

    /// Whether its log has to be there: a program of it ran.
    pub fn has_a_log(&self) -> bool {
        match self {
            Final::Passed | Final::Partly(_) | Final::Failed(_) | Final::TimedOut(_) | Final::Cancelled | Final::Lost(_) | Final::StoppedAnswering(_) => true,
            Final::Skipped(_) | Final::LeftOut(..) | Final::Blocked(_) | Final::Unchanged(_) => false,
        }
    }

    /// What it counts for its run. `id`: its name there; `without`: what it passed without.
    pub fn parts(&self, id: &str, without: &[Left]) -> Vec<Part> {
        let in_job = |left: &[Left]| -> Vec<Part> { left.iter().map(|one| Part::LeftOut(Left { step: format!("{id}, {}", one.step).trim_end_matches(", ").to_string(), ..one.clone() })).collect() };
        match self {
            Final::Passed | Final::Unchanged(_) => std::iter::once(Part::Passed).chain(in_job(without)).collect(),
            Final::Partly(left) => in_job(left),
            Final::Failed(_) => vec![Part::Failed],
            Final::TimedOut(_) => vec![Part::TimedOut],
            Final::Cancelled => vec![Part::Cancelled],
            Final::Lost(_) | Final::StoppedAnswering(_) => vec![Part::Lost],
            Final::Skipped(_) => vec![Part::Skipped],
            Final::LeftOut(cause, why) => vec![Part::LeftOut(Left { number: None, step: id.to_string(), cause: *cause, what: why.clone(), agreed: Agreed::No })],
            Final::Blocked(_) => vec![Part::NotRun],
        }
    }

    /// The same end with other parts left out: `change` takes the list of what the job left out, agreed or not. An end that left nothing out by itself
    /// stays as it is.
    pub fn judged_again(self, without: Vec<Left>, change: impl FnOnce(&mut Vec<Left>)) -> (Final, Vec<Left>) {
        let mut left = match self {
            Final::Partly(left) => left,
            Final::Passed => without,
            other @ (Final::Failed(_) | Final::TimedOut(_) | Final::Cancelled | Final::Lost(_) | Final::StoppedAnswering(_) | Final::Skipped(_) | Final::LeftOut(..) | Final::Blocked(_) | Final::Unchanged(_)) => return (other, without),
        };
        change(&mut left);
        // the job ran and nothing in it failed: what it left out decides
        Final::of(judge(std::iter::once(Part::Passed).chain(left.into_iter().map(Part::LeftOut))), String::new())
    }

    /// The end of a job in the summary of its run ([`Final::put_into`]), with what it passed without. A row that cannot be read is an error.
    pub fn of_row(row: &Value) -> Result<(Final, Vec<Left>), String> {
        let word = row["state"].as_str().ok_or("a job of the run has no state")?;
        let why = || plain(row["reason"].as_str().unwrap_or(""));
        let left = left_of_json(&row["left_out"])?;
        let end = match Standing::of_word(word) {
            Some(Standing::Passed) => Final::Passed,
            Some(Standing::Partly) => return Ok((Final::Partly(left), Vec::new())),
            Some(Standing::Failed) => Final::Failed(why()),
            Some(Standing::TimedOut) => Final::TimedOut(why()),
            Some(Standing::Cancelled) => Final::Cancelled,
            Some(Standing::Lost) => Silent::of_json(&row["stopped_answering"])?.map_or_else(|| Final::Lost(why()), Final::StoppedAnswering),
            Some(Standing::Skipped) => Final::Skipped(why()),
            Some(Standing::LeftOut) => Final::LeftOut(row["cause"].as_str().and_then(Cause::named).ok_or("a job was left out, and the cause is not known here")?, why()),
            Some(Standing::Blocked) => Final::Blocked(why()),
            Some(Standing::Unchanged) => Final::Unchanged(row["unchanged_since"].as_str().and_then(Code::parse).ok_or("a job is unchanged, and the run is not named")?),
            Some(Standing::Waiting | Standing::Running) | None => return Err(format!("the state {:?} of a job is no end that is known here", crate::textfmt::cut(word, 80))),
        };
        Ok((end, left))
    }

    /// Writes the end into the row of the job in the summary of its run.
    pub fn put_into(&self, row: &mut Value, without: &[Left]) {
        row["state"] = json!(self.word());
        row["reason"] = json!(self.reason());
        row["left_out"] = left_to_json(if let Final::Partly(left) = self { left } else { without });
        row["cause"] = if let Final::LeftOut(cause, _) = self { json!(cause.word()) } else { Value::Null };
        row["unchanged_since"] = if let Final::Unchanged(since) = self { json!(since.to_string()) } else { Value::Null };
        row["stopped_answering"] = if let Final::StoppedAnswering(silent) = self { silent.to_json() } else { Value::Null };
    }
}

// ---------------------------------------------------------------------------------------------------------------
// where a run, a job or a step stands, also while it goes on

/// Where a run, a job or a step stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    /// It waits for another job or for a free slot.
    Waiting,
    Running,
    Passed,
    /// The same job passed before with the same files: it was not run again.
    Unchanged,
    /// Nothing failed, and azci left something out.
    Partly,
    Failed,
    TimedOut,
    Cancelled,
    /// The workflow leaves it out.
    Skipped,
    /// azci leaves it out.
    LeftOut,
    /// It had to run and could not.
    Blocked,
    /// Its process ended without an answer, or nobody here knows the word that it ended with.
    Lost,
}

impl Standing {
    pub const ALL: [Standing; 12] = [
        Standing::Waiting,
        Standing::Running,
        Standing::Passed,
        Standing::Unchanged,
        Standing::Partly,
        Standing::Failed,
        Standing::TimedOut,
        Standing::Cancelled,
        Standing::Skipped,
        Standing::LeftOut,
        Standing::Blocked,
        Standing::Lost,
    ];

    /// The word in an answer to another machine, in the summary of a run and in the report of a job.
    pub fn word(self) -> &'static str {
        match self {
            Standing::Waiting => "waiting",
            Standing::Running => "running",
            Standing::Passed => "passed",
            Standing::Unchanged => "unchanged",
            Standing::Partly => "partly",
            Standing::Failed => "failed",
            Standing::TimedOut => "timed out",
            Standing::Cancelled => "cancelled",
            Standing::Skipped => "skipped",
            Standing::LeftOut => "left out",
            Standing::Blocked => "blocked",
            Standing::Lost => "lost",
        }
    }

    pub fn of_word(word: &str) -> Option<Standing> {
        Standing::ALL.into_iter().find(|one| one.word() == word)
    }

    /// The standing of a word that another program wrote. One that is not known here says nothing about the run: it reads as lost.
    pub fn named(word: &str) -> Standing {
        Standing::of_word(word).unwrap_or(Standing::Lost)
    }

    pub fn of_status(status: Status) -> Standing {
        match status {
            Status::Preparing | Status::Running => Standing::Running,
            Status::Passed => Standing::Passed,
            Status::Partly => Standing::Partly,
            Status::Failed => Standing::Failed,
            Status::Cancelled => Standing::Cancelled,
            Status::Lost => Standing::Lost,
        }
    }

    /// Whether nothing changes any more.
    pub fn is_final(self) -> bool {
        match self {
            Standing::Waiting | Standing::Running => false,
            Standing::Passed
            | Standing::Unchanged
            | Standing::Partly
            | Standing::Failed
            | Standing::TimedOut
            | Standing::Cancelled
            | Standing::Skipped
            | Standing::LeftOut
            | Standing::Blocked
            | Standing::Lost => true,
        }
    }

    /// `status` and `conclusion` in the API of GitHub. It has no word for what azci left out and for what could not run, and neither may read as
    /// green: they are failures there.
    pub fn answer(self) -> (&'static str, Option<&'static str>) {
        match self {
            Standing::Waiting => ("queued", None),
            Standing::Running => ("in_progress", None),
            Standing::Passed | Standing::Unchanged => ("completed", Some("success")),
            Standing::Cancelled => ("completed", Some("cancelled")),
            Standing::Skipped => ("completed", Some("skipped")),
            Standing::TimedOut => ("completed", Some("timed_out")),
            Standing::Failed | Standing::Partly | Standing::LeftOut | Standing::Blocked | Standing::Lost => ("completed", Some("failure")),
        }
    }
}

#[cfg(test)]
#[path = "end_test.rs"]
pub(crate) mod tests;
