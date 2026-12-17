//! A GitHub workflow file as a graph of jobs.
//!
//! The reader expands matrices (one job for each cell), maps `runs-on` to a platform, reads
//! the steps (`run`, `uses`, `env`, `working-directory`, `shell`) and the local composite
//! actions (`./.github/actions/...`). It works out an `if:` only where everything it needs is
//! known: the matrix cell, the platform and the literal `env`. The rest stays `Tri::Unknown`.
//!
//! The limits: a file larger than 4 MiB, YAML nested deeper than 64 levels, more than 1,000
//! jobs, 5,000 after the matrices, 2,000 steps in a job, a matrix of more than 256 cells and
//! local actions nested deeper than 5 are refused or cut, with a line in `diagnostics`. The
//! reader never panics on what it reads.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

use serde_yaml::Value as Yaml;

use crate::{
    event::Event,
    expr::{self, Context, Tri, Value},
};

const LARGEST_FILE: u64 = 4 << 20;
const DEEPEST_YAML: usize = 64;
const MOST_JOBS: usize = 1_000;
const MOST_EXPANDED: usize = 5_000;
const MOST_STEPS: usize = 2_000;
/// GitHub's own limit for the cells of one matrix.
pub const MOST_CELLS: usize = 256;
const DEEPEST_ACTION: usize = 5;
const MOST_ACTIONS: usize = 200;
const MOST_ENV: usize = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Os {
    Linux,
    Mac,
    Windows,
    /// A label that names no system we know, or one made up when the job runs.
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Arch {
    X64,
    Arm64,
    Unknown,
}

impl Arch {
    /// The value of `runner.arch` on GitHub.
    pub fn runner_name(self) -> Option<&'static str> {
        match self {
            Arch::X64 => Some("X64"),
            Arch::Arm64 => Some("ARM64"),
            Arch::Unknown => None,
        }
    }
}

/// What a job runs on, from its `runs-on`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Platform {
    pub os: Os,
    pub arch: Arch,
    /// The labels as written (after the matrix is put in), joined by a comma.
    pub label: String,
}

impl Platform {
    pub fn from_labels(labels: &[String]) -> Platform {
        let mut os = Os::Unknown;
        let mut arch = Arch::Unknown;
        for label in labels {
            let lower = label.to_ascii_lowercase();
            let hosted_arm = lower.ends_with("-arm") || lower.ends_with("-arm64");
            if lower.starts_with("ubuntu") || lower == "linux" {
                os = Os::Linux;
                if lower.starts_with("ubuntu") {
                    arch = if hosted_arm { Arch::Arm64 } else { Arch::X64 };
                }
            } else if lower.starts_with("windows") || lower == "windows" {
                os = Os::Windows;
                if lower.starts_with("windows-") {
                    arch = if hosted_arm { Arch::Arm64 } else { Arch::X64 };
                }
            } else if lower.starts_with("macos") {
                os = Os::Mac;
                // macos-13 and the `-intel` and `-large` ones are Intel, the others Apple silicon
                let number: u32 = lower
                    .trim_start_matches("macos-")
                    .split('-')
                    .next()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(99);
                let intel = number <= 13 || lower.ends_with("-intel") || lower.ends_with("-large");
                arch = if intel { Arch::X64 } else { Arch::Arm64 };
            } else if ["x64", "x86_64", "amd64"].contains(&lower.as_str()) {
                arch = Arch::X64;
            } else if ["arm64", "aarch64", "arm"].contains(&lower.as_str()) {
                arch = Arch::Arm64;
            }
        }
        Platform { os, arch, label: labels.join(",") }
    }

    /// The value of `runner.os` on GitHub.
    pub fn runner_os(&self) -> Option<&'static str> {
        match self.os {
            Os::Linux => Some("Linux"),
            Os::Mac => Some("macOS"),
            Os::Windows => Some("Windows"),
            Os::Unknown => None,
        }
    }

    pub fn runner_arch(&self) -> Option<&'static str> {
        self.arch.runner_name()
    }

    /// `linux/x64`
    pub fn short(&self) -> String {
        let os = match self.os {
            Os::Linux => "linux",
            Os::Mac => "macos",
            Os::Windows => "windows",
            Os::Unknown => "?",
        };
        let arch = match self.arch {
            Arch::X64 => "x64",
            Arch::Arm64 => "arm64",
            Arch::Unknown => "?",
        };
        format!("{os}/{arch}")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    /// A script and the shell named for it, if one is.
    Run { script: String, shell: Option<String> },
    /// `uses: action@version`. A local action has no version.
    Uses { action: String, version: String, with: BTreeMap<String, String> },
    /// A step with neither.
    Nothing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub name: String,
    pub id: Option<String>,
    /// The step has an `if:`.
    pub conditional: bool,
    pub condition: Tri,
    /// The `if:` as the file has it: a later reading, with more known, decides it again.
    pub condition_source: Option<String>,
    pub what: What,
    pub env: BTreeMap<String, String>,
    /// The `env` whose value needs the run (or the inputs of a composite action): as written, with what is known filled in.
    pub env_open: BTreeMap<String, String>,
    pub working_directory: Option<String>,
    pub continue_on_error: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    /// The name in the file.
    pub key: String,
    /// Unique: the key, and the values of the matrix cell in brackets.
    pub id: String,
    /// What the file calls it, if it does, with the matrix put in.
    pub name: String,
    /// The ids of the jobs it waits for. A job with a matrix is every one of its cells.
    pub needs: Vec<String>,
    /// The `runs-on` as written.
    pub runs_on: String,
    pub platform: Platform,
    /// The job has an `if:`.
    pub conditional: bool,
    pub condition: Tri,
    /// The `if:` names a status function (`always()`, `failure()`, `cancelled()`): the job is not skipped because a job it
    /// needs was.
    pub status_check: bool,
    /// The cell, as `name` and its value as text.
    pub matrix: Vec<(String, String)>,
    pub timeout_minutes: Option<u32>,
    /// `strategy.max-parallel`: how many cells of the job run at the same time.
    pub max_parallel: Option<u32>,
    pub steps: Vec<Step>,
    /// `uses: ./.github/workflows/x.yml` instead of steps.
    pub reusable: Option<String>,
    pub container: bool,
    pub services: bool,
    pub env: BTreeMap<String, String>,
    /// The `env` of the job and of the workflow whose value needs the run, as written.
    pub env_open: BTreeMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    Composite,
    JavaScript,
    Docker,
    /// There is no such action in the checkout, or it could not be read.
    Missing,
}

/// An action of the repository itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalAction {
    pub kind: ActionKind,
    pub steps: Vec<Step>,
    /// The `inputs` of the action with their defaults: `None` for an input without one.
    pub inputs: BTreeMap<String, Option<String>>,
}

#[derive(Clone, Debug, Default)]
pub struct Workflow {
    pub file: String,
    pub events: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// One for each cell of each matrix.
    pub jobs: Vec<Job>,
    /// The jobs in the file, before the matrices.
    pub defined_jobs: usize,
    /// Local actions by the path in `uses`.
    pub actions: BTreeMap<String, LocalAction>,
    pub diagnostics: Vec<String>,
    /// What the file was read for: the event and, for a dispatch, every input with the value it has (given, or the default
    /// of the file). Empty when the reader was told nothing about the run.
    pub facts: Context,
}

/// What the reader is given besides the text.
#[derive(Default)]
pub struct Options {
    /// The checkout, where `./.github/actions` is.
    pub root: Option<PathBuf>,
    /// What is known about the run: `github.event_name` and the like, by name.
    pub facts: Context,
}

/// The options for a file of a checkout: the root is the folder above `.github`, if there is
/// one. A file elsewhere has no root, and its local actions are reported as missing.
pub fn options_near(file: &Path) -> Options {
    let start = fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let root = start
        .ancestors()
        .skip(1)
        .find(|folder| folder.join(".github").is_dir())
        .map(Path::to_path_buf);
    Options { root, facts: Context::new() }
}

/// [`options_near`], told which run the file is read for. Without an event the reader knows nothing about the run.
pub fn options_with(file: &Path, event: Option<&Event>) -> Options {
    let mut options = options_near(file);
    if let Some(event) = event {
        options.facts = event.facts();
    }
    options
}

fn get<'a>(yaml: &'a Yaml, name: &str) -> Option<&'a Yaml> {
    yaml.as_mapping()?.get(name)
}

fn text_of(yaml: &Yaml) -> Option<String> {
    match yaml {
        Yaml::String(s) => Some(s.clone()),
        Yaml::Bool(b) => Some(b.to_string()),
        Yaml::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn texts(yaml: Option<&Yaml>) -> Vec<String> {
    match yaml {
        Some(Yaml::Sequence(items)) => items.iter().filter_map(text_of).collect(),
        Some(other) => text_of(other).into_iter().collect(),
        None => Vec::new(),
    }
}

fn depth_within(yaml: &Yaml, left: usize) -> bool {
    match yaml {
        Yaml::Sequence(items) => left > 0 && items.iter().all(|i| depth_within(i, left - 1)),
        Yaml::Mapping(map) => left > 0 && map.values().all(|v| depth_within(v, left - 1)),
        Yaml::Tagged(_) => false,
        _ => true,
    }
}

/// A cell of a matrix, in the order of the keys.
type Cell = Vec<(String, Yaml)>;

struct Matrix {
    cells: Vec<Cell>,
    /// The matrix is made up when the workflow runs (`fromJSON`).
    dynamic: bool,
    /// The axes that are made up when the workflow runs: the cells are those of the other axes.
    partial: Vec<String>,
    error: Option<String>,
}

fn is_subset(whole: &Yaml, part: &Yaml) -> bool {
    match (whole, part) {
        (Yaml::Mapping(w), Yaml::Mapping(p)) => p
            .iter()
            .all(|(k, v)| w.get(k).is_some_and(|inner| is_subset(inner, v))),
        _ => whole == part,
    }
}

fn pairs(yaml: &Yaml) -> Cell {
    yaml.as_mapping()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.as_str()?.to_string(), v.clone())))
        .collect()
}

fn expand_matrix(matrix: &Yaml) -> Matrix {
    let mut out = Matrix { cells: Vec::new(), dynamic: false, partial: Vec::new(), error: None };
    let Some(map) = matrix.as_mapping() else {
        out.dynamic = true;
        return out;
    };
    let mut axes: Vec<(String, Vec<Yaml>)> = Vec::new();
    let (mut include, mut exclude) = (Vec::new(), Vec::new());
    for (key, value) in map {
        let Some(key) = key.as_str() else { continue };
        match key {
            "include" | "exclude" => match value {
                Yaml::Sequence(items) => {
                    let list = if key == "include" { &mut include } else { &mut exclude };
                    list.extend(items.iter().cloned());
                }
                _ => out.dynamic = true,
            },
            _ => match value {
                Yaml::Sequence(items) => axes.push((key.to_string(), items.clone())),
                Yaml::String(s) if s.contains("${{") => out.partial.push(key.to_string()),
                other => axes.push((key.to_string(), vec![other.clone()])),
            },
        }
    }
    if !out.partial.is_empty() && axes.is_empty() {
        out.dynamic = true;
    }
    if out.dynamic {
        return out;
    }
    let size = axes
        .iter()
        .fold(1usize, |size, (_, values)| size.saturating_mul(values.len()));
    if !axes.is_empty() && size > MOST_CELLS {
        out.error = Some(format!(
            "the matrix has {size} cells before include, GitHub allows {MOST_CELLS}"
        ));
        return out;
    }
    let mut combos: Vec<Cell> = Vec::new();
    if !axes.is_empty() && axes.iter().all(|(_, values)| !values.is_empty()) {
        combos.push(Vec::new());
        for (key, values) in &axes {
            let mut next = Vec::with_capacity(combos.len() * values.len());
            for combo in &combos {
                for value in values {
                    let mut cell = combo.clone();
                    cell.push((key.clone(), value.clone()));
                    next.push(cell);
                }
            }
            combos = next;
        }
    }
    combos.retain(|combo| {
        !exclude.iter().any(|item| {
            let rule = pairs(item);
            !rule.is_empty()
                && rule.iter().all(|(k, v)| {
                    combo.iter().any(|(ck, cv)| ck == k && is_subset(cv, v))
                })
        })
    });
    // an entry of `include` goes into the cells of the axes, never into another entry
    let original = combos.len();
    for item in &include {
        let added = pairs(item);
        let mut matched = false;
        for combo in combos.iter_mut().take(original) {
            // it must not change a value the matrix already has
            let fits = axes.iter().all(|(key, _)| {
                match (added.iter().find(|(k, _)| k == key), combo.iter().find(|(k, _)| k == key)) {
                    (Some((_, a)), Some((_, b))) => a == b,
                    _ => true,
                }
            });
            if !fits {
                continue;
            }
            matched = true;
            for (key, value) in &added {
                if axes.iter().any(|(axis, _)| axis == key) {
                    continue;
                }
                match combo.iter_mut().find(|(k, _)| k == key) {
                    Some(slot) => slot.1 = value.clone(),
                    None => combo.push((key.clone(), value.clone())),
                }
            }
        }
        if !matched {
            combos.push(added);
        }
    }
    if combos.len() > MOST_CELLS {
        out.error = Some(format!(
            "the matrix has {} cells, GitHub allows {MOST_CELLS}",
            combos.len()
        ));
        return out;
    }
    out.cells = combos;
    out
}

fn scalar_text(yaml: &Yaml) -> Option<String> {
    text_of(yaml)
}

/// `defaults.run` of a workflow or a job.
#[derive(Clone, Default)]
struct Defaults {
    shell: Option<String>,
    directory: Option<String>,
}

fn defaults_of(yaml: Option<&Yaml>, outer: &Defaults) -> Defaults {
    let run = yaml.and_then(|d| get(d, "run"));
    Defaults {
        shell: run.and_then(|r| get(r, "shell")).and_then(text_of).or_else(|| outer.shell.clone()),
        directory: run
            .and_then(|r| get(r, "working-directory"))
            .and_then(text_of)
            .or_else(|| outer.directory.clone()),
    }
}

/// The `env` of a workflow, job or step, as text. A value that needs the run stays out.
fn env_of(yaml: Option<&Yaml>, context: &Context) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for (key, value) in yaml.and_then(Yaml::as_mapping).into_iter().flatten().take(MOST_ENV) {
        let (Some(key), Some(text)) = (key.as_str(), scalar_text(value)) else { continue };
        let known = if text.contains("${{") {
            expr::interpolate(&text, context).text()
        } else {
            Some(text)
        };
        if let Some(known) = known {
            env.insert(key.to_string(), known);
        }
    }
    env
}

/// The `env` of a workflow, job or step that `env_of` leaves out: its value needs the run. The text is as written, with
/// the parts that are known filled in.
fn env_open_of(yaml: Option<&Yaml>, context: &Context) -> BTreeMap<String, String> {
    let mut open = BTreeMap::new();
    for (key, value) in yaml.and_then(Yaml::as_mapping).into_iter().flatten().take(MOST_ENV) {
        let (Some(key), Some(text)) = (key.as_str(), scalar_text(value)) else { continue };
        if text.contains("${{") && expr::interpolate(&text, context).text().is_none() {
            open.insert(key.to_string(), expr::fill(&text, context));
        }
    }
    open
}

/// Puts the literal values of `env` in the context. A name whose value is made up when the
/// job runs is unknown, not null.
fn put_env(context: &mut Context, yaml: Option<&Yaml>, known: &BTreeMap<String, String>) {
    for (key, _) in yaml.and_then(Yaml::as_mapping).into_iter().flatten().take(MOST_ENV) {
        let Some(key) = key.as_str() else { continue };
        let value = match known.get(key) {
            Some(text) => Value::Text(text.clone()),
            None => Value::unknown(),
        };
        context.set(&format!("env.{key}"), value);
    }
}

struct Reader<'a> {
    options: &'a Options,
    diagnostics: Vec<String>,
    actions: BTreeMap<String, LocalAction>,
}

impl Reader<'_> {
    fn note(&mut self, line: String) {
        if self.diagnostics.len() < 200 {
            self.diagnostics.push(line);
        }
    }

    fn steps(
        &mut self,
        yaml: Option<&Yaml>,
        context: &Context,
        defaults: &Defaults,
        depth: usize,
    ) -> Vec<Step> {
        let Some(list) = yaml.and_then(Yaml::as_sequence) else {
            return Vec::new();
        };
        if list.len() > MOST_STEPS {
            self.note(format!("{} steps in one job, only the first {MOST_STEPS} are read", list.len()));
        }
        let mut steps = Vec::new();
        for step in list.iter().take(MOST_STEPS) {
            steps.push(self.step(step, context, defaults, depth));
        }
        steps
    }

    fn step(&mut self, step: &Yaml, context: &Context, defaults: &Defaults, depth: usize) -> Step {
        // the `env` of the step is not there for its own `if:`
        let condition = match get(step, "if") {
            Some(source) => match scalar_text(source) {
                Some(text) => expr::condition(&text, context),
                None => Tri::Unknown,
            },
            None => Tri::True,
        };
        let own_env = get(step, "env");
        let mut context = context.clone();
        let env = env_of(own_env, &context);
        let env_open = env_open_of(own_env, &context);
        put_env(&mut context, own_env, &env);
        let what = if let Some(script) = get(step, "run").and_then(text_of) {
            let shell = get(step, "shell").and_then(text_of).or_else(|| defaults.shell.clone());
            let script = expr::fill(&script, &context);
            What::Run { script, shell }
        } else if let Some(uses) = get(step, "uses").and_then(text_of) {
            let (action, version) = match uses.split_once('@') {
                Some((action, version)) => (action.to_string(), version.to_string()),
                None => (uses.clone(), String::new()),
            };
            if action.starts_with("./") {
                self.load_action(&action, depth);
            }
            let mut with = BTreeMap::new();
            for (key, value) in get(step, "with")
                .and_then(Yaml::as_mapping)
                .into_iter()
                .flatten()
                .take(MOST_ENV)
            {
                if let (Some(key), Some(text)) = (key.as_str(), scalar_text(value)) {
                    with.insert(key.to_string(), expr::fill(&text, &context));
                }
            }
            What::Uses { action, version, with }
        } else {
            What::Nothing
        };
        Step {
            name: get(step, "name")
                .and_then(text_of)
                .map(|name| expr::fill(&name, &context))
                .unwrap_or_default(),
            id: get(step, "id").and_then(text_of),
            conditional: get(step, "if").is_some(),
            condition,
            condition_source: get(step, "if").and_then(scalar_text),
            what,
            env,
            env_open,
            working_directory: get(step, "working-directory")
                .and_then(text_of)
                .or_else(|| defaults.directory.clone())
                .map(|directory| expr::fill(&directory, &context)),
            continue_on_error: get(step, "continue-on-error").and_then(Yaml::as_bool) == Some(true),
        }
    }

    /// Reads the action of the repository at `path` (as it stands in `uses`), once.
    fn load_action(&mut self, path: &str, depth: usize) {
        if self.actions.contains_key(path) {
            return;
        }
        let missing = LocalAction { kind: ActionKind::Missing, steps: Vec::new(), inputs: BTreeMap::new() };
        // in the map first: an action that uses itself ends there
        self.actions.insert(path.to_string(), missing.clone());
        if self.actions.len() > MOST_ACTIONS || depth >= DEEPEST_ACTION {
            self.note(format!("{path}: local actions are nested too deep, or too many"));
            return;
        }
        let Some(root) = self.options.root.clone() else { return };
        let relative = Path::new(path.trim_start_matches("./"));
        let outside = relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)));
        if outside {
            self.note(format!("{path}: a local action must be a folder inside the checkout"));
            return;
        }
        let mut found = None;
        for name in ["action.yml", "action.yaml"] {
            let file = root.join(relative).join(name);
            let size = fs::metadata(&file).map(|m| m.len()).unwrap_or(u64::MAX);
            if size <= LARGEST_FILE {
                if let Ok(text) = fs::read_to_string(&file) {
                    found = Some(text);
                    break;
                }
            }
        }
        let Some(text) = found else { return };
        let yaml = match crate::yaml_read::read(&text) {
            Ok(yaml) => yaml,
            Err(why) => {
                self.note(format!("{path}: action.yml is refused: {why}"));
                return;
            }
        };
        if !depth_within(&yaml, DEEPEST_YAML) {
            self.note(format!("{path}: action.yml is nested too deep"));
            return;
        }
        let using = get(&yaml, "runs")
            .and_then(|r| get(r, "using"))
            .and_then(text_of)
            .unwrap_or_default();
        let action = if using == "composite" {
            let steps = get(&yaml, "runs").and_then(|r| get(r, "steps"));
            let steps = self.steps(steps, &Context::new(), &Defaults::default(), depth + 1);
            LocalAction { kind: ActionKind::Composite, steps, inputs: inputs_of(&yaml) }
        } else if using.starts_with("node") {
            LocalAction { kind: ActionKind::JavaScript, steps: Vec::new(), inputs: inputs_of(&yaml) }
        } else if using == "docker" {
            LocalAction { kind: ActionKind::Docker, steps: Vec::new(), inputs: inputs_of(&yaml) }
        } else {
            missing
        };
        self.actions.insert(path.to_string(), action);
    }
}

/// The `inputs` of an `action.yml` with their defaults.
fn inputs_of(yaml: &Yaml) -> BTreeMap<String, Option<String>> {
    let mut inputs = BTreeMap::new();
    for (key, value) in get(yaml, "inputs").and_then(Yaml::as_mapping).into_iter().flatten().take(MOST_ENV) {
        let Some(key) = key.as_str() else { continue };
        let default = get(value, "default").and_then(scalar_text);
        inputs.insert(key.to_string(), default);
    }
    inputs
}

/// What `${{ inputs.NAME }}` is in the steps of a local action: the `with` of the step that uses it, else the default of the
/// input. An input that has neither is not in the answer.
pub fn bind_inputs(action: &LocalAction, with: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut bound = BTreeMap::new();
    for (name, default) in &action.inputs {
        if let Some(value) = with.get(name).or(default.as_ref()) {
            bound.insert(name.clone(), value.clone());
        }
    }
    bound
}

fn labels_of(runs_on: Option<&Yaml>, context: &Context) -> Vec<String> {
    let raw: Vec<String> = match runs_on {
        Some(Yaml::Mapping(_)) => texts(runs_on.and_then(|r| get(r, "labels"))),
        other => texts(other),
    };
    raw.iter()
        .map(|label| match expr::interpolate(label, context).text() {
            Some(text) => text,
            None => label.clone(),
        })
        .collect()
}

fn runs_on_text(runs_on: Option<&Yaml>) -> String {
    match runs_on {
        Some(Yaml::Mapping(_)) => texts(runs_on.and_then(|r| get(r, "labels"))).join(","),
        other => texts(other).join(","),
    }
}

fn cell_name(cell: &Cell) -> String {
    let values: Vec<String> = cell.iter().filter_map(|(_, v)| scalar_text(v)).collect();
    values.join(", ")
}

/// The events a file lists under `on:`.
fn events_of(yaml: &Yaml) -> Vec<String> {
    match get(yaml, "on") {
        Some(Yaml::Mapping(events)) => events.keys().filter_map(|k| k.as_str().map(String::from)).collect(),
        other => texts(other),
    }
}

/// One input of `on.workflow_dispatch.inputs`.
struct DispatchInput {
    name: String,
    /// `string` when the file says nothing; also `boolean`, `choice`, `number` and `environment`.
    kind: String,
    options: Vec<String>,
    default: Option<String>,
    required: bool,
}

/// The inputs a dispatch of the file takes. `None`: `workflow_dispatch` does not start the file.
fn dispatch_inputs(yaml: &Yaml) -> Option<Vec<DispatchInput>> {
    let dispatch = match get(yaml, "on")? {
        Yaml::Mapping(events) => events.get("workflow_dispatch")?,
        Yaml::Sequence(events) => {
            return events.iter().any(|e| e.as_str() == Some("workflow_dispatch")).then(Vec::new);
        }
        Yaml::String(event) => return (event == "workflow_dispatch").then(Vec::new),
        _ => return None,
    };
    let mut out = Vec::new();
    let declared = get(dispatch, "inputs").and_then(Yaml::as_mapping);
    for (key, value) in declared.into_iter().flatten().take(crate::event::MOST_INPUTS) {
        let Some(name) = key.as_str() else { continue };
        out.push(DispatchInput {
            name: name.to_string(),
            kind: get(value, "type").and_then(text_of).unwrap_or_else(|| "string".to_string()),
            options: texts(get(value, "options")),
            default: get(value, "default").and_then(text_of),
            required: get(value, "required").and_then(Yaml::as_bool).unwrap_or(false),
        });
    }
    Some(out)
}

/// A dispatch of the file: the inputs it was given are checked against the file, and the others take the default of the
/// file, as on GitHub (an empty text, or false for a boolean, when the file has none). `github.event.inputs.<name>` is
/// always a text; `inputs.<name>` has the type of the input.
fn complete_dispatch(inputs: &[DispatchInput], facts: &mut Context, file: &str, notes: &mut Vec<String>) -> Result<(), String> {
    let given: BTreeMap<String, String> =
        facts.under("github.event.inputs").into_iter().filter_map(|(name, value)| Some((name, value.text()?))).collect();
    let has = |name: &str| inputs.iter().any(|input| input.name.eq_ignore_ascii_case(name));
    if let Some(unknown) = given.keys().find(|name| !has(name.as_str())) {
        let list: Vec<&str> = inputs.iter().map(|input| input.name.as_str()).collect();
        let what = if list.is_empty() { "it has no inputs".to_string() } else { format!("it has {}", list.join(", ")) };
        return Err(format!("{file}: --input {unknown}: the workflow has no such input ({what})"));
    }
    for input in inputs {
        let lower = input.name.to_ascii_lowercase();
        let was_given = given.contains_key(&lower);
        let value = match (given.get(&lower), &input.default) {
            (Some(value), _) => value.clone(),
            (None, Some(default)) => default.clone(),
            (None, None) => {
                if input.required {
                    notes.push(format!(
                        "the input {0} has no default and was not given (--input {0}=...): it counts as empty",
                        input.name
                    ));
                }
                if input.kind == "boolean" { "false".to_string() } else { String::new() }
            }
        };
        if was_given {
            if input.kind == "boolean" && value != "true" && value != "false" {
                return Err(format!("{file}: --input {}={value}: a boolean is true or false", input.name));
            }
            if input.kind == "choice" && !input.options.is_empty() && !input.options.contains(&value) {
                return Err(format!("{file}: --input {}={value}: one of {}", input.name, input.options.join(", ")));
            }
            if input.kind == "number" && value.parse::<f64>().is_err() {
                return Err(format!("{file}: --input {}={value}: a number", input.name));
            }
        }
        facts.set(&format!("github.event.inputs.{lower}"), Value::Text(value.clone()));
        let typed = match input.kind.as_str() {
            "boolean" => Value::Bool(value == "true"),
            "number" => value.parse::<f64>().map_or_else(|_| Value::Text(value.clone()), Value::Number),
            _ => Value::Text(value),
        };
        facts.set(&format!("inputs.{lower}"), typed);
    }
    Ok(())
}

/// Whether an `if:` names a status function: `always()`, `failure()` or `cancelled()`.
fn names_status(source: &str) -> bool {
    let squeezed: String = source.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
    ["always()", "failure()", "cancelled()"].iter().any(|function| squeezed.contains(*function))
}

/// Reads a workflow from its text. `file` is only a name for messages.
pub fn read(text: &str, file: &str, options: &Options) -> Result<Workflow, String> {
    read_inner(text, file, options, true)
}

/// `top`: the file is the one the run starts. A file that a job calls is read for the same run, but its `inputs.*` are what
/// the calling job gives, not what the dispatch was given.
fn read_inner(text: &str, file: &str, options: &Options, top: bool) -> Result<Workflow, String> {
    if text.len() as u64 > LARGEST_FILE {
        return Err(format!("{file}: larger than {} MiB", LARGEST_FILE >> 20));
    }
    let yaml: Yaml = crate::yaml_read::read(text).map_err(|e| format!("{file}: {e}"))?;
    if !depth_within(&yaml, DEEPEST_YAML) {
        return Err(format!("{file}: nested deeper than {DEEPEST_YAML} levels"));
    }
    let jobs = get(&yaml, "jobs")
        .and_then(Yaml::as_mapping)
        .ok_or_else(|| format!("{file}: no jobs"))?;
    if jobs.len() > MOST_JOBS {
        return Err(format!("{file}: {} jobs, more than {MOST_JOBS}", jobs.len()));
    }
    let mut reader = Reader { options, diagnostics: Vec::new(), actions: BTreeMap::new() };
    let mut run_facts = options.facts.clone();
    if top {
        if let Value::Text(event) = run_facts.get("github.event_name") {
            match dispatch_inputs(&yaml) {
                Some(inputs) if event == "workflow_dispatch" => {
                    let mut notes = Vec::new();
                    complete_dispatch(&inputs, &mut run_facts, file, &mut notes)?;
                    for note in notes {
                        reader.note(note);
                    }
                }
                _ if events_of(&yaml).contains(&event) => {}
                _ => reader.note(format!("{event} does not start this file (on: {})", events_of(&yaml).join(", "))),
            }
        }
    }
    let mut base = run_facts.clone();
    let workflow_env_yaml = get(&yaml, "env");
    let workflow_env = env_of(workflow_env_yaml, &base);
    let workflow_env_open = env_open_of(workflow_env_yaml, &base);
    put_env(&mut base, workflow_env_yaml, &workflow_env);
    let workflow_defaults = defaults_of(get(&yaml, "defaults"), &Defaults::default());

    let mut out = Workflow {
        file: file.to_string(),
        env: workflow_env,
        defined_jobs: jobs.len(),
        facts: run_facts,
        ..Workflow::default()
    };
    out.events = events_of(&yaml);

    // (key, needs as written) for each expanded job
    let mut needs: Vec<(usize, Vec<String>)> = Vec::new();
    for (key, job) in jobs {
        let Some(key) = key.as_str() else { continue };
        let matrix = get(job, "strategy").and_then(|s| get(s, "matrix"));
        let expanded = match matrix {
            Some(matrix) => expand_matrix(matrix),
            None => Matrix { cells: vec![Vec::new()], dynamic: false, partial: Vec::new(), error: None },
        };
        if let Some(error) = &expanded.error {
            reader.note(format!("job {key}: {error}"));
        }
        if !expanded.partial.is_empty() && !expanded.dynamic {
            reader.note(format!(
                "job {key}: an axis of the matrix is made up when the run starts: its cells are not counted"
            ));
        }
        // a matrix made up at run time, or too big, is one job whose cell is not known
        let unknown_matrix = expanded.dynamic || expanded.error.is_some();
        let cells = if unknown_matrix || expanded.cells.is_empty() && matrix.is_none() {
            vec![Vec::new()]
        } else {
            expanded.cells
        };
        if matrix.is_some() && !unknown_matrix && cells.is_empty() {
            reader.note(format!("job {key}: the matrix has no cells"));
        }
        let needed = texts(get(job, "needs"));
        for cell in &cells {
            if out.jobs.len() >= MOST_EXPANDED {
                reader.note(format!("more than {MOST_EXPANDED} jobs after the matrices, the rest are not read"));
                break;
            }
            let mut context = base.clone();
            if matrix.is_some() && !unknown_matrix {
                context.set_matrix(cell);
                for axis in &expanded.partial {
                    context.set_matrix_unknown(axis);
                }
            }
            let labels = labels_of(get(job, "runs-on"), &context);
            let platform = Platform::from_labels(&labels);
            if let Some(os) = platform.runner_os() {
                context.set("runner.os", Value::Text(os.to_string()));
            }
            if let Some(arch) = platform.runner_arch() {
                context.set("runner.arch", Value::Text(arch.to_string()));
            }
            let job_env_yaml = get(job, "env");
            let job_env = env_of(job_env_yaml, &context);
            let job_env_open = env_open_of(job_env_yaml, &context);
            put_env(&mut context, job_env_yaml, &job_env);
            let mut env = out.env.clone();
            env.extend(job_env);
            let mut env_open = workflow_env_open.clone();
            env_open.extend(job_env_open);
            let condition = match get(job, "if").and_then(scalar_text) {
                Some(source) => expr::condition(&source, &context),
                None => Tri::True,
            };
            let defaults = defaults_of(get(job, "defaults"), &workflow_defaults);
            let steps = reader.steps(get(job, "steps"), &context, &defaults, 0);
            let suffix = cell_name(cell);
            let id = if suffix.is_empty() { key.to_string() } else { format!("{key} ({suffix})") };
            let id = unique_id(&out.jobs, id);
            let name = match get(job, "name").and_then(text_of) {
                Some(name) => expr::interpolate(&name, &context)
                    .text()
                    .unwrap_or_else(|| expr::fill(&name, &context)),
                None => id.clone(),
            };
            let timeout = get(job, "timeout-minutes")
                .and_then(Yaml::as_u64)
                .and_then(|m| u32::try_from(m).ok());
            let max_parallel = get(job, "strategy")
                .and_then(|s| get(s, "max-parallel"))
                .and_then(Yaml::as_u64)
                .and_then(|m| u32::try_from(m).ok())
                .filter(|m| *m > 0);
            let shown: Vec<(String, String)> = cell
                .iter()
                .filter_map(|(k, v)| Some((k.clone(), scalar_text(v)?)))
                .collect();
            needs.push((out.jobs.len(), needed.clone()));
            out.jobs.push(Job {
                key: key.to_string(),
                id,
                name,
                needs: Vec::new(),
                runs_on: runs_on_text(get(job, "runs-on")),
                platform,
                conditional: get(job, "if").is_some(),
                condition,
                status_check: get(job, "if").and_then(scalar_text).is_some_and(|source| names_status(&source)),
                matrix: shown,
                timeout_minutes: timeout,
                max_parallel,
                steps,
                reusable: get(job, "uses").and_then(text_of),
                container: get(job, "container").is_some(),
                services: get(job, "services").is_some(),
                env,
                env_open,
            });
        }
    }
    // needs name the keys of jobs: a job with a matrix is all its cells
    let mut ids: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for job in &out.jobs {
        ids.entry(job.key.clone()).or_default().push(job.id.clone());
    }
    for (index, wanted) in needs {
        let mut resolved = Vec::new();
        for key in wanted {
            match ids.get(&key) {
                Some(found) => resolved.extend(found.iter().cloned()),
                None => {
                    let job = out.jobs[index].key.clone();
                    reader.note(format!("job {job} needs {key}, which is not a job of this file"));
                }
            }
        }
        out.jobs[index].needs = resolved;
    }
    out.actions = reader.actions;
    out.diagnostics = reader.diagnostics;
    out.settle();
    Ok(out)
}

fn unique_id(jobs: &[Job], id: String) -> String {
    if !jobs.iter().any(|j| j.id == id) {
        return id;
    }
    let mut n = 2;
    loop {
        let next = format!("{id} #{n}");
        if !jobs.iter().any(|j| j.id == next) {
            return next;
        }
        n += 1;
    }
}

/// Reads the file at `path`. A file that is too large is refused before it is read.
pub fn read_file(path: &Path, options: &Options) -> Result<Workflow, String> {
    read_path(path, options, true)
}

fn read_path(path: &Path, options: &Options, top: bool) -> Result<Workflow, String> {
    let name = path.display().to_string();
    let size = fs::metadata(path).map_err(|e| format!("{name}: {e}"))?.len();
    if size > LARGEST_FILE {
        return Err(format!("{name}: larger than {} MiB", LARGEST_FILE >> 20));
    }
    let text = fs::read_to_string(path).map_err(|e| format!("{name}: {e}"))?;
    let short = path.file_name().map_or(name.clone(), |n| n.to_string_lossy().into_owned());
    read_inner(&text, &short, options, top)
}

/// The workflow files of a checkout, by name.
pub fn find(root: &Path) -> Vec<std::path::PathBuf> {
    let mut found: Vec<std::path::PathBuf> = fs::read_dir(root.join(".github/workflows"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e == "yml" || e == "yaml")
        })
        .collect();
    found.sort();
    found
}

/// A job that needs a job that is skipped is skipped too, and so on: `false` wins, a
/// condition that is not known stays not known.
fn both(a: Tri, b: Tri) -> Tri {
    match (a, b) {
        (Tri::False, _) | (_, Tri::False) => Tri::False,
        (Tri::True, Tri::True) => Tri::True,
        _ => Tri::Unknown,
    }
}

/// How deep workflows may call workflows.
const DEEPEST_CALLED: usize = 3;

impl Workflow {
    /// Puts the jobs of the workflows that jobs of this one call (`uses: ./.github/workflows/x.yml`)
    /// in the place of the calling job. Their ids and names start with the caller's, as
    /// GitHub shows them ("Demo apps / Apps (linux 1/4)"). A job of the called workflow that
    /// needs nothing waits for what the caller waits for, and a job that needed the caller
    /// needs every job of the called workflow. A workflow that cannot be read stays one job
    /// and is told in the diagnostics.
    pub fn include_called(&mut self, options: &Options) {
        self.include_called_at(options, 0);
        self.settle();
    }

    /// A job whose `if:` is false is skipped, and so is every job that needs it, and so on, unless the `if:` of that job names
    /// a status function (`always()`): GitHub does the same. A job whose `if:` is not known stays not known.
    pub fn settle(&mut self) {
        for _ in 0..=self.jobs.len() {
            let skipped: BTreeSet<&str> =
                self.jobs.iter().filter(|j| j.condition == Tri::False).map(|j| j.id.as_str()).collect();
            let more: Vec<usize> = self
                .jobs
                .iter()
                .enumerate()
                .filter(|(_, j)| j.condition != Tri::False && !j.status_check && j.needs.iter().any(|n| skipped.contains(n.as_str())))
                .map(|(i, _)| i)
                .collect();
            if more.is_empty() {
                return;
            }
            for i in more {
                self.jobs[i].condition = Tri::False;
            }
        }
    }

    fn include_called_at(&mut self, options: &Options, depth: usize) {
        let Some(root) = options.root.clone() else { return };
        if !self.jobs.iter().any(|j| j.reusable.is_some()) {
            return;
        }
        if depth >= DEEPEST_CALLED {
            self.diagnostics
                .push(format!("workflows call workflows more than {DEEPEST_CALLED} deep: the rest is not read"));
            return;
        }
        let mut jobs: Vec<Job> = Vec::new();
        let mut replaced: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for job in std::mem::take(&mut self.jobs) {
            let Some(path) = job.reusable.clone() else {
                jobs.push(job);
                continue;
            };
            let relative = Path::new(path.trim_start_matches("./"));
            let inside = relative.components().all(|c| matches!(c, Component::Normal(_)));
            let read_it = if inside {
                let called = Options { root: options.root.clone(), facts: options.facts.without("inputs") };
                read_path(&root.join(relative), &called, false)
            } else {
                Err(format!("{path}: a called workflow must be a file inside the checkout"))
            };
            let mut called = match read_it {
                Ok(called) => called,
                Err(why) => {
                    self.diagnostics.push(format!("{}: {why}", job.id));
                    jobs.push(job);
                    continue;
                }
            };
            called.include_called_at(options, depth + 1);
            if jobs.len() + called.jobs.len() > MOST_EXPANDED {
                self.diagnostics
                    .push(format!("{}: the called workflow would make more than {MOST_EXPANDED} jobs", job.id));
                jobs.push(job);
                continue;
            }
            let outer = if job.name.is_empty() { job.key.clone() } else { job.name.clone() };
            let mut ids = Vec::new();
            for mut inner in called.jobs {
                let id = format!("{} / {}", job.id, inner.id);
                ids.push(id.clone());
                inner.needs = if inner.needs.is_empty() {
                    job.needs.clone()
                } else {
                    inner.needs.iter().map(|n| format!("{} / {n}", job.id)).collect()
                };
                let inner_name = if inner.name.is_empty() { inner.key.clone() } else { inner.name.clone() };
                inner.name = format!("{outer} / {inner_name}");
                inner.key = format!("{} / {}", job.key, inner.key);
                inner.id = id;
                inner.condition = both(job.condition, inner.condition);
                inner.conditional = inner.conditional || job.conditional;
                jobs.push(inner);
            }
            for (action_path, action) in called.actions {
                self.actions.entry(action_path).or_insert(action);
            }
            self.diagnostics.extend(called.diagnostics);
            self.defined_jobs = (self.defined_jobs + called.defined_jobs).saturating_sub(1);
            replaced.insert(job.id.clone(), ids);
        }
        for job in &mut jobs {
            job.needs = job
                .needs
                .iter()
                .flat_map(|n| match replaced.get(n) {
                    Some(ids) => ids.clone(),
                    None => vec![n.clone()],
                })
                .collect();
        }
        self.jobs = jobs;
    }

    /// The jobs by the key in the file, each once: the first of its cells.
    pub fn defined(&self) -> Vec<&Job> {
        let mut seen = BTreeSet::new();
        self.jobs
            .iter()
            .filter(|job| seen.insert(job.key.as_str()))
            .collect()
    }

    pub fn action(&self, path: &str) -> Option<&LocalAction> {
        self.actions.get(path)
    }
}

#[cfg(test)]
#[path = "workflow_test.rs"]
mod tests;
