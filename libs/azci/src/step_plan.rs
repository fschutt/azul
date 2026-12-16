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
//! miss. The cache itself (keys, entries, signatures, stores) is behind the trait [`Cache`].

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::{
    dircache,
    export::Unknown,
    job::Store,
    job_run::{self, glob_match, Act, Plan, Report, StepState},
    shell::{self, Shell},
    speculate,
    workflow::Workflow,
};

/// The most patterns of `--deps`, and of `--outputs`.
pub const MOST_PATTERNS: usize = 64;
/// The longest name of a step.
pub const MOST_NAME: usize = 64;
/// The refs whose pushes write entries that every run believes: the default of the setting `AZCI_STEP_PROTECTED`.
pub static DEFAULT_PROTECTED: &str = "refs/heads/main,refs/heads/master,refs/tags/*";
/// The variable that every step of a job has: it marks the place where the two commands are refused.
pub static IN_A_STEP: &str = "AZCI_STEP_RUNNING";

/// Whose entries a run believes, and whose it writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// A push of a protected branch or a tag: it believes and writes the entries of its own scope.
    Push,
    /// A pull request, and every other run: it believes both scopes and writes `pr` entries.
    Pr,
}

impl Scope {
    pub fn word(self) -> &'static str {
        match self {
            Scope::Push => "push",
            Scope::Pr => "pr",
        }
    }
}

/// What `azci cache step restore NAME ...` says about a step.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StepSpec {
    pub name: String,
    /// The files the outputs depend on: paths, globs and `cargo:PACKAGE`.
    pub deps: Vec<String>,
    /// The files and folders the step leaves behind.
    pub outputs: Vec<String>,
    /// A text in the key, changed by hand in the file.
    pub bust: String,
    /// Files that are compared by presence only.
    pub volatile: Vec<String>,
    pub max_mb: Option<u64>,
}

/// One of the two lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    Restore(StepSpec),
    Save(String),
}

fn unquoted(word: &str) -> Result<String, String> {
    let plain = match (word.chars().next(), word.chars().last()) {
        (Some(open @ ('\'' | '"')), Some(close)) if open == close && word.len() >= 2 => &word[1..word.len() - 1],
        _ => word,
    };
    if plain.contains(['$', '`']) {
        return Err(format!("{word}: write plain text here; the planner reads the words of this step as they stand"));
    }
    Ok(plain.to_string())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MOST_NAME && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// A path of the checkout: relative, below the folder of the job.
fn relative(path: &str) -> bool {
    let p = Path::new(path);
    !path.is_empty() && p.is_relative() && p.components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir))
}

enum Takes {
    Name,
    Deps,
    Outputs,
}

fn one_value(words: &[String], at: &mut usize, flag: &str) -> Result<String, String> {
    let value = words.get(*at).filter(|w| !w.starts_with("--")).ok_or_else(|| format!("{flag} takes a value"))?;
    *at += 1;
    Ok(value.clone())
}

fn restore_of(words: &[String]) -> Result<StepSpec, String> {
    let mut spec = StepSpec::default();
    let mut takes = Takes::Name;
    let mut named = false;
    let mut at = 0;
    while at < words.len() {
        let word = &words[at];
        at += 1;
        match word.as_str() {
            "--deps" => takes = Takes::Deps,
            "--outputs" => takes = Takes::Outputs,
            "--bust" => {
                spec.bust = one_value(words, &mut at, "--bust")?;
                takes = Takes::Name;
            }
            "--volatile" => {
                spec.volatile.push(one_value(words, &mut at, "--volatile")?);
                takes = Takes::Name;
            }
            "--max-mb" => {
                let text = one_value(words, &mut at, "--max-mb")?;
                spec.max_mb = Some(text.parse::<u64>().ok().filter(|n| *n > 0).ok_or_else(|| format!("--max-mb {text}: a number of megabytes above 0"))?);
                takes = Takes::Name;
            }
            flag if flag.starts_with("--") => return Err(format!("{flag}: azci cache step restore reads --deps, --outputs, --bust, --volatile and --max-mb")),
            value => match takes {
                Takes::Deps => spec.deps.push(value.to_string()),
                Takes::Outputs => spec.outputs.push(value.to_string()),
                Takes::Name if !named => {
                    spec.name = value.to_string();
                    named = true;
                }
                Takes::Name => return Err(format!("{value}: put it after --deps or --outputs")),
            },
        }
    }
    if !valid_name(&spec.name) {
        return Err(format!("the step name {:?} has 1 to {MOST_NAME} letters, digits, - _ and .", spec.name));
    }
    if spec.deps.is_empty() || spec.outputs.is_empty() {
        return Err(format!("azci cache step restore {}: name what the outputs depend on (--deps GLOB) and what the step leaves (--outputs PATH)", spec.name));
    }
    if spec.deps.len() > MOST_PATTERNS || spec.outputs.len() > MOST_PATTERNS {
        return Err(format!("azci cache step restore {}: at most {MOST_PATTERNS} patterns of --deps and of --outputs are read", spec.name));
    }
    if let Some(path) = spec.outputs.iter().find(|p| !relative(p)) {
        return Err(format!("--outputs {path}: a path below the folder of the job"));
    }
    Ok(spec)
}

/// The step cache line of a script: `None` for a script that is something else, the step or the sentence that says what is wrong
/// with the line.
pub fn read_line(script: &str) -> Option<Result<Line, String>> {
    let commands = shell::commands(script, Shell::Bash);
    let is_step = |c: &shell::Command| c.program == "azci" && c.args.first().is_some_and(|a| a == "cache") && c.args.get(1).is_some_and(|a| a == "step");
    let first = commands.iter().find(|c| is_step(c))?;
    let verb = first.args.get(2)?.as_str();
    if !matches!(verb, "restore" | "save") {
        return None;
    }
    if commands.len() != 1 || !first.wrappers.is_empty() || !first.env.is_empty() {
        return Some(Err(format!("azci cache step {verb} fills a step of its own: the script of the step is that one command")));
    }
    let words: Result<Vec<String>, String> = first.args[3..].iter().map(|a| unquoted(a)).collect();
    let words = match words {
        Ok(words) => words,
        Err(why) => return Some(Err(why)),
    };
    Some(if verb == "restore" {
        restore_of(&words).map(Line::Restore)
    } else {
        match words.as_slice() {
            [name] if valid_name(name) => Ok(Line::Save(name.clone())),
            _ => Err("azci cache step save takes the name of the restore step: azci cache step save NAME".to_string()),
        }
    })
}

/// The scope of a run: `push` for a push of a protected branch or a tag, `pr` for a pull request and for every other run.
pub fn scope_of(event: &str, reference: &str, protected: &str) -> Scope {
    let matches_ref = protected.split(',').map(str::trim).filter(|p| !p.is_empty()).any(|p| glob_match(p, reference));
    if event == "push" && matches_ref {
        Scope::Push
    } else {
        Scope::Pr
    }
}

/// What the cache is told about the run it works for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// The folder the files of the deps are listed in and the outputs are restored to and read from: the work copy of the job
    /// (the checkout itself in a native run).
    pub root: PathBuf,
    pub scope: Scope,
    /// `OWNER/NAME` of the repository, or the address of its origin; empty for a folder with neither.
    pub repo: String,
    /// The steps whose restore is a miss for this run: names, or `all`.
    pub busted: Vec<String>,
}

fn protected_setting() -> String {
    std::env::var("AZCI_STEP_PROTECTED").ok().filter(|p| !p.trim().is_empty()).unwrap_or_else(|| DEFAULT_PROTECTED.to_string())
}

impl Run {
    /// The run of this process: the variables of GitHub that the launcher gave the job (`GITHUB_EVENT_NAME`, `GITHUB_REF`), the
    /// repository of the checkout, and the setting `AZCI_STEP_PROTECTED`.
    pub fn of(root: &Path, busted: Vec<String>) -> Run {
        let mut vars: Vec<(String, String)> = Vec::new();
        crate::github::add(&mut vars, root);
        let var = |name: &str| vars.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()).unwrap_or_default();
        Run { root: root.to_path_buf(), scope: scope_of(&var("GITHUB_EVENT_NAME"), &var("GITHUB_REF"), &protected_setting()), repo: var("GITHUB_REPOSITORY"), busted }
    }

    /// The run that `azci run --dry` and `azci check` look at: the event and the ref are those of the plan; the variables of this process stay out of it.
    pub fn for_event(root: &Path, event: Option<&str>, reference: Option<&str>, busted: Vec<String>) -> Run {
        let mut vars: Vec<(String, String)> = Vec::new();
        crate::github::add(&mut vars, root);
        let repo = vars.iter().find(|(n, _)| n == "GITHUB_REPOSITORY").map(|(_, v)| v.clone()).unwrap_or_default();
        Run { root: root.to_path_buf(), scope: scope_of(event.unwrap_or(""), reference.unwrap_or(""), &protected_setting()), repo, busted }
    }

    pub fn busts(&self, name: &str) -> bool {
        self.busted.iter().any(|b| b == "all" || b == name)
    }
}

/// What a restore came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub hit: bool,
    pub key: String,
    pub scope: Scope,
    /// One line: why it hit or missed.
    pub reason: String,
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
        let (word, tail) = if self.outcome.hit {
            ("hit", format!(" ({})", self.outcome.reason))
        } else {
            ("miss", format!(": {}", self.outcome.reason))
        };
        format!("azci step-cache: {}: {word}{tail}", self.name)
    }
}

/// What the step cache gives the runner. The library `cache_step` implements it over a store; a test implements it with a list.
pub trait Cache {
    /// Restores the outputs of `step` for `run` into the folder `into`, with paths relative to the work copy, and says what came
    /// of it. A miss leaves the folder as it was.
    fn restore(&mut self, step: &StepSpec, run: &Run, into: &Path) -> Outcome;
    /// What a restore would say, from the index of the entries alone: whether it would hit, and one line why.
    fn would_restore(&mut self, step: &StepSpec, run: &Run) -> (bool, String);
    /// Keeps the outputs of the step `name` that the restore of this job prepared. The line says what was kept, or the reason for leaving it out.
    fn save(&mut self, name: &str, run: &Run) -> Result<String, String>;
    /// What `azci check` adds about a step: the outputs that a dep pattern also names, the outputs that look like a key or a
    /// credential file.
    fn check_notes(&mut self, _step: &StepSpec, _run: &Run) -> Vec<String> {
        Vec::new()
    }
}

/// The cache of a machine whose store is closed: every restore is a miss that gives the reason, and a save reports that reason.
pub struct Closed(pub String);

impl Cache for Closed {
    fn restore(&mut self, _step: &StepSpec, run: &Run, _into: &Path) -> Outcome {
        Outcome { hit: false, key: String::new(), scope: run.scope, reason: self.0.clone() }
    }

    fn would_restore(&mut self, _step: &StepSpec, _run: &Run) -> (bool, String) {
        (false, self.0.clone())
    }

    fn save(&mut self, _name: &str, _run: &Run) -> Result<String, String> {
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

/// The step cache of this machine.
pub fn open_cache(_store: Option<&Store>) -> Box<dyn Cache> {
    Box::new(Closed("the store of the step cache is closed in this build".to_string()))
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
pub fn restore_all(plan: &Plan, cache: &mut dyn Cache, run: &Run, staging: &Path) -> Vec<Done> {
    let mut done = Vec::new();
    for (number, id, step) in restores_of(plan) {
        let into = staging.join(&step.name);
        let mut outcome = match fs::create_dir_all(&into) {
            Ok(()) => cache.restore(step, run, &into),
            Err(e) => Outcome { hit: false, key: String::new(), scope: run.scope, reason: format!("{}: {e}", into.display()) },
        };
        if let Err(why) = into_work(&into, &run.root) {
            outcome = Outcome { hit: false, key: outcome.key, scope: outcome.scope, reason: format!("copying the restored files failed: {why}") };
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
        facts.push((format!("steps.{id}.outputs.scope"), item.outcome.scope.word().to_string()));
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
            outcome: Outcome { hit: false, key: String::new(), scope, reason: String::new() },
        })
        .collect();
    facts_of(&done)
}

/// What a restore put into its staging folder goes into the work copy. The staging folder is removed.
pub fn into_work(staging: &Path, work: &Path) -> Result<(), String> {
    if staging.is_dir() {
        speculate::copy_tree(staging, work)?;
        fs::remove_dir_all(staging).map_err(|e| format!("{}: {e}", staging.display()))?;
    }
    Ok(())
}

/// The saves after the last step: for each save step of the plan, when the job passed and the restore of its name was a miss,
/// the outputs are kept. The step of the report says what came of it.
pub fn save_all(plan: &Plan, report: &mut Report, done: &[Done], cache: &mut dyn Cache, run: &Run) {
    let passed = !report.failed() && !report.incomplete();
    for planned in &plan.steps {
        let Act::SaveStep { name } = &planned.act else { continue };
        let Some(step) = report.steps.iter_mut().find(|s| s.number == planned.number) else { continue };
        let restore = done.iter().find(|d| &d.name == name);
        let (state, reason) = match restore {
            None => (StepState::Skipped, format!("save {name}: the restore step of this name is missing in this job")),
            Some(d) if d.outcome.hit => (StepState::Skipped, format!("save {name}: the entry is there already (the restore hit)")),
            Some(_) if !passed => (StepState::Skipped, format!("save {name}: kept when every step of the job passed")),
            Some(_) => match cache.save(name, run) {
                Ok(line) => (StepState::Passed, line),
                Err(why) => (StepState::Skipped, format!("azci step-cache: {name}: skipped: {why}")),
            },
        };
        step.state = state;
        step.reason = reason;
    }
}

/// The line `--dry` and `azci check` show for a restore step: what a restore would say.
pub fn would_line(step: &StepSpec, hit: bool, reason: &str) -> String {
    format!("restore {}: would {}: {reason}", step.name, if hit { "hit" } else { "miss" })
}

/// The restore steps of a plan with the line of each: the number of the step and the line.
pub fn would_lines(plan: &Plan, cache: &mut dyn Cache, run: &Run) -> Vec<(usize, String)> {
    restores_of(plan)
        .into_iter()
        .map(|(number, _, step)| {
            let (hit, reason) = cache.would_restore(step, run);
            (number, would_line(step, hit, &reason))
        })
        .collect()
}

/// The lines `--dry` and `azci check` show for the restore steps of the jobs of a workflow: for each one, what a restore would say
/// and the notes of the cache about its declaration.
pub fn lines_for(workflow: &Workflow, root: &Path, cache: &mut dyn Cache, run: &Run) -> Vec<String> {
    let listing = dircache::Listing::new(root);
    let mut lines = Vec::new();
    for job in &workflow.jobs {
        let Ok(plan) = job_run::plan_with(workflow, job, Unknown::Skip, &listing) else { continue };
        for (number, _, step) in restores_of(&plan) {
            let (hit, reason) = cache.would_restore(step, run);
            lines.push(format!("step cache: job {} step {number}: {}", job.id, would_line(step, hit, &reason)));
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
