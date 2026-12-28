//! `azci advise`: what the workflow files and the manifests of a checkout leave on the table, from rules we know. It is a static
//! pass: no model, no network, no run. Each rule is one small function that names the place it found and the change that
//! answers it. AzCI prints the change and never edits a file.
//!
//! The rules come from experience. None of them says how many seconds a change gains: that is measured with one run before and
//! one run after on the same runner, and the text says so.
//!
//!   azci advise [<workflow.yml>|<folder>]... [--json] [--rules]
//!
//! A folder is searched for `.github/workflows/*.yml` and for the `Cargo.toml` files below it.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use serde_json::json;

use crate::{
    inventory, say,
    shell::Command,
    workflow::{self, Job, Step, What, Workflow},
};

/// A file larger than this is not read.
const LARGEST_FILE: u64 = 4 << 20;
/// More workflow files than this in one call are left out, with a line that says so.
const MOST_WORKFLOWS: usize = 200;
/// The same for manifests.
const MOST_MANIFESTS: usize = 2000;
/// How deep below a folder the manifests are looked for.
const DEEPEST: usize = 8;
/// A finding names this many places, then "and N more".
const MOST_PLACES: usize = 6;

/// The rules, by name, with what each looks for. `azci advise --rules` prints them.
pub static RULES: [(&str, &str); 12] = [
    ("no-timeout", "a job without timeout-minutes: a hung step holds a runner for the 6 hours GitHub allows"),
    ("no-concurrency", "a workflow on push or pull request without a concurrency group: a newer push does not stop the older run"),
    ("deep-checkout", "fetch-depth: 0 in a job that reads no history"),
    ("no-cache", "a job that compiles with cargo and keeps no cache: every run compiles the dependencies again"),
    ("incremental-on", "a job that compiles with CARGO_INCREMENTAL not set to 0: the files of incremental builds are never read by the next run"),
    ("debuginfo-on", "a job that builds or tests without --release and with debug info left on, which nothing in CI reads"),
    ("same-build", "the same cargo build, check or test command in three jobs or more"),
    ("apt-update-repeated", "apt-get update in more than one job"),
    ("unpinned-action", "an action named by a tag or a branch, which its owner can move"),
    ("pipe-to-shell", "a step that pipes curl or wget into a shell"),
    ("text-in-script", "a script that gets the text of an event pasted in, which whoever wrote the title or the branch name can turn into a command"),
    ("cdylib-next-to-rlib", "a library of the workspace that builds a cdylib, dylib or staticlib next to its rlib and that another crate depends on"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub rule: &'static str,
    pub file: String,
    /// The line of the first place, from 1; 0 when the rule has no line.
    pub line: usize,
    pub places: Vec<String>,
    pub says: String,
    pub fix: String,
}

impl Finding {
    fn new(rule: &'static str, file: &str, line: usize, places: Vec<String>, says: String, fix: String) -> Finding {
        Finding { rule, file: file.to_string(), line, places, says, fix }
    }

    fn places_text(&self) -> String {
        if self.places.len() <= MOST_PLACES {
            return self.places.join(", ");
        }
        format!("{} and {} more", self.places[..MOST_PLACES].join(", "), self.places.len() - MOST_PLACES)
    }

    pub fn text(&self) -> String {
        let at = if self.line > 0 { format!("{}:{}", self.file, self.line) } else { self.file.clone() };
        let places = if self.places.is_empty() { String::new() } else { format!(" ({})", self.places_text()) };
        format!("{at}  {}  {}{places}\n    change: {}", self.rule, self.says, self.fix)
    }

    pub fn json(&self) -> serde_json::Value {
        json!({
            "rule": self.rule, "file": self.file, "line": self.line, "places": self.places, "says": self.says, "change": self.fix,
        })
    }
}

fn line_of(text: &str, needle: &str) -> usize {
    text.lines().position(|l| l.contains(needle)).map_or(0, |p| p + 1)
}

/// The line of a job: a line below the top that starts with its key and a colon.
fn job_line(text: &str, key: &str) -> usize {
    let head = format!("{key}:");
    text.lines().position(|l| l.starts_with(' ') && l.trim_start().starts_with(head.as_str())).map_or(0, |p| p + 1)
}

/// The ends of an event's fields that hold a number, a digest or a word that GitHub chose, as in `github.event.number` or `head.sha`: they are safe to paste into a script.
static NOT_FREE_TEXT: [&str; 12] =
    ["number", "id", "sha", "before", "after", "action", "node_id", "created_at", "updated_at", "merged", "draft", "conclusion"];

/// Whether an expression gives text that somebody outside can write: a field of the event, or the name of a pull request's branch.
fn is_free_text(expression: &str) -> bool {
    let plain: String = expression.replace("['", ".").replace("[\"", ".").replace("']", "").replace("\"]", "");
    plain.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '*'))).any(|word| {
        let word = word.to_ascii_lowercase();
        if word == "github.head_ref" {
            return true;
        }
        let Some(field) = word.strip_prefix("github.event.") else { return word == "github.event" };
        !field.rsplit('.').next().is_some_and(|last| NOT_FREE_TEXT.contains(&last))
    })
}

/// The `${{ ... }}` of a line, whole.
fn expressions_in(line: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut rest = line;
    while let Some(from) = rest.find("${{") {
        let Some(to) = rest[from..].find("}}") else { break };
        found.push(&rest[from..from + to + 2]);
        rest = &rest[from + to + 2..];
    }
    found
}

/// The name a value gets in `env:`: the last word of its expression, `TITLE` for `github.event.issue.title`.
fn name_for(expression: &str) -> String {
    let last = expression.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).rfind(|word| !word.is_empty());
    last.map_or_else(|| "TEXT".to_string(), str::to_ascii_uppercase)
}

/// What a step gives to a shell or to node as it stands: `run:`, and the `script:` of an action.
fn script_as_written(step: &Step) -> Option<String> {
    let raw = &step.raw.step;
    match &step.what {
        What::Run { .. } => workflow::get(raw, "run").and_then(workflow::text_of),
        What::Uses { .. } => workflow::get(raw, "with").and_then(|with| workflow::get(with, "script")).and_then(workflow::text_of),
        What::Nothing => None,
    }
}

/// Each `(line of the file, expression)` that pastes free text into a script.
fn pasted_text(text: &str, jobs: &[&Job]) -> BTreeSet<(usize, String)> {
    let mut found = BTreeSet::new();
    for step in jobs.iter().flat_map(|job| &job.steps) {
        let Some(script) = script_as_written(step) else { continue };
        for line in script.lines() {
            for expression in expressions_in(line).into_iter().filter(|e| is_free_text(e)) {
                // the line of the script first: the same expression may stand in an `env:`, where it is right
                let mut at: Vec<usize> = text.lines().enumerate().filter(|(_, l)| l.contains(line.trim())).map(|(n, _)| n + 1).collect();
                if at.is_empty() {
                    at.push(line_of(text, expression));
                }
                found.extend(at.into_iter().map(|n| (n, expression.to_string())));
            }
        }
    }
    found
}

fn compiles(command: &Command) -> Option<&str> {
    if !inventory::is_cargo(command) {
        return None;
    }
    inventory::cargo_subcommand(command).filter(|sub| inventory::COMPILES.contains(sub))
}

/// The cargo commands of a job that compile, as one line each.
fn compile_lines(job: &Job) -> Vec<(String, String)> {
    let mut lines = Vec::new();
    for (_, commands) in inventory::job_commands(job) {
        for command in &commands {
            if let Some(sub) = compiles(command) {
                lines.push((sub.to_string(), command.text()));
            }
        }
    }
    lines
}

/// The value of a variable: the step that sets it first, else the job, else the workflow.
fn env_of<'a>(workflow: &'a Workflow, job: &'a Job, name: &str) -> Option<&'a str> {
    job.steps
        .iter()
        .find_map(|s| s.env.get(name))
        .or_else(|| job.env.get(name))
        .or_else(|| workflow.env.get(name))
        .map(String::as_str)
}

/// A command line of a script sets the variable in front of the command (`CARGO_INCREMENTAL=0 cargo build`).
fn script_sets(job: &Job, name: &str) -> bool {
    let assignment = format!("{name}=");
    job.steps.iter().any(|s| match &s.what {
        What::Run { script, .. } => script.contains(&assignment),
        _ => false,
    })
}

fn is_sha(version: &str) -> bool {
    version.len() == 40 && version.chars().all(|c| c.is_ascii_hexdigit())
}

/// A script line that pipes the answer of curl or wget into a shell.
fn pipes_to_shell(line: &str) -> bool {
    let line = line.trim();
    if line.starts_with('#') || !(line.contains("curl") || line.contains("wget")) {
        return false;
    }
    let mut parts = line.split('|');
    let Some(first) = parts.next() else { return false };
    if !(first.contains("curl") || first.contains("wget")) {
        return false;
    }
    parts.any(|part| {
        let mut words = part.split_whitespace();
        let mut word = words.next();
        if word == Some("sudo") {
            word = words.next();
        }
        matches!(word, Some("sh" | "bash" | "zsh" | "/bin/sh" | "/bin/bash"))
    })
}

fn runs_apt_update(command: &Command) -> bool {
    let program = crate::shell::program_base(&command.program);
    (program == "apt-get" || program == "apt") && command.args.iter().any(|a| a == "update")
}

/// The words of a script that read the history of a repository.
static HISTORY_WORDS: [&str; 9] =
    ["git log", "git describe", "git tag", "git rev-list", "git merge-base", "git blame", "git diff origin", "git shortlog", "--unshallow"];

/// The findings of one workflow, in the order of the rules.
pub fn advise_workflow(text: &str, file: &str, workflow: &Workflow) -> Vec<Finding> {
    let mut found = Vec::new();
    let jobs = workflow.defined();
    let own: Vec<&Job> = jobs.iter().copied().filter(|j| j.reusable.is_none()).collect();

    let slow: Vec<&Job> = own.iter().copied().filter(|j| j.timeout_minutes.is_none()).collect();
    if let Some(first) = slow.first() {
        found.push(Finding::new(
            "no-timeout",
            file,
            job_line(text, &first.key),
            slow.iter().map(|j| j.key.clone()).collect(),
            "have no timeout-minutes".to_string(),
            "add timeout-minutes to the job, about twice its usual run".to_string(),
        ));
    }

    let on_push = workflow.events.iter().any(|e| e == "push" || e == "pull_request" || e == "pull_request_target");
    if on_push && !own.is_empty() && !text.lines().any(|l| l.trim_start().starts_with("concurrency:")) {
        found.push(Finding::new(
            "no-concurrency",
            file,
            0,
            Vec::new(),
            "has no concurrency group, so a newer push runs beside the older run".to_string(),
            "add `concurrency: { group: ${{ github.workflow }}-${{ github.ref }}, cancel-in-progress: true }` at the top of the file"
                .to_string(),
        ));
    }

    let mut deep = Vec::new();
    for job in &own {
        let wants_deep = job.steps.iter().any(|s| match &s.what {
            What::Uses { action, with, .. } => {
                action.starts_with("actions/checkout") && with.get("fetch-depth").is_some_and(|d| d.trim() == "0")
            }
            _ => false,
        });
        let reads_history = job.steps.iter().any(|s| match &s.what {
            What::Run { script, .. } => HISTORY_WORDS.iter().any(|w| script.contains(w)),
            _ => false,
        });
        if wants_deep && !reads_history {
            deep.push(job.key.clone());
        }
    }
    if let Some(first) = deep.first() {
        found.push(Finding::new(
            "deep-checkout",
            file,
            job_line(text, first),
            deep.clone(),
            "check out the whole history and read none of it".to_string(),
            "remove fetch-depth: 0 (a job that needs one tag asks for it by name)".to_string(),
        ));
    }

    let (mut uncached, mut incremental, mut debug) = (Vec::new(), Vec::new(), Vec::new());
    let mut builds: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut updates = Vec::new();
    for job in &own {
        let lines = compile_lines(job);
        if !lines.is_empty() {
            let caches = job.steps.iter().any(|s| match &s.what {
                What::Uses { action, .. } => {
                    let name = action.to_ascii_lowercase();
                    name.contains("cache") || name.contains("sccache")
                }
                What::Run { script, .. } => script.contains("sccache"),
                What::Nothing => false,
            }) || env_of(workflow, job, "RUSTC_WRAPPER").is_some();
            if !caches {
                uncached.push(job.key.clone());
            }
            if env_of(workflow, job, "CARGO_INCREMENTAL") != Some("0") && !script_sets(job, "CARGO_INCREMENTAL") {
                incremental.push(job.key.clone());
            }
            let debug_off = ["CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_TEST_DEBUG"]
                .iter()
                .any(|name| env_of(workflow, job, name) == Some("0") || script_sets(job, name))
                || env_of(workflow, job, "RUSTFLAGS").is_some_and(|f| f.contains("debuginfo=0"));
            let only_release = lines.iter().all(|(_, text)| text.contains("--release") || text.contains("--profile"));
            if !debug_off && !only_release {
                debug.push(job.key.clone());
            }
            for (_, text) in lines {
                builds.entry(text).or_default().insert(job.key.clone());
            }
        }
        let applies = inventory::job_commands(job).iter().any(|(_, commands)| commands.iter().any(runs_apt_update));
        if applies {
            updates.push(job.key.clone());
        }
    }
    let first_line = |keys: &[String]| keys.first().map_or(0, |k| job_line(text, k));
    if !uncached.is_empty() {
        found.push(Finding::new(
            "no-cache",
            file,
            first_line(&uncached),
            uncached.clone(),
            "compile with cargo and keep no cache of the dependencies".to_string(),
            "add Swatinem/rust-cache (or actions/cache for ~/.cargo/registry and target) before the first cargo step".to_string(),
        ));
    }
    if !incremental.is_empty() {
        found.push(Finding::new(
            "incremental-on",
            file,
            first_line(&incremental),
            incremental.clone(),
            "compile with incremental builds on: their files fill the cache and the next run does not use them".to_string(),
            "set CARGO_INCREMENTAL: 0 in the env of the workflow".to_string(),
        ));
    }
    if !debug.is_empty() {
        found.push(Finding::new(
            "debuginfo-on",
            file,
            first_line(&debug),
            debug.clone(),
            "build and test with the debug info of the dev profile, which a CI log never reads".to_string(),
            "set CARGO_PROFILE_DEV_DEBUG: 0 in the env of the workflow".to_string(),
        ));
    }
    let same: Vec<(&String, &BTreeSet<String>)> = builds.iter().filter(|(_, keys)| keys.len() >= 3).collect();
    for (command, keys) in same {
        let keys: Vec<String> = keys.iter().cloned().collect();
        found.push(Finding::new(
            "same-build",
            file,
            first_line(&keys),
            keys.clone(),
            format!("run `{command}` in {} jobs", keys.len()),
            "build once in one job and give the others its result (a cache, or the job that needs it)".to_string(),
        ));
    }
    if updates.len() >= 2 {
        found.push(Finding::new(
            "apt-update-repeated",
            file,
            first_line(&updates),
            updates.clone(),
            "run apt-get update in each of these jobs".to_string(),
            "update once where the packages are installed, or use an image that has them".to_string(),
        ));
    }

    let mut unpinned = BTreeSet::new();
    for job in &jobs {
        for step in &job.steps {
            if let What::Uses { action, version, .. } = &step.what {
                if !action.starts_with("./") && !action.starts_with("docker://") && !version.is_empty() && !is_sha(version) {
                    unpinned.insert(format!("{action}@{version}"));
                }
            }
        }
    }
    if let Some(first) = unpinned.iter().next() {
        found.push(Finding::new(
            "unpinned-action",
            file,
            line_of(text, first),
            unpinned.iter().cloned().collect(),
            format!("{} actions are named by a tag or a branch", unpinned.len()),
            "name each by the 40 digits of its commit and keep the tag in a comment".to_string(),
        ));
    }

    let mut piped = Vec::new();
    let mut piped_line = 0;
    for job in &jobs {
        for step in &job.steps {
            if let What::Run { script, .. } = &step.what {
                if let Some(line) = script.lines().find(|l| pipes_to_shell(l)) {
                    if piped_line == 0 {
                        piped_line = line_of(text, line.trim());
                    }
                    let name = if step.name.is_empty() { job.key.clone() } else { format!("{}: {}", job.key, step.name) };
                    piped.push(name);
                }
            }
        }
    }
    if !piped.is_empty() {
        found.push(Finding::new(
            "pipe-to-shell",
            file,
            piped_line,
            piped,
            "pipe a download into a shell".to_string(),
            "download the file, check its sha256 against a value written in the workflow, then run it".to_string(),
        ));
    }

    let pasted = pasted_text(text, &jobs);
    if let Some((line, expression)) = pasted.first() {
        let name = name_for(expression);
        found.push(Finding::new(
            "text-in-script",
            file,
            *line,
            pasted.iter().map(|(line, expression)| format!("line {line}: {expression}")).collect(),
            "paste text of the event into a script, where it can end the string and start a command".to_string(),
            format!("give it to the step as `env: {{ {name}: \"{expression}\" }}` and write \"${name}\" in the script (process.env.{name} in JavaScript)"),
        ));
    }
    found
}

// ---------------------------------------------------------------------------------------------------------------
// the manifests

/// What `azci advise` takes of one `Cargo.toml`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manifest {
    pub file: String,
    pub package: Option<String>,
    pub crate_types: Vec<String>,
    /// The packages it depends on, by their own names (a `package = "x"` rename is read).
    pub depends: BTreeSet<String>,
}

fn depends_in(table: &toml::Table, out: &mut BTreeSet<String>) {
    for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(deps) = table.get(section).and_then(toml::Value::as_table) {
            for (key, value) in deps {
                let renamed = value.as_table().and_then(|t| t.get("package")).and_then(toml::Value::as_str);
                out.insert(renamed.unwrap_or(key).to_string());
            }
        }
    }
}

pub fn read_manifest(text: &str, file: &str) -> Result<Manifest, String> {
    let table: toml::Table = toml::from_str(text).map_err(|e| format!("{file}: {e}"))?;
    let package = table.get("package").and_then(toml::Value::as_table).and_then(|p| p.get("name")).and_then(toml::Value::as_str);
    let lib = table.get("lib").and_then(toml::Value::as_table);
    let types = lib.and_then(|l| l.get("crate-type").or_else(|| l.get("crate_type"))).and_then(toml::Value::as_array);
    let mut manifest = Manifest { file: file.to_string(), package: package.map(String::from), ..Manifest::default() };
    manifest.crate_types = types.into_iter().flatten().filter_map(toml::Value::as_str).map(String::from).collect();
    depends_in(&table, &mut manifest.depends);
    if let Some(targets) = table.get("target").and_then(toml::Value::as_table) {
        for target in targets.values().filter_map(toml::Value::as_table) {
            depends_in(target, &mut manifest.depends);
        }
    }
    if let Some(workspace) = table.get("workspace").and_then(toml::Value::as_table) {
        depends_in(workspace, &mut manifest.depends);
    }
    Ok(manifest)
}

static LINKED: [&str; 3] = ["cdylib", "dylib", "staticlib"];

/// A library that links a shared or static library next to its rlib, and that another manifest depends on: Cargo builds every
/// type a dependency lists, so the dependents wait for that link.
pub fn advise_manifests(manifests: &[Manifest]) -> Vec<Finding> {
    let mut found = Vec::new();
    for lib in manifests {
        let Some(name) = &lib.package else { continue };
        let has_rlib = lib.crate_types.iter().any(|t| t == "rlib" || t == "lib");
        let linked: Vec<&str> = lib.crate_types.iter().map(String::as_str).filter(|t| LINKED.contains(t)).collect();
        if !has_rlib || linked.is_empty() {
            continue;
        }
        let users: Vec<String> = manifests
            .iter()
            .filter(|m| m.file != lib.file && m.depends.contains(name))
            .map(|m| m.package.clone().unwrap_or_else(|| m.file.clone()))
            .collect();
        if users.is_empty() {
            continue;
        }
        found.push(Finding::new(
            "cdylib-next-to-rlib",
            &lib.file,
            0,
            users,
            format!("{name} builds {} next to its rlib, and a crate that depends on it waits for that link", linked.join(", ")),
            format!(
                "list rlib only in {name} and put the {} in a crate of its own that depends on it; measure it with `cargo build --timings` \
                 on the same runner before and after",
                linked.join(", ")
            ),
        ));
    }
    found
}

// ---------------------------------------------------------------------------------------------------------------
// the command

/// The manifests below a folder, by path: not `target`, not `.git`, not a folder that starts with a dot.
fn manifests_below(root: &Path, left_out: &mut usize) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![(root.to_path_buf(), 0usize)];
    while let Some((folder, depth)) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                if depth < DEEPEST && name != "target" && name != "node_modules" && !name.starts_with('.') {
                    folders.push((path, depth + 1));
                }
            } else if kind.is_file() && name == "Cargo.toml" {
                found.push(path);
            }
        }
    }
    found.sort();
    if found.len() > MOST_MANIFESTS {
        *left_out += found.len() - MOST_MANIFESTS;
        found.truncate(MOST_MANIFESTS);
    }
    found
}

fn read_small(path: &Path) -> Result<String, String> {
    let size = fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?.len();
    if size > LARGEST_FILE {
        return Err(format!("{} is over {} MiB: not read", path.display(), LARGEST_FILE >> 20));
    }
    fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))
}

fn shown(path: &Path, root: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).display().to_string()
}

/// What a call looked at and what it found.
#[derive(Debug, Default)]
pub struct Report {
    pub workflows: usize,
    pub manifests: usize,
    pub findings: Vec<Finding>,
    /// Files that were not read, and why.
    pub notes: Vec<String>,
}

/// Looks at the paths given: a file is a workflow, a folder is searched for both kinds.
pub fn advise_paths(paths: &[PathBuf]) -> Report {
    let mut report = Report::default();
    let mut manifests = Vec::new();
    for path in paths {
        let mut files: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut cargo: Vec<PathBuf> = Vec::new();
        if path.is_dir() {
            let mut found = workflow::find(path);
            if found.len() > MOST_WORKFLOWS {
                report.notes.push(format!("{}: {} workflow files, the first {MOST_WORKFLOWS} are read", path.display(), found.len()));
                found.truncate(MOST_WORKFLOWS);
            }
            files.extend(found.into_iter().map(|f| (f, path.clone())));
            let mut left_out = 0;
            cargo = manifests_below(path, &mut left_out);
            if left_out > 0 {
                report.notes.push(format!("{}: {left_out} manifests over the {MOST_MANIFESTS} that are read were left out", path.display()));
            }
        } else {
            let root = path.parent().map(Path::to_path_buf).unwrap_or_default();
            files.push((path.clone(), root));
        }
        for (file, root) in files {
            let name = shown(&file, &root);
            let text = match read_small(&file) {
                Ok(text) => text,
                Err(why) => {
                    report.notes.push(why);
                    continue;
                }
            };
            match workflow::read(&text, &name, &workflow::options_near(&file)) {
                Ok(parsed) => {
                    report.workflows += 1;
                    report.findings.extend(advise_workflow(&text, &name, &parsed));
                }
                Err(why) => report.notes.push(format!("{name}: not read as a workflow: {why}")),
            }
        }
        for file in cargo {
            let name = shown(&file, path);
            match read_small(&file).and_then(|text| read_manifest(&text, &name)) {
                Ok(manifest) => {
                    report.manifests += 1;
                    manifests.push(manifest);
                }
                Err(why) => report.notes.push(why),
            }
        }
    }
    report.findings.extend(advise_manifests(&manifests));
    report
}

pub fn rules_text() -> String {
    RULES.iter().map(|(name, what)| format!("{name:<22}{what}")).collect::<Vec<_>>().join("\n")
}

impl Report {
    pub fn text(&self) -> String {
        let mut out = format!(
            "advise: {} workflow file{}, {} manifest{}, {} finding{}\n",
            self.workflows,
            if self.workflows == 1 { "" } else { "s" },
            self.manifests,
            if self.manifests == 1 { "" } else { "s" },
            self.findings.len(),
            if self.findings.len() == 1 { "" } else { "s" },
        );
        for note in &self.notes {
            out.push_str(&format!("note: {note}\n"));
        }
        for finding in &self.findings {
            out.push_str(&finding.text());
            out.push('\n');
        }
        if !self.findings.is_empty() {
            out.push_str(
                "These are rules from experience, not measurements. None says how many seconds a change gains: run the job once before \
                 and once after on the same runner. AzCI edits no file.\n",
            );
        }
        out
    }

    pub fn json(&self) -> serde_json::Value {
        json!({
            "workflows": self.workflows,
            "manifests": self.manifests,
            "notes": self.notes,
            "findings": self.findings.iter().map(Finding::json).collect::<Vec<_>>(),
        })
    }
}

const USAGE: &str = "usage: azci advise [<workflow.yml>|<folder>]... [--json] [--rules]";

/// `azci advise`
pub fn command(args: &[String]) -> Result<u8, String> {
    let (mut paths, mut as_json) = (Vec::new(), false);
    for arg in args {
        match arg.as_str() {
            "--json" => as_json = true,
            "--rules" => {
                say(&rules_text());
                return Ok(0);
            }
            "--help" | "-h" => {
                say(USAGE);
                return Ok(0);
            }
            other if other.starts_with("--") => return Err(format!("unknown option {other}\n{USAGE}")),
            other => paths.push(PathBuf::from(other)),
        }
    }
    if paths.is_empty() {
        paths.push(PathBuf::from("."));
    }
    let report = advise_paths(&paths);
    if report.workflows == 0 && report.manifests == 0 {
        return Err(format!("no workflow file and no Cargo.toml in {}", paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")));
    }
    let text = if as_json {
        serde_json::to_string_pretty(&report.json()).map_err(|e| e.to_string())?
    } else {
        report.text().trim_end().to_string()
    };
    say(&text);
    Ok(0)
}

#[cfg(test)]
#[path = "advise_test.rs"]
mod tests;
