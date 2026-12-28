//! A workflow's jobs as scripts: `azci export <file.yml> --dir D --job ID...`.
//!
//! One script for each step that runs a command, and one script for each job that runs them in order, the way a runner of
//! GitHub does: every step in a shell of its own with the `env` of the job and the step, the folder of the step,
//! what an earlier step wrote to `GITHUB_ENV` and `GITHUB_PATH` carried on. A step that uses an action is left out and
//! says so in the job script (the checkout is the folder the job runs in), but a local composite action is opened and its steps
//! are in the script. A step whose `if:` is known to be false is left out; one that is not known is left out too, unless
//! `--unknown run` says to run it. Only the cells of a matrix that run on Linux are exported.
//!
//! Nothing is run, and nothing is written outside `--dir`, which is a folder below the current one.

use std::{
    fs,
    path::{Component, Path},
};

use crate::{
    expr::{self, Tri},
    ready::Scope,
    rust_target,
    shell::quote,
    workflow::{self, Arch, Job, Os, Step, What, Workflow},
};

/// The most steps of one job, and the most bytes of all the files of an export.
const MOST_STEPS: usize = 500;
const MOST_BYTES: usize = 4 << 20;
/// The bytes that the steps of one job take with the local actions opened, each with what is known in it.
pub(crate) const MOST_OPENED: usize = 32 << 20;
/// How deep a composite action may open another.
pub(crate) const DEEPEST_ACTION: usize = 3;

/// What to do with a step whose `if:` is not known (a cache that missed, an output of an earlier step).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    Run,
    Skip,
    /// The step is not run and the job does not count, with the name that is not known.
    Block,
}

/// A file of an export: the name below the folder, and what is in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub name: String,
    pub text: String,
}

/// The name of a job as a file name: letters, digits, `-` and `_`, the rest an underscore.
pub fn file_name(id: &str) -> String {
    let name: String = id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    name.chars().take(80).collect()
}

/// The jobs of `workflow` that are named by `wanted` (the key or the id) and run on Linux.
pub fn chosen<'a>(workflow: &'a Workflow, wanted: &[String]) -> Result<Vec<&'a Job>, String> {
    let mut out = Vec::new();
    for name in wanted {
        let found: Vec<&Job> = workflow
            .jobs
            .iter()
            .filter(|j| (j.key == *name || j.id == *name) && j.platform.os == Os::Linux)
            .collect();
        if found.is_empty() {
            return Err(format!("no job {name} that runs on Linux"));
        }
        out.extend(found);
    }
    Ok(out)
}

/// A step of a job as it runs, with how deep in local actions it is and what `${{ inputs.x }}` is there.
pub(crate) type Flat<'a> = (&'a Step, usize, Scope);

/// The steps of a job as they run: the local composite actions opened, a step with an action that is not local kept (the script
/// says it is left out). Each step has the inputs of the action it is in: the `with` of the step that uses it, else the defaults.
///
/// # Errors
///
/// It has too many steps, or they are too large.
pub(crate) fn flat<'a>(workflow: &'a Workflow, job: &'a Job) -> Result<Vec<Flat<'a>>, String> {
    let (mut out, mut size) = (Vec::new(), 0);
    open_steps(workflow, &job.steps, 0, &mut Scope::of(job), &mut out, &mut size);
    if out.len() > MOST_STEPS {
        return Err(format!("job {} has {} steps, more than {MOST_STEPS}", job.id, out.len()));
    }
    if size > MOST_OPENED {
        return Err(too_large(job));
    }
    Ok(out)
}

pub(crate) fn too_large(job: &Job) -> String {
    format!("job {} is too large: its steps take more than {} MiB with what is filled in", job.id, MOST_OPENED >> 20)
}

fn open_steps<'a>(workflow: &'a Workflow, steps: &'a [Step], depth: usize, scope: &mut Scope, out: &mut Vec<Flat<'a>>, size: &mut usize) {
    for step in steps {
        // over a limit already: the job is refused, and actions in actions make no list of millions first
        if out.len() > MOST_STEPS || *size > MOST_OPENED {
            return;
        }
        *size += step.size() + scope.size();
        out.push((step, depth, scope.clone()));
        if let (What::Uses { action, .. }, Some(id)) = (&step.what, &step.id) {
            // a cache of GitHub is not kept here, so every restore is a miss
            if action == "actions/cache" || action.starts_with("actions/cache/") {
                scope.set_output(id, "cache-hit", "false");
            }
        }
        if let What::Uses { action, with, .. } = &step.what {
            if action.starts_with("./") && depth < DEEPEST_ACTION {
                if let Some(local) = workflow.action(action) {
                    let inputs = scope.bind(local, with);
                    scope.push(inputs);
                    open_steps(workflow, &local.steps, depth + 1, scope, out, size);
                    scope.pop();
                }
            }
        }
    }
}

/// The names of what is left of `${{ }}` in a text, for a line that says it is not resolved.
pub(crate) fn open_parts(text: &str) -> Vec<String> {
    expr::references_in(text)
}

/// The architecture that `RUNNER_ARCH` says for the steps of a job: the one its `runs-on` names, else that of this machine.
pub(crate) fn runner_arch(job: &Job) -> Arch {
    match job.platform.arch {
        Arch::Unknown => crate::plan::this_arch(),
        named => named,
    }
}

/// What every script of a job starts with: the files `GITHUB_ENV` and `GITHUB_PATH` name, the variables of a runner, and the
/// function that carries what a step wrote there on to the next one.
pub(crate) fn prelude(arch: Arch) -> String {
    let mut text = String::new();
    text.push_str("set -u\n");
    text.push_str(
        "if [ -z \"${GITHUB_ENV:-}\" ]; then GITHUB_ENV=\"$PWD/.azci-github-env\"; GITHUB_PATH=\"$PWD/.azci-github-path\"; : > \"$GITHUB_ENV\"; : > \"$GITHUB_PATH\"; export GITHUB_ENV GITHUB_PATH; fi\n",
    );
    // the architecture the steps run on: none is written for one that is not x64 or arm64, so a script that asks for it fails
    let runner_arch = arch.runner_name().map(|name| format!(" RUNNER_ARCH={name}")).unwrap_or_default();
    // the system whose code `cargo check` and `cargo clippy` read when the job names none: that of the runner, as on GitHub
    let check = rust_target::of_linux(arch).map(|target| format!(" {}={target}", rust_target::CHECK_TARGET)).unwrap_or_default();
    text.push_str(&format!("export CI=true GITHUB_ACTIONS=true RUNNER_OS=Linux{runner_arch} RUNNER_TEMP=\"${{RUNNER_TEMP:-${{TMPDIR:-/tmp}}}}\"{check}\n"));
    text.push_str(
        "azci_carry() { local l; if [ -s \"$GITHUB_ENV\" ]; then while IFS= read -r l; do case \"$l\" in *=*) export \"${l%%=*}=${l#*=}\" ;; esac; done < \"$GITHUB_ENV\"; fi; if [ -n \"${GITHUB_PATH:-}\" ] && [ -s \"$GITHUB_PATH\" ]; then while IFS= read -r l; do [ -n \"$l\" ] && PATH=\"$l:$PATH\"; done < \"$GITHUB_PATH\"; export PATH; fi; }\n",
    );
    text
}

/// The files for one job: `<name>.sh` and `<name>.<n>.sh` for each step that runs a command.
#[cfg(test)]
pub fn job_files(workflow: &Workflow, job: &Job, folder: &str, unknown: Unknown) -> Result<Vec<File>, String> {
    job_files_with(workflow, job, folder, unknown).map(|(files, _)| files)
}

/// `job_files`, and a line for each variable or expression that could not be resolved (an input nobody passes, the dispatch, a
/// secret, an output of another job): the variable is not set in the script, and the line says what it was.
pub fn job_files_with(workflow: &Workflow, job: &Job, folder: &str, unknown: Unknown) -> Result<(Vec<File>, Vec<String>), String> {
    let name = file_name(&job.id);
    let steps = flat(workflow, job)?;
    let mut unresolved: Vec<String> = Vec::new();
    let mut say_open = |main: &mut String, place: &str, indent: &str, what: &str, text: &str| {
        main.push_str(&format!("# {indent}unresolved: {what} = {}\n", text.replace('\n', " ")));
        unresolved.push(format!("unresolved: job {}, {place}: {what} = {text}", job.id));
    };
    let mut files = Vec::new();
    let mut main = String::new();
    main.push_str("#!/usr/bin/env bash\n");
    main.push_str(&format!("# job {}: {}\n", job.id, job.name.replace('\n', " ")));
    main.push_str(&prelude(runner_arch(job)));
    for (key, value) in &job.env {
        main.push_str(&format!("export {}={}\n", env_name(key)?, quote(value)));
    }
    let job_scope = Scope::of(job);
    for (key, text) in &job.env_open {
        let filled = job_scope.fill(text);
        if filled.contains("${{") {
            say_open(&mut main, "env of the job", "", key, &filled);
        } else {
            main.push_str(&format!("export {}={}\n", env_name(key)?, quote(&filled)));
        }
    }
    main.push_str(&format!("echo {}\n", quote(&format!("azci-export: job {}", job.id))));
    let mut total = 0;
    for (index, (step, depth, scope)) in steps.iter().enumerate() {
        let label = if step.name.is_empty() { format!("step {}", index + 1) } else { step.name.replace('\n', " ") };
        let indent = "  ".repeat(*depth);
        main.push_str(&format!("# {indent}step {}: {label}\n", index + 1));
        match &step.what {
            What::Uses { action, .. } if !action.starts_with("./") => {
                main.push_str(&format!("# {indent}left out: the action {action} is not run here\n"));
                continue;
            }
            What::Uses { action, .. } => {
                main.push_str(&format!("# {indent}the steps of the local action {action} follow\n"));
                continue;
            }
            What::Nothing => continue,
            What::Run { .. } => {}
        }
        let What::Run { script, shell } = &step.what else { continue };
        match step.condition {
            Tri::False => {
                main.push_str(&format!("# {indent}left out: its `if` is false\n"));
                continue;
            }
            Tri::Unknown if unknown == Unknown::Skip => {
                main.push_str(&format!("# {indent}left out: its `if` is not known (--unknown run runs it)\n"));
                continue;
            }
            _ => {}
        }
        let interpreter = match crate::job_run::interpreter_of(shell.as_deref()) {
            Ok(interpreter) => interpreter,
            Err(other) => {
                main.push_str(&format!("# {indent}left out: the shell {other} is not here\n"));
                continue;
            }
        };
        total += script.len();
        if total > MOST_BYTES {
            return Err(format!("the scripts of job {} are larger than {MOST_BYTES} bytes", job.id));
        }
        let script_name = format!("{name}.{}.sh", index + 1);
        let script = scope.fill(script);
        for reference in open_parts(&script) {
            say_open(&mut main, &format!("step {}", index + 1), &indent, "script", &format!("${{{{ {reference} }}}}"));
        }
        files.push(File { name: script_name.clone(), text: format!("{script}\n") });
        let mut line = String::from("( ");
        for (key, value) in &step.env {
            line.push_str(&format!("export {}={}; ", env_name(key)?, quote(value)));
        }
        for (key, text) in &step.env_open {
            let filled = scope.fill(text);
            if filled.contains("${{") {
                say_open(&mut main, &format!("step {}", index + 1), &indent, key, &filled);
            } else {
                line.push_str(&format!("export {}={}; ", env_name(key)?, quote(&filled)));
            }
        }
        if let Some(directory) = &step.working_directory {
            line.push_str(&format!("cd {} && ", quote(directory)));
        }
        line.push_str(&crate::job_run::started(&interpreter, &quote(&format!("{folder}/{script_name}"))));
        line.push_str(" )");
        if step.continue_on_error {
            line.push_str(" || echo 'azci-export: the step failed and the job goes on'");
        } else {
            line.push_str(" || exit $?");
        }
        main.push_str(&line);
        main.push('\n');
        main.push_str("azci_carry\n");
    }
    files.insert(0, File { name: format!("{name}.sh"), text: main });
    Ok((files, unresolved))
}

/// A variable name that is safe in `export NAME=`.
pub(crate) fn env_name(name: &str) -> Result<&str, String> {
    let ok = !name.is_empty()
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !name.starts_with(|c: char| c.is_ascii_digit());
    if ok {
        Ok(name)
    } else {
        Err(format!("the variable name {name:?} is not one a shell can export"))
    }
}

/// `steps.txt`: one line for each job, `bash <folder>/<job>.sh`.
pub fn steps_file(folder: &str, jobs: &[&Job]) -> File {
    let mut text = String::new();
    for job in jobs {
        text.push_str(&format!("bash {folder}/{}.sh\n", file_name(&job.id)));
    }
    File { name: "steps.txt".to_string(), text }
}

/// A folder below the current one: relative, no `..`, not empty.
pub fn below(folder: &str) -> Result<(), String> {
    let path = Path::new(folder);
    let fine = !folder.is_empty()
        && path.is_relative()
        && path.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if fine {
        Ok(())
    } else {
        Err(format!("--dir {folder}: a folder below the current one, written without .."))
    }
}

const USAGE: &str = "usage: azci export <file.yml> --dir <folder> --job <id> [--job <id>]... [--unknown run|skip]";

/// `azci export <file.yml> --dir D --job ID... [--unknown run|skip]`
pub fn command(args: &[String]) -> Result<u8, String> {
    let (mut file, mut dir, mut jobs, mut unknown) = (None, None, Vec::new(), Unknown::Skip);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--dir" => dir = Some(it.next().ok_or(USAGE)?.clone()),
            "--job" => jobs.push(it.next().ok_or(USAGE)?.clone()),
            "--unknown" => {
                unknown = match it.next().ok_or(USAGE)?.as_str() {
                    "run" => Unknown::Run,
                    "skip" => Unknown::Skip,
                    other => return Err(format!("--unknown {other}: run or skip")),
                }
            }
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            other if file.is_none() => file = Some(other.to_string()),
            _ => return Err("one file only".to_string()),
        }
    }
    let (Some(file), Some(dir)) = (file, dir) else { return Err(USAGE.to_string()) };
    if jobs.is_empty() {
        return Err(USAGE.to_string());
    }
    below(&dir)?;
    let options = workflow::options_near(Path::new(&file));
    let mut workflow = workflow::read_file(Path::new(&file), &options)?;
    workflow.include_called(&options);
    let chosen = chosen(&workflow, &jobs)?;
    fs::create_dir_all(&dir).map_err(|e| format!("{dir}: {e}"))?;
    let mut all = Vec::new();
    for job in &chosen {
        let (files, unresolved) = job_files_with(&workflow, job, &dir, unknown)?;
        all.extend(files);
        for line in unresolved {
            crate::say(&line);
        }
    }
    all.push(steps_file(&dir, &chosen));
    for file in &all {
        let path = Path::new(&dir).join(&file.name);
        fs::write(&path, &file.text).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    crate::say(&format!(
        "{} jobs, {} files in {dir}; the line of each job is in {dir}/steps.txt",
        chosen.len(),
        all.len()
    ));
    Ok(0)
}

#[cfg(test)]
#[path = "export_test.rs"]
mod tests;
