//! One machine first, then the others one after the other. The first fault ends the run.

/// What came of one machine.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Turnout {
    /// It runs the new version.
    Updated,
    /// It ran it already.
    Current,
    /// It was left as it is for a reason of its own, for example because it is offline or busy with a job. The others go on.
    NotTried(String),
    /// There is no new version for it.
    NoVersion(String),
    /// It keeps its old version, or has it again: why.
    Old(String),
    /// It needs a person: why.
    Broken(String),
    /// It stopped answering during the update: why. It may have the new version, so it is taken back with the others.
    NotKnown(String),
}

/// What the run does with the machines that it had updated when a later one fails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterFault {
    /// All go back, so that all run one version.
    TakeAllBack,
    /// The good ones stay.
    LeaveGood,
}

/// Where a machine is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Updating,
    /// It runs the new version, and is looked at once more before the others follow.
    Watching,
    Ended(Turnout),
    /// It was updated and went back, because another machine failed.
    TakenBack,
    /// The run ended before its turn.
    Skipped,
}

impl Step {
    /// The word in the JSON of the command lines.
    #[must_use]
    pub const fn word(&self) -> &'static str {
        match self {
            Step::Updating => "updating",
            Step::Watching => "watching",
            Step::Ended(Turnout::Updated) => "updated",
            Step::Ended(Turnout::Current) => "current",
            Step::Ended(Turnout::NoVersion(_)) => "no-version",
            Step::Ended(Turnout::NotTried(_)) => "not-tried",
            Step::Ended(Turnout::Old(_)) => "old",
            Step::Ended(Turnout::Broken(_)) => "broken",
            Step::Ended(Turnout::NotKnown(_)) => "not-known",
            Step::TakenBack => "taken-back",
            Step::Skipped => "skipped",
        }
    }

    /// The machine runs the newest version that there is for it.
    #[must_use]
    pub const fn is_good(&self) -> bool {
        match self {
            Step::Ended(Turnout::Updated | Turnout::Current | Turnout::NoVersion(_)) => true,
            Step::Updating | Step::Watching | Step::Ended(Turnout::NotTried(_) | Turnout::Old(_) | Turnout::Broken(_) | Turnout::NotKnown(_)) | Step::TakenBack | Step::Skipped => false,
        }
    }
}

/// What the run does to one machine.
pub trait Machines {
    fn update(&mut self, name: &str) -> Turnout;
    /// Waits, then looks once more at a machine that was updated.
    ///
    /// # Errors
    ///
    /// What is wrong.
    fn watch(&mut self, name: &str) -> Result<(), String>;
    /// Puts the old version back on a machine that runs the new one.
    ///
    /// # Errors
    ///
    /// Going back failed.
    fn back(&mut self, name: &str) -> Result<(), String>;
}

/// Updates `names` in this order. `on` hears of every step.
pub fn run(machines: &mut dyn Machines, names: &[String], after: AfterFault, on: &mut dyn FnMut(&str, &Step)) -> Vec<(String, Step)> {
    let mut out: Vec<(String, Step)> = Vec::with_capacity(names.len());
    let mut failed = false;
    for name in names {
        if failed {
            on(name, &Step::Skipped);
            out.push((name.clone(), Step::Skipped));
            continue;
        }
        on(name, &Step::Updating);
        let mut turnout = machines.update(name);
        if turnout == Turnout::Updated {
            on(name, &Step::Watching);
            if let Err(why) = machines.watch(name) {
                turnout = match machines.back(name) {
                    Ok(()) => Turnout::Old(why),
                    Err(back) => Turnout::Broken(format!("{why}; {back}")),
                };
            }
        }
        let step = Step::Ended(turnout);
        failed = !step.is_good() && !matches!(step, Step::Ended(Turnout::NotTried(_)));
        on(name, &step);
        out.push((name.clone(), step));
    }
    if failed && after == AfterFault::TakeAllBack {
        for (name, step) in out.iter_mut().rev().filter(|(_, step)| matches!(step, Step::Ended(Turnout::Updated | Turnout::NotKnown(_)))) {
            *step = match machines.back(name) {
                Ok(()) => Step::TakenBack,
                Err(why) => Step::Ended(Turnout::NotKnown(why)),
            };
            on(name, step);
        }
    }
    out
}

#[cfg(test)]
#[path = "rollout_test.rs"]
mod tests;
