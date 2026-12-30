//! The runner side of the step cache: which steps of a job restore the outputs of a step and save them, in which scope a run
//! restores, what each restore says, and the lines that `--dry` and `azci check` show.
//!
//! A workflow asks for the cache with two steps (the pattern of `actions/cache`):
//!
//! ```text
//! - id: cg
//!   run: azci cache step restore codegen --deps 'doc/**' --outputs target/codegen
//!   continue-on-error: true
//! - run: cargo run -p azul-doc -- codegen all
//!   if: steps.cg.outputs.hit != 'true'
//! - run: azci cache step save codegen
//!   if: success() && steps.cg.outputs.hit != 'true'
//! ```
//!
//! `azci job` reads the two lines at plan time. The restore runs on the host ahead of the first step: its outputs (`hit`, `key`,
//! `scope`, `reason`) are facts for a second reading of the workflow, so the `if:` of every later step is decided, and the
//! restored files are copied into the work copy. The save runs after the last step, when every step passed and the restore was a
//! miss. The cache itself (keys, entries, signatures, stores) is the library `cache_step`, behind the trait [`Cache`].

use std::{
    fs,
    path::Path,
};

pub use crate::cache_step::{Scope, StepLine as Line, StepRun as Run, StepSpec};
use crate::{
    cache_step::{self, valid_name},
    dircache,
    export::Unknown,
    file_worker::Worker,
    end::StepEnd,
    job_run::{self, Act, Plan, Report},
    speculate,
    workflow::Workflow,
};

/// The most names of `--bust-cache`.
pub const MOST_PATTERNS: usize = 64;
/// The variable that every step of a job has: it marks the place where the two commands are refused.
pub static IN_A_STEP: &str = "AZCI_STEP_RUNNING";

/// The step cache line of a script: `None` for a script that is something else, the step or the sentence that says what is wrong
/// with the line.
pub fn read_line(script: &str) -> Option<Result<Line, String>> {
    cache_step::recognize(script)
}

impl Run {
    /// The run of this process: the variables of GitHub that the launcher gave the job (`GITHUB_EVENT_NAME`, `GITHUB_REF`), the
    /// repository of the checkout, and the settings `AZCI_STEP_PROTECTED` and `AZCI_BUST_CACHE`. `busted` (`--bust-cache`) replaces
    /// the names of the setting when it has some.
    pub fn of(root: &Path, busted: Vec<String>) -> Run {
        Run::lookup(root, None, busted)
    }

    /// The run that `azci run --dry` and `azci check` look at: the event and the ref are those of the plan; the variables of this
    /// process stay out of it.
    pub fn for_event(root: &Path, event: Option<&str>, reference: Option<&str>, busted: Vec<String>) -> Run {
        Run::lookup(root, Some((event.unwrap_or(""), reference.unwrap_or(""))), busted)
    }

    fn lookup(root: &Path, plan: Option<(&str, &str)>, busted: Vec<String>) -> Run {
        let mut vars: Vec<(String, String)> = Vec::new();
        crate::github::add(&mut vars, root);
        let env = crate::environment::variables();
        let get = |name: &str| -> Option<String> {
            match (name, plan) {
                ("GITHUB_EVENT_NAME", Some((event, _))) => Some(event.to_string()),
                ("GITHUB_REF", Some((_, reference))) => Some(reference.to_string()),
                _ => vars.iter().chain(env.iter()).find(|(n, _)| n == name).map(|(_, v)| v.clone()),
            }
        };
        let mut run = Run::from_env(root, &get, &env);
        if !busted.is_empty() {
            run.busted = busted;
        }
        run
    }
}

/// What a restore came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub hit: bool,
    pub key: String,
    pub scope: Scope,
    /// Why it missed, or the line of a hit.
    pub reason: String,
    /// The one line of the log.
    pub line: String,
}

/// A restore step that ran, and its outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Done {
    /// The place of the step in the plan.
    pub number: usize,
    pub id: Option<String>,
    pub name: String,
    pub outcome: Outcome,
}

impl Done {
    /// The line of the log and of the step in the report.
    pub fn line(&self) -> String {
        self.outcome.line.clone()
    }
}

/// What the step cache gives the runner. The library `cache_step` implements it over a store (`step_adapter`); a test implements it
/// with a list.
pub trait Cache {
    /// Restores the outputs of `step` for `run` into the folder `into`, with paths relative to the work copy, and says what came
    /// of it. A miss leaves the folder as it was.
    fn restore(&mut self, step: &StepSpec, run: &Run, into: &Path) -> Outcome;
    /// What a restore would say, from the index of the entries alone: whether it would hit, and the line.
    fn would_restore(&mut self, step: &StepSpec, run: &Run) -> (bool, String);
    /// Keeps the outputs of the step `name` that the restore of this job prepared: whether they were kept, and the line.
    fn save(&mut self, name: &str, run: &Run) -> Result<(bool, String), String>;
    /// What `azci check` adds about a step: the outputs that a dep pattern also names, the outputs that look like a key or a
    /// credential file.
    fn check_notes(&mut self, _step: &StepSpec, _run: &Run) -> Vec<String> {
        Vec::new()
    }
}

/// A cache that is closed for this job: every restore is a miss that gives the reason, and a save reports that reason.
pub struct Closed(pub String);

impl Cache for Closed {
    fn restore(&mut self, step: &StepSpec, run: &Run, _into: &Path) -> Outcome {
        Outcome { hit: false, key: String::new(), scope: run.scope, reason: self.0.clone(), line: format!("azci step-cache: {}: miss: {}", step.name, self.0) }
    }

    fn would_restore(&mut self, step: &StepSpec, _run: &Run) -> (bool, String) {
        (false, format!("azci step-cache: {}: miss: {}", step.name, self.0))
    }

    fn save(&mut self, _name: &str, _run: &Run) -> Result<(bool, String), String> {
        Err(self.0.clone())
    }
}

/// The names of `--bust-cache`: step names separated by commas, or `all`.
pub fn bust_names(text: &str) -> Result<Vec<String>, String> {
    let names: Vec<String> = text.split(',').map(str::trim).filter(|n| !n.is_empty()).map(str::to_string).collect();
    if names.is_empty() || names.len() > MOST_PATTERNS || names.iter().any(|n| n != "all" && !valid_name(n)) {
        return Err(format!("--bust-cache {text:?}: 1 to {MOST_PATTERNS} step names separated by commas, or all"));
    }
    Ok(names)
}

/// The step cache of this machine for a plan: it says which entries are there, and restores none.
pub fn open_cache() -> Box<dyn Cache> {
    open_for_a_job(Err("the step cache was opened for a plan, which restores no files".to_string()))
}

/// The step cache of this machine for a job. `worker` lays the files of an entry and reads the ones to keep.
pub fn open_for_a_job(worker: Result<Worker, String>) -> Box<dyn Cache> {
    match crate::step_adapter::Adapter::open_default(worker) {
        Ok(adapter) => Box::new(adapter),
        Err(why) => Box::new(Closed(why)),
    }
}

/// The restore steps of a plan, in order: the number of the step, its id and what it asks.
pub fn restores_of(plan: &Plan) -> Vec<(usize, Option<&str>, &StepSpec)> {
    plan.steps
        .iter()
        .filter_map(|s| match &s.act {
            Act::Restore { step, id } => Some((s.number, id.as_deref(), step)),
            _ => None,
        })
        .collect()
}

/// Runs the restore steps of the plan in their order. Each one restores into `staging/NAME`, and the files go into `run.root` right
/// after it, so that a later restore reads its deps with the outputs of the restores that ran first in place.
pub fn restore_all(worker: &Result<Worker, String>, plan: &Plan, cache: &mut dyn Cache, run: &Run, staging: &Path) -> Vec<Done> {
    let mut done = Vec::new();
    for (number, id, step) in restores_of(plan) {
        let into = staging.join(&step.name);
        let mut outcome = match fs::create_dir_all(&into) {
            Ok(()) => cache.restore(step, run, &into),
            Err(e) => {
                let reason = format!("{}: {e}", into.display());
                Outcome { hit: false, key: String::new(), scope: run.scope, line: format!("azci step-cache: {}: miss: {reason}", step.name), reason }
            }
        };
        if let Err(why) = into_work(worker, &into, &run.root) {
            let reason = format!("copying the restored files failed: {why}");
            outcome = Outcome { hit: false, key: outcome.key, scope: outcome.scope, line: format!("azci step-cache: {}: miss: {reason}", step.name), reason };
        }
        done.push(Done { number, id: id.map(str::to_string), name: step.name.clone(), outcome });
    }
    done
}

/// The facts a reading of the workflow has about the restore steps that ran: `steps.ID.outputs.hit` (`true` or `false`), `key`,
/// `scope` and `reason`.
pub fn facts_of(done: &[Done]) -> Vec<(String, String)> {
    let mut facts = Vec::new();
    for item in done {
        let Some(id) = &item.id else { continue };
        facts.push((format!("steps.{id}.outputs.hit"), item.outcome.hit.to_string()));
        facts.push((format!("steps.{id}.outputs.key"), item.outcome.key.clone()));
        facts.push((format!("steps.{id}.outputs.scope"), item.outcome.scope.as_str().to_string()));
        facts.push((format!("steps.{id}.outputs.reason"), item.outcome.reason.clone()));
    }
    facts
}

/// The facts of a restore that missed, for every restore step with an id: the plan that follows has every step that a hit would
/// leave out, and so the packages and tools of all of them.
pub fn miss_facts(plan: &Plan, scope: Scope) -> Vec<(String, String)> {
    let done: Vec<Done> = restores_of(plan)
        .into_iter()
        .map(|(number, id, step)| Done {
            number,
            id: id.map(str::to_string),
            name: step.name.clone(),
            outcome: Outcome { hit: false, key: String::new(), scope, reason: String::new(), line: String::new() },
        })
        .collect();
    facts_of(&done)
}

/// What a restore put into its staging folder goes into the work copy. The staging folder is removed.
pub fn into_work(worker: &Result<Worker, String>, staging: &Path, work: &Path) -> Result<(), String> {
    if staging.is_dir() {
        // a link committed into the work copy would send a copied file to the folder it names
        for path in speculate::scan(staging).keys() {
            crate::cache_step::real_folders_below(work, path)?;
        }
        // the move goes through open folders: a link made after the check above is refused there as well
        worker.clone()?.move_into(staging, work, "", crate::step_place::Whose::Azci)?;
        fs::remove_dir_all(staging).map_err(|e| format!("{}: {e}", staging.display()))?;
    }
    Ok(())
}

/// The saves after the last step: for each save step of the plan, when the job passed and the restore of its name was a miss,
/// the outputs are kept. The step of the report says what came of it.
pub fn save_all(plan: &Plan, report: &mut Report, done: &[Done], cache: &mut dyn Cache, run: &Run) {
    let is_whole = report.verdict().keeps_files();
    for planned in &plan.steps {
        let Act::SaveStep { name } = &planned.act else { continue };
        let Some(step) = report.steps.iter_mut().find(|s| s.number == planned.number) else { continue };
        let restore = done.iter().find(|d| &d.name == name);
        let (end, reason) = match restore {
            None => (StepEnd::Provided, format!("save {name}: the restore step of this name is missing in this job")),
            Some(d) if d.outcome.hit => (StepEnd::Provided, format!("save {name}: the entry is there already (the restore hit)")),
            Some(_) if !is_whole => (StepEnd::Provided, format!("save {name}: kept when every step of the job passed")),
            Some(_) => match cache.save(name, run) {
                Ok((_, line)) => (StepEnd::Provided, line),
                Err(why) => (StepEnd::Provided, format!("azci step-cache: {name}: skipped: {why}")),
            },
        };
        (step.end, step.reason) = (end, reason);
    }
}

/// What a restore would say, minus the label that the lines of the cache start with.
fn would_text(line: &str) -> &str {
    line.strip_prefix("azci step-cache: ").unwrap_or(line)
}

/// The lines `--dry` and `azci check` show for the restore steps of the jobs of a workflow: for each one, what a restore would say
/// and the notes of the cache about its declaration.
pub fn lines_for(workflow: &Workflow, root: &Path, cache: &mut dyn Cache, run: &Run) -> Vec<String> {
    let listing = dircache::Listing::new(root);
    let mut lines = Vec::new();
    for job in &workflow.jobs {
        let Ok(plan) = job_run::plan_with(workflow, job, Unknown::Skip, &listing) else { continue };
        for (number, _, step) in restores_of(&plan) {
            let (_, said) = cache.would_restore(step, run);
            lines.push(format!("step cache: job {} step {number}: {}", job.id, would_text(&said)));
            for note in cache.check_notes(step, run) {
                lines.push(format!("step cache: job {} step {number}: {note}", job.id));
            }
        }
    }
    lines
}

/// The sentence for `azci cache step restore` or `save` called inside a step of a job: the two are steps of the plan.
pub fn refusal(args: &[String], var: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let verb = args.first()?;
    if !matches!(verb.as_str(), "restore" | "save") || var(IN_A_STEP).is_none_or(|v| v.is_empty()) {
        return None;
    }
    Some(format!("azci cache step {verb} is a step of the plan: put it on a step of its own in the workflow, where `azci job` reads it"))
}

#[cfg(test)]
#[path = "step_plan_test.rs"]
mod tests;
