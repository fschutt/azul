//! What a workflow uses: its jobs, steps, programs and actions, counted.
//!
//! The counts of "defined" are of the file as it is written: one job for each key, with the
//! steps of its first cell. The counts of "expanded" are of the jobs after the matrices, with
//! the matrix put into the commands.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use serde_json::{json, Value as Json};

use crate::{
    expr::Tri,
    shell::{self, Command, Kind, Shell},
    workflow::{ActionKind, Job, Os, Step, What, Workflow},
};

/// The subcommands of cargo that compile or run Rust code.
pub static COMPILES: [&str; 9] =
    ["build", "check", "test", "clippy", "rustc", "run", "doc", "bench", "miri"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Use {
    /// The commands that start it.
    pub commands: usize,
    /// The steps with one of them.
    pub steps: usize,
    /// The jobs (by key) with such a step.
    pub jobs: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cargo {
    /// Steps with a cargo command.
    pub steps: usize,
    pub commands: usize,
    pub distinct: usize,
    /// Of those that compile or run Rust code (build, check, test, ...).
    pub compiling: usize,
    pub compiling_distinct: usize,
    /// By subcommand.
    pub by_subcommand: BTreeMap<String, usize>,
    /// Commands that stand in two or more jobs.
    pub in_several_jobs: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Inventory {
    pub file: String,
    pub defined_jobs: usize,
    pub expanded_jobs: usize,
    pub with_needs: usize,
    pub with_matrix: usize,
    pub reusable: usize,
    /// Jobs on the longest chain of `needs`, and the last of them.
    pub longest_chain: usize,
    pub longest_chain_end: String,
    pub defined_steps: usize,
    pub expanded_steps: usize,
    pub run_steps: usize,
    pub uses_steps: usize,
    pub empty_steps: usize,
    /// Steps with an `if:`, as defined.
    pub conditional_steps: usize,
    /// What the `if:` of the expanded steps comes to: true, false, unknown.
    pub step_conditions: [usize; 3],
    pub conditional_jobs: usize,
    pub job_conditions: [usize; 3],
    /// The `runs-on` as written, by defined jobs.
    pub runs_on: BTreeMap<String, usize>,
    /// The platform, by expanded jobs.
    pub platforms: BTreeMap<String, usize>,
    pub programs: BTreeMap<String, Use>,
    pub builtins: usize,
    /// Commands whose program is made up when the script runs, with one example each.
    pub dynamic: Vec<String>,
    pub dynamic_count: usize,
    /// By the name without the version.
    pub actions: BTreeMap<String, Use>,
    /// A local action: what it is, and the programs of its steps.
    pub local_actions: BTreeMap<String, (ActionKind, BTreeSet<String>)>,
    /// Programs started by local actions, counted once for each step that uses the action.
    pub programs_via_actions: BTreeMap<String, usize>,
    pub cargo: Cargo,
    pub cargo_expanded: Cargo,
    pub diagnostics: Vec<String>,
}

fn base(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

/// The options of cargo itself that take the next word.
static CARGO_TAKES_VALUE: [&str; 5] = ["-Z", "-C", "--config", "--color", "--manifest-path"];

/// `cargo +nightly -Z x build --release`: the word that is the subcommand.
pub fn cargo_subcommand(command: &Command) -> Option<&str> {
    let mut args = command.args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        if CARGO_TAKES_VALUE.contains(&arg) {
            args.next();
        } else if !arg.starts_with('-') && !arg.starts_with('+') {
            return Some(arg);
        }
    }
    None
}

pub fn is_cargo(command: &Command) -> bool {
    command.kind == Kind::Program && base(&command.program) == "cargo"
}

/// The commands of the run steps of a job.
pub fn job_commands(job: &Job) -> Vec<(usize, Vec<Command>)> {
    let windows = job.platform.os == Os::Windows;
    job.steps
        .iter()
        .enumerate()
        .filter_map(|(index, step)| match &step.what {
            What::Run { script, shell } => {
                Some((index, shell::commands(script, Shell::of(shell.as_deref(), windows))))
            }
            _ => None,
        })
        .collect()
}

fn chain(workflow: &Workflow) -> (usize, String) {
    let defined = workflow.defined();
    let key_of: BTreeMap<&str, &str> =
        workflow.jobs.iter().map(|j| (j.id.as_str(), j.key.as_str())).collect();
    let needs: BTreeMap<&str, BTreeSet<&str>> = defined
        .iter()
        .map(|job| {
            let keys = job.needs.iter().filter_map(|id| key_of.get(id.as_str()).copied());
            (job.key.as_str(), keys.collect())
        })
        .collect();
    let mut depth: BTreeMap<&str, usize> = BTreeMap::new();
    // a job needs only jobs found by keys; a cycle is cut where it closes
    fn walk<'a>(
        key: &'a str,
        needs: &BTreeMap<&'a str, BTreeSet<&'a str>>,
        depth: &mut BTreeMap<&'a str, usize>,
        stack: &mut Vec<&'a str>,
    ) -> usize {
        if let Some(known) = depth.get(key) {
            return *known;
        }
        if stack.contains(&key) || stack.len() > 1_000 {
            return 0;
        }
        stack.push(key);
        let mut deepest = 0;
        for need in needs.get(key).into_iter().flatten() {
            deepest = deepest.max(walk(*need, needs, depth, stack));
        }
        stack.pop();
        depth.insert(key, deepest + 1);
        deepest + 1
    }
    let mut best = (0, String::new());
    for job in &defined {
        let mut stack = Vec::new();
        let found = walk(job.key.as_str(), &needs, &mut depth, &mut stack);
        if found > best.0 {
            best = (found, job.key.clone());
        }
    }
    best
}

fn tally(counts: &mut [usize; 3], condition: Tri) {
    counts[match condition {
        Tri::True => 0,
        Tri::False => 1,
        Tri::Unknown => 2,
    }] += 1;
}

/// `skip_false`: the steps whose `if:` is known to be false do not run, so they do not count.
fn cargo_of(jobs: &[&Job], skip_false: bool) -> Cargo {
    let mut out = Cargo::default();
    // command text -> the jobs (ids) that have it
    let mut seen: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    let mut compiling_texts = BTreeSet::new();
    for job in jobs {
        for (index, commands) in job_commands(job).iter() {
            if skip_false && job.steps[*index].condition == Tri::False {
                continue;
            }
            let found: Vec<&Command> = commands.iter().filter(|c| is_cargo(c)).collect();
            if found.is_empty() {
                continue;
            }
            out.steps += 1;
            for command in found {
                out.commands += 1;
                let sub = cargo_subcommand(command).unwrap_or("").to_string();
                *out.by_subcommand.entry(sub.clone()).or_default() += 1;
                let text = command.text();
                seen.entry(text.clone()).or_default().insert(job.id.as_str());
                if COMPILES.contains(&sub.as_str()) {
                    out.compiling += 1;
                    compiling_texts.insert(text);
                }
            }
        }
    }
    out.distinct = seen.len();
    out.compiling_distinct = compiling_texts.len();
    out.in_several_jobs = seen.values().filter(|jobs| jobs.len() > 1).count();
    out
}

fn step_programs(step: &Step, windows: bool) -> Vec<Command> {
    match &step.what {
        What::Run { script, shell } => {
            shell::commands(script, Shell::of(shell.as_deref(), windows))
        }
        _ => Vec::new(),
    }
}

/// Counts what `workflow` uses.
pub fn take(workflow: &Workflow) -> Inventory {
    let mut out = Inventory {
        file: workflow.file.clone(),
        defined_jobs: workflow.defined_jobs,
        expanded_jobs: workflow.jobs.len(),
        diagnostics: workflow.diagnostics.clone(),
        ..Inventory::default()
    };
    let defined = workflow.defined();
    (out.longest_chain, out.longest_chain_end) = chain(workflow);

    for job in &workflow.jobs {
        *out.platforms.entry(job.platform.short()).or_default() += 1;
        out.expanded_steps += job.steps.len();
        if job.conditional {
            out.conditional_jobs += 1;
            tally(&mut out.job_conditions, job.condition);
        }
        for step in job.steps.iter().filter(|s| s.conditional) {
            tally(&mut out.step_conditions, step.condition);
        }
    }

    for (path, action) in &workflow.actions {
        let mut names = BTreeSet::new();
        for step in &action.steps {
            for command in step_programs(step, false) {
                if command.kind == Kind::Program {
                    names.insert(command.program);
                }
            }
        }
        out.local_actions.insert(path.clone(), (action.kind, names));
    }

    let mut program_jobs: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    let mut action_jobs: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for job in &defined {
        if !job.needs.is_empty() {
            out.with_needs += 1;
        }
        if !job.matrix.is_empty() || workflow.jobs.iter().filter(|j| j.key == job.key).count() > 1
        {
            out.with_matrix += 1;
        }
        if job.reusable.is_some() {
            out.reusable += 1;
        }
        *out.runs_on.entry(job.runs_on.clone()).or_default() += 1;
        out.defined_steps += job.steps.len();
        let windows = job.platform.os == Os::Windows;
        for step in &job.steps {
            if step.conditional {
                out.conditional_steps += 1;
            }
            match &step.what {
                What::Run { .. } => {
                    out.run_steps += 1;
                    let mut in_step = BTreeSet::new();
                    for command in step_programs(step, windows) {
                        match command.kind {
                            Kind::Builtin => out.builtins += 1,
                            Kind::Dynamic => {
                                out.dynamic_count += 1;
                                if out.dynamic.len() < 20 {
                                    out.dynamic.push(format!("{}: {}", job.key, command.text()));
                                }
                            }
                            Kind::Program => {
                                let name = command.program.clone();
                                out.programs.entry(name.clone()).or_default().commands += 1;
                                program_jobs.entry(name.clone()).or_default().insert(&job.key);
                                in_step.insert(name);
                            }
                        }
                    }
                    for name in in_step {
                        out.programs.entry(name).or_default().steps += 1;
                    }
                }
                What::Uses { action, .. } => {
                    out.uses_steps += 1;
                    let entry = out.actions.entry(action.clone()).or_default();
                    entry.steps += 1;
                    action_jobs.entry(action.clone()).or_default().insert(&job.key);
                    if let Some((_, names)) = out.local_actions.get(action) {
                        for name in names {
                            *out.programs_via_actions.entry(name.clone()).or_default() += 1;
                        }
                    }
                }
                What::Nothing => out.empty_steps += 1,
            }
        }
    }
    for (name, jobs) in program_jobs {
        if let Some(entry) = out.programs.get_mut(&name) {
            entry.jobs = jobs.len();
        }
    }
    for (name, jobs) in action_jobs {
        if let Some(entry) = out.actions.get_mut(&name) {
            entry.jobs = jobs.len();
        }
    }
    out.cargo = cargo_of(&defined, false);
    out.cargo_expanded = cargo_of(&workflow.jobs.iter().collect::<Vec<_>>(), true);
    out
}

/// One distinct cargo command and what decides what it compiles besides its words: the
/// toolchain, the environment, the folder and the system it runs on.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct CargoUse {
    /// `cargo test -p azul-layout`, the matrix put in.
    pub text: String,
    pub sub: String,
    /// `+nightly` in the command, else the `toolchain` of the setup step before it.
    pub toolchain: String,
    /// `targets` of that setup step.
    pub targets: String,
    /// The environment of the workflow, the job, the step and the words in front of the command.
    pub env: BTreeMap<String, String>,
    pub dir: String,
    pub os: String,
    /// The ids of the jobs that run it.
    pub jobs: BTreeSet<String>,
    /// The job (as GitHub names it) and the step that hold it.
    pub places: BTreeSet<(String, String)>,
    /// How many steps hold it.
    pub steps: usize,
}

/// The toolchain and targets a setup step names, for the cargo commands behind it.
fn toolchain_of(steps: &[Step]) -> (String, String) {
    let mut found = (String::new(), String::new());
    for step in steps {
        let What::Uses { action, version, with } = &step.what else { continue };
        if !(action.contains("rust-toolchain") || action.contains("setup-rust") || action.contains("rustup")) {
            continue;
        }
        let from_version = (version.len() != 40 || !version.chars().all(|c| c.is_ascii_hexdigit())).then(|| version.clone());
        found = (
            with.get("toolchain").cloned().or(from_version).unwrap_or_default(),
            with.get("targets").or_else(|| with.get("target")).cloned().unwrap_or_default(),
        );
    }
    found
}

/// The distinct cargo commands of a workflow, each with the jobs that run it. Steps whose
/// `if` is known to be false are left out.
pub fn cargo_uses(workflow: &Workflow) -> Vec<CargoUse> {
    let mut seen: BTreeMap<(String, String, String, BTreeMap<String, String>, String, String), CargoUse> = BTreeMap::new();
    for job in &workflow.jobs {
        let windows = job.platform.os == Os::Windows;
        for (index, step) in job.steps.iter().enumerate() {
            let What::Run { script, shell } = &step.what else { continue };
            if step.condition == Tri::False {
                continue;
            }
            let (setup_toolchain, targets) = toolchain_of(&job.steps[..index]);
            for command in shell::commands(script, Shell::of(shell.as_deref(), windows)) {
                if !is_cargo(&command) {
                    continue;
                }
                let sub = cargo_subcommand(&command).unwrap_or("").to_string();
                let plus = command.args.iter().find(|a| a.starts_with('+')).map(|a| a.trim_start_matches('+').to_string());
                let toolchain = plus.unwrap_or_else(|| setup_toolchain.clone());
                let mut env = job.env.clone();
                env.extend(step.env.clone());
                for assignment in &command.env {
                    if let Some((name, value)) = assignment.split_once('=') {
                        env.insert(name.to_string(), value.to_string());
                    }
                }
                let dir = step.working_directory.clone().unwrap_or_default();
                let os = job.platform.short();
                let text = command.text();
                let key = (text.clone(), toolchain.clone(), targets.clone(), env.clone(), dir.clone(), os.clone());
                let entry = seen.entry(key).or_insert_with(|| CargoUse {
                    text,
                    sub,
                    toolchain,
                    targets: targets.clone(),
                    env,
                    dir,
                    os,
                    jobs: BTreeSet::new(),
                    places: BTreeSet::new(),
                    steps: 0,
                });
                entry.jobs.insert(job.id.clone());
                let shown = if job.name.is_empty() { job.id.clone() } else { job.name.clone() };
                entry.places.insert((shown, step.name.clone()));
                entry.steps += 1;
            }
        }
    }
    seen.into_values().collect()
}

fn counts(label: &str, counts: &[usize; 3]) -> String {
    format!(
        "{label}: {} true, {} false, {} unknown",
        counts[0], counts[1], counts[2]
    )
}

fn cargo_line(label: &str, cargo: &Cargo) -> String {
    let mut subs: Vec<(&String, &usize)> = cargo.by_subcommand.iter().collect();
    subs.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let subs: Vec<String> = subs.iter().map(|(n, c)| format!("{n} {c}")).collect();
    format!(
        "{label}: {} steps, {} commands ({} distinct, {} in two or more jobs); compiling: {} \
         commands, {} distinct\n    by subcommand: {}",
        cargo.steps,
        cargo.commands,
        cargo.distinct,
        cargo.in_several_jobs,
        cargo.compiling,
        cargo.compiling_distinct,
        subs.join(", ")
    )
}

impl Inventory {
    /// The text `azci inventory` prints. `limit` is how many programs and actions it lists.
    pub fn text(&self, limit: usize) -> String {
        let mut lines = vec![format!("{}", self.file)];
        lines.push(format!(
            "jobs: {} defined, {} after the matrices; {} with needs, {} with a matrix, {} reusable",
            self.defined_jobs, self.expanded_jobs, self.with_needs, self.with_matrix, self.reusable
        ));
        lines.push(format!(
            "longest chain of needs: {} jobs, ending at {}",
            self.longest_chain, self.longest_chain_end
        ));
        lines.push(format!(
            "steps: {} defined ({} run, {} uses, {} empty), {} after the matrices; {} defined \
             steps have an if",
            self.defined_steps,
            self.run_steps,
            self.uses_steps,
            self.empty_steps,
            self.expanded_steps,
            self.conditional_steps
        ));
        lines.push(counts("  if of the steps after the matrices", &self.step_conditions));
        lines.push(counts(
            &format!("  if of {} jobs after the matrices", self.conditional_jobs),
            &self.job_conditions,
        ));
        let platforms: Vec<String> =
            self.platforms.iter().map(|(p, n)| format!("{p} {n}")).collect();
        lines.push(format!("platforms of the jobs after the matrices: {}", platforms.join(", ")));
        let runs_on: Vec<String> = self.runs_on.iter().map(|(p, n)| format!("{p:?} {n}")).collect();
        lines.push(format!("runs-on as written: {}", runs_on.join(", ")));
        lines.push(cargo_line("cargo as defined", &self.cargo));
        lines.push(cargo_line("cargo after the matrices", &self.cargo_expanded));
        lines.push(format!(
            "programs: {} (shell builtins: {} commands; made up at run time: {} commands)",
            self.programs.len(),
            self.builtins,
            self.dynamic_count
        ));
        let mut programs: Vec<(&String, &Use)> = self.programs.iter().collect();
        programs.sort_by(|a, b| b.1.commands.cmp(&a.1.commands).then(a.0.cmp(b.0)));
        for (name, used) in programs.iter().take(limit) {
            lines.push(format!(
                "  {name:<28} {:>4} commands {:>4} steps {:>3} jobs",
                used.commands, used.steps, used.jobs
            ));
        }
        if programs.len() > limit {
            lines.push(format!("  and {} more (--json lists all)", programs.len() - limit));
        }
        lines.push(format!("actions: {}", self.actions.len()));
        let mut actions: Vec<(&String, &Use)> = self.actions.iter().collect();
        actions.sort_by(|a, b| b.1.steps.cmp(&a.1.steps).then(a.0.cmp(b.0)));
        for (name, used) in actions.iter().take(limit) {
            lines.push(format!("  {name:<44} {:>4} steps {:>3} jobs", used.steps, used.jobs));
        }
        if actions.len() > limit {
            lines.push(format!("  and {} more (--json lists all)", actions.len() - limit));
        }
        for (path, (kind, names)) in &self.local_actions {
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            lines.push(format!("local action {path}: {kind:?}; programs {}", names.join(" ")));
        }
        for line in &self.dynamic {
            lines.push(format!("made up at run time: {line}"));
        }
        for line in &self.diagnostics {
            lines.push(format!("note: {line}"));
        }
        lines.join("\n")
    }

    pub fn json(&self) -> Json {
        let used = |u: &Use| json!({"commands": u.commands, "steps": u.steps, "jobs": u.jobs});
        let cargo = |c: &Cargo| {
            json!({
                "steps": c.steps, "commands": c.commands, "distinct": c.distinct,
                "compiling": c.compiling, "compiling_distinct": c.compiling_distinct,
                "in_several_jobs": c.in_several_jobs, "by_subcommand": c.by_subcommand,
            })
        };
        let programs: BTreeMap<&String, Json> =
            self.programs.iter().map(|(n, u)| (n, used(u))).collect();
        let actions: BTreeMap<&String, Json> =
            self.actions.iter().map(|(n, u)| (n, used(u))).collect();
        json!({
            "file": self.file,
            "jobs": {
                "defined": self.defined_jobs, "expanded": self.expanded_jobs,
                "with_needs": self.with_needs, "with_matrix": self.with_matrix,
                "reusable": self.reusable, "longest_chain": self.longest_chain,
                "longest_chain_end": self.longest_chain_end,
            },
            "steps": {
                "defined": self.defined_steps, "expanded": self.expanded_steps,
                "run": self.run_steps, "uses": self.uses_steps, "empty": self.empty_steps,
                "with_if": self.conditional_steps,
                "if_true_false_unknown": self.step_conditions,
            },
            "job_if": {
                "jobs": self.conditional_jobs,
                "true_false_unknown": self.job_conditions,
            },
            "runs_on": self.runs_on,
            "platforms": self.platforms,
            "cargo": cargo(&self.cargo),
            "cargo_expanded": cargo(&self.cargo_expanded),
            "programs": programs,
            "builtin_commands": self.builtins,
            "made_up_commands": self.dynamic_count,
            "made_up_examples": self.dynamic,
            "actions": actions,
            "local_actions": self.local_actions.iter().map(|(p, (k, n))| {
                (p.clone(), json!({"kind": format!("{k:?}"), "programs": n}))
            }).collect::<BTreeMap<_, _>>(),
            "programs_via_actions": self.programs_via_actions,
            "diagnostics": self.diagnostics,
        })
    }
}

/// `azci inventory <file.yml> [--json] [--all]`
pub fn command(args: &[String]) -> Result<u8, String> {
    let mut file = None;
    let (mut as_json, mut all, mut called, mut cargo) = (false, false, false, false);
    for arg in args {
        match arg.as_str() {
            "--json" => as_json = true,
            "--all" => all = true,
            "--called" => called = true,
            "--cargo" => cargo = true,
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            other if file.is_none() => file = Some(other),
            _ => return Err("one file only".to_string()),
        }
    }
    let file = file.ok_or("which workflow file? azci inventory <file.yml>")?;
    let options = crate::workflow::options_near(Path::new(file));
    let mut workflow = crate::workflow::read_file(Path::new(file), &options)?;
    if called {
        workflow.include_called(&options);
    }
    let line = if cargo {
        let uses = cargo_uses(&workflow);
        let list: Vec<Json> = uses
            .iter()
            .map(|u| {
                json!({
                    "text": u.text, "sub": u.sub, "toolchain": u.toolchain, "targets": u.targets, "env": u.env,
                    "dir": u.dir, "os": u.os, "jobs": u.jobs, "places": u.places, "steps": u.steps,
                })
            })
            .collect();
        serde_json::to_string_pretty(&list).map_err(|e| e.to_string())?
    } else {
        let inventory = take(&workflow);
        if as_json {
            serde_json::to_string_pretty(&inventory.json()).map_err(|e| e.to_string())?
        } else {
            inventory.text(if all { usize::MAX } else { 40 })
        }
    };
    let _ = std::io::Write::write_all(&mut std::io::stdout(), format!("{line}\n").as_bytes());
    Ok(0)
}

#[cfg(test)]
#[path = "inventory_test.rs"]
mod tests;
