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
    ci_ref,
    event::Event,
    expr::{self, Context, Tri, Value},
};

const LARGEST_FILE: u64 = 4 << 20;
const DEEPEST_YAML: usize = 64;
/// The most characters of a name in a file. The reader of YAML takes no longer one either, but for a name after `?`.
const LONGEST_NAME: usize = 1_024;
/// The most characters of the id of a cell, which has the values of the matrix in it.
const LONGEST_ID: usize = 1_000;
const MOST_JOBS: usize = 1_000;
const MOST_EXPANDED: usize = 5_000;
const MOST_STEPS: usize = 2_000;
/// The bytes that the jobs of a file take with every cell of their matrices and with their `${{ }}` filled in, called files included: each cell
/// has a copy of its own.
const MOST_BYTES: usize = 128 << 20;
/// The most bytes of one matrix as written ([`weight`]): a cell can have a copy of nearly all of it.
const LARGEST_MATRIX: usize = 2 << 20;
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

impl Os {
    /// The value of `runner.os` on GitHub.
    pub fn runner_name(self) -> Option<&'static str> {
        match self {
            Os::Linux => Some("Linux"),
            Os::Mac => Some("macOS"),
            Os::Windows => Some("Windows"),
            Os::Unknown => None,
        }
    }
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
        self.os.runner_name()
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

/// A step as the file has it. While the job runs more is known than the reader knew (what the steps before gave), and the step is read again
/// from here. It says the same as the fields beside it, so it takes no part in a comparison.
#[derive(Clone, Debug, Default)]
pub struct Raw {
    pub step: Yaml,
    /// `defaults.run` of the job and of the workflow.
    pub shell: Option<String>,
    pub directory: Option<String>,
}

impl PartialEq for Raw {
    fn eq(&self, _: &Raw) -> bool {
        true
    }
}

impl Eq for Raw {}

/// What the reader knew when it read a job: the event, the matrix with its values, the literal `env`. It takes no part in a comparison.
#[derive(Clone, Debug, Default)]
pub struct Known(pub Context);

impl PartialEq for Known {
    fn eq(&self, _: &Known) -> bool {
        true
    }
}

impl Eq for Known {}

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
    pub raw: Raw,
}

impl Step {
    /// The bytes that a copy of it takes.
    pub(crate) fn size(&self) -> usize {
        let what = match &self.what {
            What::Run { script, .. } => script.len(),
            What::Uses { with, .. } => size_of_texts(with),
            What::Nothing => 0,
        };
        weight(&self.raw.step) + self.name.len() + what + size_of_texts(&self.env) + size_of_texts(&self.env_open)
    }
}

/// `environment:` of a job. At GitHub it can have reviewers, who are asked before the job runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Environment {
    #[default]
    None,
    Named(String),
    /// As it is written: its name is not known before the run.
    Open(String),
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
    /// The names that the `if:` reads, those of the calling job too.
    pub asks: Vec<String>,
    /// Those of them that follow from the ref without saying so: an input that the caller works out from it, an output of a job that reads it.
    pub asks_of_ref: Vec<String>,
    /// The job works something out from the ref, in an expression or in a script.
    pub speaks_of_ref: bool,
    /// The inputs that a calling job works out from the ref.
    pub gives_of_ref: Vec<String>,
    /// The `if:` as written, while it can still be answered (`needs.X.result` of a job that is left out).
    pub condition_text: String,
    /// The cell, as `name` and its value as text.
    pub matrix: Vec<(String, String)>,
    pub timeout_minutes: Option<u32>,
    pub environment: Environment,
    /// `strategy.max-parallel`: how many cells of the job run at the same time.
    pub max_parallel: Option<u32>,
    pub steps: Vec<Step>,
    /// `uses: ./.github/workflows/x.yml` instead of steps.
    pub reusable: Option<String>,
    pub container: bool,
    /// The image of the container with its flags, as `docker run` takes them.
    pub image: Option<Image>,
    pub services: Vec<crate::services::Service>,
    pub env: BTreeMap<String, String>,
    /// The `env` of the job and of the workflow whose value needs the run, as written.
    pub env_open: BTreeMap<String, String>,
    /// The `outputs` of the job, as written: other jobs read them as `needs.<job>.outputs.<name>`.
    pub outputs: Vec<(String, String)>,
    pub known: Known,
    /// The `with` of a job that calls a workflow.
    pub call: Raw,
}

impl Job {
    /// The `if:` asks for the ref, and that is not known.
    fn waits_for_the_ref(&self) -> bool {
        self.condition == Tri::Unknown && (!self.asks_of_ref.is_empty() || self.asks.iter().any(|name| ci_ref::about(name) && self.known.0.get(name).is_unknown()))
    }

    /// The answer of the `if:` when the jobs `skipped` are left out.
    fn judged_after(&self, skipped: &BTreeSet<String>) -> Tri {
        if self.condition_text.is_empty() || skipped.is_empty() || !self.asks.iter().any(|name| name.to_ascii_lowercase().starts_with("needs")) {
            return self.condition;
        }
        let mut context = self.known.0.clone();
        for key in skipped {
            context.set(&format!("needs.{key}.result"), Value::Text("skipped".to_string()));
            context.set_null_under(&format!("needs.{key}.outputs"));
        }
        expr::condition(&self.condition_text, &context)
    }

    /// Takes note of the outputs that the `if:` reads of one of the jobs `speaking`, which work them out from the ref.
    fn ask_outputs_of(&mut self, speaking: &[String]) {
        let reads = |name: &str| {
            let name = name.to_ascii_lowercase();
            name == "needs" || name.strip_prefix("needs.").is_some_and(|rest| speaking.iter().any(|key| rest.strip_prefix(key.to_ascii_lowercase().as_str()).is_some_and(|more| more.is_empty() || more.starts_with(".outputs"))))
        };
        if speaking.is_empty() {
            return;
        }
        let found: Vec<String> = self.asks.iter().filter(|name| reads(name) && !self.asks_of_ref.contains(name)).cloned().collect();
        self.asks_of_ref.extend(found);
    }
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
    /// The bytes that its jobs take, against [`MOST_BYTES`].
    pub weight: usize,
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
    let start = in_its_folder(file);
    let root = start
        .ancestors()
        .skip(1)
        .find(|folder| FOLDERS.iter().filter_map(|place| place.split('/').next()).any(|top| folder.join(top).is_dir()))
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

pub(crate) fn get<'a>(yaml: &'a Yaml, name: &str) -> Option<&'a Yaml> {
    yaml.as_mapping()?.get(name)
}

pub(crate) fn text_of(yaml: &Yaml) -> Option<String> {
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

/// Whether no name in it is longer than [`LONGEST_NAME`]: a name stands in front of all that is under it, once for each. Its depth is known
/// to be fine.
fn names_fit(yaml: &Yaml) -> bool {
    match yaml {
        Yaml::Sequence(items) => items.iter().all(names_fit),
        Yaml::Mapping(map) => map.iter().all(|(name, value)| name.as_str().is_none_or(|name| name.chars().count() <= LONGEST_NAME) && names_fit(value)),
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

/// Whether GitHub takes this for the key of a job.
fn is_key_of_a_job(key: &str) -> bool {
    key.starts_with(|first: char| first.is_ascii_alphabetic() || first == '_') && key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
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
    // looked at before a cell is made: each has a copy of its values, and of all that `include` adds to it
    let of_a_cell = axes.iter().map(|(key, values)| key.len() + values.iter().map(weight).max().unwrap_or(0)).sum::<usize>() + include.iter().map(weight).sum::<usize>();
    if !axes.is_empty() && size.saturating_mul(of_a_cell) > MOST_BYTES {
        out.error = Some(format!("the matrix is too large: {size} cells with up to {} each", crate::textfmt::size(of_a_cell as u64)));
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

/// The value of a variable. `FOO:` with nothing behind it is an empty one, as at GitHub, and not a variable that is missing.
fn variable_text(yaml: &Yaml) -> Option<String> {
    if yaml.is_null() { Some(String::new()) } else { scalar_text(yaml) }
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
fn env_of(yaml: Option<&Yaml>, context: &Context, room: &Room) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for (key, value) in yaml.and_then(Yaml::as_mapping).into_iter().flatten().take(MOST_ENV) {
        let (Some(key), Some(text)) = (key.as_str(), variable_text(value)) else { continue };
        let known = if text.contains("${{") {
            room.known(&text, context)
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
fn env_open_of(yaml: Option<&Yaml>, context: &Context, room: &Room) -> BTreeMap<String, String> {
    let mut open = BTreeMap::new();
    for (key, value) in yaml.and_then(Yaml::as_mapping).into_iter().flatten().take(MOST_ENV) {
        let (Some(key), Some(text)) = (key.as_str(), scalar_text(value)) else { continue };
        if text.contains("${{") && expr::interpolate(&text, context).text().is_none() {
            open.insert(key.to_string(), room.fill(&text, context));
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

/// The bytes that the jobs of a file took so far, against [`MOST_BYTES`]. The file is refused when it is full; until then nothing large is made.
#[derive(Default)]
struct Room(std::cell::Cell<usize>);

impl Room {
    fn take(&self, bytes: usize) {
        self.0.set(self.0.get().saturating_add(bytes));
    }

    fn is_full(&self) -> bool {
        self.0.get() > MOST_BYTES
    }

    /// [`expr::fill`]. The text stays as written when the room is full.
    fn fill(&self, text: &str, context: &Context) -> String {
        if self.is_full() {
            return text.to_string();
        }
        let made = expr::fill(text, context);
        self.take(made.len());
        made
    }

    /// [`expr::interpolate`]. `None` for a text that is not known, and for every one when the room is full.
    fn known(&self, text: &str, context: &Context) -> Option<String> {
        if self.is_full() {
            return None;
        }
        let made = expr::interpolate(text, context).text()?;
        self.take(made.len());
        Some(made)
    }
}

struct Reader<'a> {
    options: &'a Options,
    room: Room,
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
        let copied = 2 * [&defaults.shell, &defaults.directory].into_iter().flatten().map(String::len).sum::<usize>();
        for step in list.iter().take(MOST_STEPS) {
            self.room.take(copied);
            if self.room.is_full() {
                // the file is refused
                break;
            }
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
        let env = env_of(own_env, &context, &self.room);
        let env_open = env_open_of(own_env, &context, &self.room);
        put_env(&mut context, own_env, &env);
        let what = if let Some(script) = get(step, "run").and_then(text_of) {
            let shell = get(step, "shell").and_then(text_of).or_else(|| defaults.shell.clone());
            let script = self.room.fill(&script, &context);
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
                    with.insert(key.to_string(), self.room.fill(&text, &context));
                }
            }
            What::Uses { action, version, with }
        } else {
            What::Nothing
        };
        Step {
            name: get(step, "name")
                .and_then(text_of)
                .map(|name| self.room.fill(&name, &context))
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
                .map(|directory| self.room.fill(&directory, &context)),
            continue_on_error: get(step, "continue-on-error").and_then(Yaml::as_bool) == Some(true),
            raw: Raw { step: step.clone(), shell: defaults.shell.clone(), directory: defaults.directory.clone() },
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
            if let Some(text) = crate::step_read::text_inside(&root, &relative.join(name).to_string_lossy(), LARGEST_FILE) {
                found = Some(text);
                break;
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
        if !names_fit(&yaml) {
            self.note(format!("{path}: action.yml has a name of more than {LONGEST_NAME} characters"));
            return;
        }
        self.room.take(weight(&yaml));
        if self.room.is_full() {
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

/// `services:` of a job, with what is known filled in. A service without an image is left out, as at GitHub.
fn services_of(yaml: Option<&Yaml>, context: &Context, room: &Room) -> Vec<crate::services::Service> {
    let mut next = crate::services::first_port();
    let mut out = Vec::new();
    let odd = |why: &str| crate::services::Service { odd: Some(why.to_string()), ..Default::default() };
    if yaml.is_some_and(|yaml| !yaml.is_mapping() && !yaml.is_null()) {
        return vec![odd("its services: are known when GitHub runs the job")];
    }
    for (key, one) in yaml.and_then(Yaml::as_mapping).into_iter().flatten().take(MOST_ENV) {
        let is_name = |key: &&str| key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        let Some(key) = key.as_str().filter(is_name) else {
            out.push(odd("a service has a name of letters, digits, - and _"));
            continue;
        };
        let Some(Image { name, .. }) = image_of(one, context, room) else { continue };
        let fill = |yaml: &Yaml| text_of(yaml).map(|text| room.fill(&text, context));
        let env = get(one, "env").and_then(Yaml::as_mapping).into_iter().flatten().take(MOST_ENV);
        let texts: Vec<String> = get(one, "ports").and_then(Yaml::as_sequence).into_iter().flatten().take(MOST_ENV).filter_map(fill).collect();
        out.push(crate::services::Service {
            key: key.to_string(),
            image: name,
            env: env.filter_map(|(name, value)| Some((name.as_str()?.to_string(), room.fill(&variable_text(value)?, context)))).collect(),
            ports: crate::services::Service::ports_of(&texts, &mut next),
            options: get(one, "options").and_then(fill).unwrap_or_default(),
            odd: None,
        });
    }
    out
}

/// The container of a job.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Image {
    /// As written, with what is known filled in.
    pub name: String,
    /// `-v` and `-e` with their words, and the words of its `options`.
    pub flags: Vec<String>,
}

/// `container:` as a name or as a table. An empty name is no container, as on GitHub (`container: ${{ matrix.image }}` of a cell without one).
fn image_of(yaml: &Yaml, context: &Context, room: &Room) -> Option<Image> {
    let fill = |yaml: &Yaml| text_of(yaml).map(|text| room.fill(&text, context));
    if !yaml.is_mapping() {
        return fill(yaml).filter(|name| !name.is_empty()).map(|name| Image { name, flags: Vec::new() });
    }
    let mut image = Image { name: get(yaml, "image").and_then(fill).filter(|name| !name.is_empty())?, flags: Vec::new() };
    for volume in get(yaml, "volumes").and_then(Yaml::as_sequence).into_iter().flatten().filter_map(fill).take(MOST_ENV) {
        image.flags.extend(["-v".to_string(), volume]);
    }
    for (name, value) in get(yaml, "env").and_then(Yaml::as_mapping).into_iter().flatten().take(MOST_ENV) {
        if let (Some(name), Some(value)) = (name.as_str(), fill(value)) {
            image.flags.extend(["-e".to_string(), format!("{name}={value}")]);
        }
    }
    let options = get(yaml, "options").and_then(fill).unwrap_or_default();
    image.flags.extend(crate::shell::commands(&format!("docker {options}"), crate::shell::Shell::Bash).into_iter().take(1).flat_map(|command| command.args).map(|word| crate::shell::unquote(&word).to_string()));
    Some(image)
}

/// The steps of a composite action, as `action.yml` lists them. Nothing in them is known yet: they are read again when they run.
pub fn steps_of(list: &[Yaml]) -> Vec<Step> {
    let options = Options::default();
    let mut reader = Reader { options: &options, room: Room::default(), diagnostics: Vec::new(), actions: BTreeMap::new() };
    reader.steps(Some(&Yaml::Sequence(list.to_vec())), &Context::new(), &Defaults::default(), DEEPEST_ACTION)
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

fn labels_of(runs_on: Option<&Yaml>, context: &Context, room: &Room) -> Vec<String> {
    let raw: Vec<String> = match runs_on {
        Some(Yaml::Mapping(_)) => texts(runs_on.and_then(|r| get(r, "labels"))),
        other => texts(other),
    };
    raw.iter()
        .map(|label| room.known(label, context).unwrap_or_else(|| label.clone()))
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

/// Whether an event starts the workflow of this text.
pub fn starts_by(text: &str, event: &str) -> bool {
    crate::yaml_read::read(text).is_ok_and(|yaml| events_of(&yaml).iter().any(|there| there == event))
}

/// Whether the inputs fit the `workflow_dispatch` of this text, in the words of GitHub.
pub fn check_dispatch(text: &str, inputs: &[(String, String)]) -> Result<(), String> {
    let yaml = crate::yaml_read::read(text)?;
    let known = dispatch_inputs(&yaml).ok_or("Workflow does not have 'workflow_dispatch' trigger")?;
    let given = |input: &DispatchInput| inputs.iter().any(|(name, value)| name.eq_ignore_ascii_case(&input.name) && !value.is_empty());
    if let Some((name, _)) = inputs.iter().find(|(name, _)| !known.iter().any(|input| input.name.eq_ignore_ascii_case(name))) {
        return Err(format!("Unexpected inputs provided: [\"{}\"]", crate::textfmt::cut(name, 80)));
    }
    if let Some(input) = known.iter().find(|input| input.required && input.default.is_none() && !given(input)) {
        return Err(format!("Required input '{}' not provided", input.name));
    }
    let mut facts = Context::new();
    for (name, value) in inputs {
        facts.set(&format!("github.event.inputs.{}", name.to_ascii_lowercase()), Value::Text(value.clone()));
    }
    complete_dispatch(&known, &mut facts, "the workflow", &mut Vec::new())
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

/// What a job gives the workflow that it calls: its `with`, each value with its kind. A value that needs the run is not known.
fn give_inputs(with: &Yaml, context: &Context, facts: &mut Context) {
    let mut size = 0;
    for (name, value) in with.as_mapping().into_iter().flatten().take(MOST_ENV) {
        let Some(name) = name.as_str() else { continue };
        let value = match value {
            Yaml::String(text) => expr::value_of(text, context),
            other => Value::from_yaml(other),
        };
        facts.set(&format!("inputs.{name}"), within(&mut size, value));
    }
}

/// `value`, or one that is not known when the inputs of one call take more than [`expr::LONGEST_MADE`] with it. `size` is what they took so far.
fn within(size: &mut usize, value: Value) -> Value {
    *size += value.size();
    if *size > expr::LONGEST_MADE {
        return Value::unknown();
    }
    value
}

/// The inputs of a called file that its caller did not give: the default of the file, else an empty text, false or 0, as on GitHub.
fn complete_call(yaml: &Yaml, facts: &mut Context) {
    let Some(Yaml::Mapping(events)) = get(yaml, "on") else { return };
    let Some(call) = events.get("workflow_call") else { return };
    let given: BTreeSet<String> = facts.under("inputs").into_iter().map(|(name, _)| name).collect();
    let mut size = 0;
    for (name, input) in get(call, "inputs").and_then(Yaml::as_mapping).into_iter().flatten().take(MOST_ENV) {
        let Some(name) = name.as_str() else { continue };
        if given.contains(&name.to_ascii_lowercase()) {
            continue;
        }
        let value = match (get(input, "default"), get(input, "type").and_then(text_of).as_deref()) {
            (Some(Yaml::String(text)), _) => expr::value_of(text, facts),
            (Some(value), _) => Value::from_yaml(value),
            (None, Some("boolean")) => Value::Bool(false),
            (None, Some("number")) => Value::Number(0.0),
            (None, _) => Value::Text(String::new()),
        };
        facts.set(&format!("inputs.{name}"), within(&mut size, value));
    }
    facts.set_null_under("inputs");
}

/// The name that a job has in the `needs` of another one: the key of the two files that they share, and one name below it. A called workflow
/// is one name for all its jobs.
fn name_in_needs(own: &str, need: &str) -> String {
    let own: Vec<&str> = own.split(" / ").collect();
    let need: Vec<&str> = need.split(" / ").collect();
    let shared = own[..own.len() - 1].iter().zip(&need).take_while(|(a, b)| a == b).count();
    need[..(shared + 1).min(need.len())].join(" / ")
}

/// Whether a value of `outputs` or `env` holds the ref.
fn holds_the_ref(yaml: Option<&Yaml>) -> bool {
    yaml.and_then(Yaml::as_mapping).is_some_and(|map| map.values().filter_map(Yaml::as_str).any(|text| ci_ref::names_it(text) || ci_ref::works_out(text)))
}

/// Whether a step works something out from the ref: a line of its script or its `if:`, or a script that writes outputs and names the ref. The
/// inputs of an action do not decide what a job gives.
fn step_works_out(step: &Yaml) -> bool {
    let run = get(step, "run").and_then(text_of).unwrap_or_default();
    let lower = run.to_ascii_lowercase();
    let writes = lower.contains("github_output") || lower.contains("::set-output");
    holds_the_ref(get(step, "env")) || get(step, "if").and_then(text_of).is_some_and(|text| ci_ref::works_out(&text)) || (writes && ci_ref::names_it(&run)) || run.lines().any(ci_ref::works_out)
}

/// Whether an `if:` names a status function: `always()`, `failure()` or `cancelled()`.
pub(crate) fn names_status(source: &str) -> bool {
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
    if !names_fit(&yaml) {
        return Err(format!("{file}: a name in it is longer than {LONGEST_NAME} characters"));
    }
    let jobs = get(&yaml, "jobs")
        .and_then(Yaml::as_mapping)
        .ok_or_else(|| format!("{file}: no jobs"))?;
    if jobs.len() > MOST_JOBS {
        return Err(format!("{file}: {} jobs, more than {MOST_JOBS}", jobs.len()));
    }
    let mut reader = Reader { options, room: Room::default(), diagnostics: Vec::new(), actions: BTreeMap::new() };
    let mut run_facts = options.facts.clone();
    if !top {
        complete_call(&yaml, &mut run_facts);
    } else {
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
    let workflow_env = env_of(workflow_env_yaml, &base, &reader.room);
    let workflow_env_open = env_open_of(workflow_env_yaml, &base, &reader.room);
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

    // a called file is read once more for each cell that calls it
    reader.room.take(text.len());
    // each job has a copy of what is known in the file, and the variables of the file as its own
    let shared = base.size() + size_of_texts(&out.env) + size_of_texts(&workflow_env_open);
    // a job can read the ref through a variable of the whole file
    let env_speaks = holds_the_ref(workflow_env_yaml);
    // (key, needs as written) for each expanded job
    let mut needs: Vec<(usize, Vec<String>)> = Vec::new();
    for (key, job) in jobs {
        // the key is a word of the command that runs the job, and GitHub takes no other ones. The jobs of a called file have names of two keys: `call / build`
        let Some(key) = key.as_str().filter(|key| is_key_of_a_job(key)) else {
            let key = serde_yaml::to_string(key).unwrap_or_default();
            return Err(format!("{file}: a job has letters, digits, - and _ in its key, and a letter or _ first: {}", crate::textfmt::cut(key.trim(), 100)));
        };
        let matrix = get(job, "strategy").and_then(|s| get(s, "matrix"));
        let expanded = match matrix {
            Some(matrix) if weight(matrix) > LARGEST_MATRIX => return Err(format!("{file}: the matrix of job {key} is too large")),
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
        // a cell has its own values of the matrix, and not the whole of it; its key and its values stand in its names too
        let each = weight(job) - matrix.map_or(0, weight) + shared + 3 * key.len();
        for cell in &cells {
            reader.room.take(each + 4 * cell.iter().map(|(name, value)| name.len() + weight(value)).sum::<usize>());
            if reader.room.is_full() {
                return Err(too_large(file, key, cells.len()));
            }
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
            let labels = labels_of(get(job, "runs-on"), &context, &reader.room);
            let platform = Platform::from_labels(&labels);
            if let Some(os) = platform.runner_os() {
                context.set("runner.os", Value::Text(os.to_string()));
            }
            if let Some(arch) = platform.runner_arch() {
                context.set("runner.arch", Value::Text(arch.to_string()));
            }
            let services = services_of(get(job, "services"), &context, &reader.room);
            services.iter().for_each(|service| service.put(&mut context));
            let job_env_yaml = get(job, "env");
            let job_env = env_of(job_env_yaml, &context, &reader.room);
            let job_env_open = env_open_of(job_env_yaml, &context, &reader.room);
            put_env(&mut context, job_env_yaml, &job_env);
            // the values of its cell and of its services, by their full names
            reader.room.take(context.size().saturating_sub(base.size()));
            if reader.room.is_full() {
                return Err(too_large(file, key, cells.len()));
            }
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
            let id = unique_id(&out.jobs, crate::textfmt::cut(&id, LONGEST_ID));
            let name = match get(job, "name").and_then(text_of) {
                Some(name) => reader.room.known(&name, &context).unwrap_or_else(|| reader.room.fill(&name, &context)),
                None => id.clone(),
            };
            let timeout = get(job, "timeout-minutes")
                .and_then(Yaml::as_u64)
                .and_then(|m| u32::try_from(m).ok());
            let environment = match get(job, "environment").map(|value| value.get("name").unwrap_or(value)) {
                None => Environment::None,
                Some(value) => match scalar_text(value) {
                    Some(text) => reader.room.known(&text, &context).map_or(Environment::Open(text), |name| if name.trim().is_empty() { Environment::None } else { Environment::Named(name) }),
                    None => Environment::Open("(it has no name)".to_string()),
                },
            };
            let max_parallel = get(job, "strategy")
                .and_then(|s| get(s, "max-parallel"))
                .and_then(Yaml::as_u64)
                .and_then(|m| u32::try_from(m).ok())
                .filter(|m| *m > 0);
            let shown: Vec<(String, String)> = cell
                .iter()
                .filter_map(|(k, v)| Some((k.clone(), scalar_text(v)?)))
                .collect();
            let image = get(job, "container").and_then(|container| image_of(container, &context, &reader.room));
            let outputs = get(job, "outputs")
                .and_then(Yaml::as_mapping)
                .into_iter()
                .flatten()
                .take(MOST_ENV)
                .filter_map(|(name, value)| Some((name.as_str()?.to_string(), scalar_text(value)?)))
                .collect();
            let works_out = holds_the_ref(get(job, "outputs")) || holds_the_ref(get(job, "env")) || get(job, "steps").and_then(Yaml::as_sequence).is_some_and(|steps| steps.iter().any(step_works_out));
            let gives_of_ref = get(job, "with")
                .and_then(Yaml::as_mapping)
                .into_iter()
                .flatten()
                .filter(|(_, value)| scalar_text(value).is_some_and(|text| ci_ref::speaks_of(&text)))
                .filter_map(|(name, _)| Some(name.as_str()?.to_ascii_lowercase()))
                .collect();
            if reader.room.is_full() {
                return Err(too_large(file, key, cells.len()));
            }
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
                asks: get(job, "if").and_then(scalar_text).map(|source| if source.contains("${{") { expr::references_in(&source) } else { expr::references(&source) }).unwrap_or_default(),
                asks_of_ref: Vec::new(),
                speaks_of_ref: env_speaks || works_out,
                gives_of_ref,
                condition_text: get(job, "if").and_then(scalar_text).unwrap_or_default(),
                matrix: shown,
                timeout_minutes: timeout,
                environment,
                max_parallel,
                steps,
                reusable: get(job, "uses").and_then(text_of),
                container: image.is_some(),
                image,
                services,
                env,
                env_open,
                outputs,
                known: Known(context),
                call: Raw { step: get(job, "with").cloned().unwrap_or_default(), ..Raw::default() },
            });
        }
    }
    let speaking: Vec<String> = out.jobs.iter().filter(|job| job.speaks_of_ref).map(|job| job.key.clone()).collect();
    for job in &mut out.jobs {
        job.ask_outputs_of(&speaking);
    }
    // needs name the keys of jobs: a job with a matrix is all its cells
    let mut ids: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for job in &out.jobs {
        ids.entry(job.key.clone()).or_default().push(job.id.clone());
    }
    let sizes: BTreeMap<&str, usize> = ids.iter().map(|(key, ids)| (key.as_str(), size_of_names(ids))).collect();
    needs.iter().flat_map(|(_, wanted)| wanted).filter_map(|key| sizes.get(key.as_str())).for_each(|size| reader.room.take(*size));
    if reader.room.is_full() {
        return Err(format!("{file}: too large: its jobs wait for one another too often"));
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
    out.weight = reader.room.0.get();
    out.actions = reader.actions;
    out.diagnostics = reader.diagnostics;
    out.settle();
    Ok(out)
}

/// The bytes that a part of a file takes when it is copied: those of its texts, and 64 for each value.
fn weight(yaml: &Yaml) -> usize {
    match yaml {
        Yaml::Null | Yaml::Bool(_) | Yaml::Number(_) => 64,
        Yaml::String(text) => 64 + text.len(),
        Yaml::Sequence(list) => 64 + list.iter().map(weight).sum::<usize>(),
        Yaml::Mapping(map) => 64 + map.iter().map(|(key, value)| weight(key) + weight(value)).sum::<usize>(),
        Yaml::Tagged(tagged) => 64 + weight(&tagged.value),
    }
}

/// The bytes of a list of names.
fn size_of_names(names: &[String]) -> usize {
    names.iter().map(|name| size_of::<String>() + name.len()).sum()
}

/// The bytes of a table of texts, with 64 for each.
fn size_of_texts(texts: &BTreeMap<String, String>) -> usize {
    texts.iter().map(|(name, text)| 64 + name.len() + text.len()).sum()
}

fn too_large(file: &str, key: &str, cells: usize) -> String {
    format!("{file}: too large with its matrices and its values: job {key} with {cells} cells")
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

/// Whether the file at `path`, which was found in a folder below `root`, is outside of it: the file is a link, or a folder above it is one. One that
/// cannot be looked up is outside.
fn is_outside(root: &Path, path: &Path) -> bool {
    let (Ok(root), Ok(real)) = (root.canonicalize(), path.canonicalize()) else { return true };
    !real.starts_with(&root)
}

/// The way from the checkout `root` to a path that is written as one of its files; `None`: the path begins elsewhere. No link behind the checkout is
/// followed for it: `.github` can be one that leads out.
fn way_in(root: &Path, path: &Path) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    let whole = std::path::absolute(path).ok()?;
    let above = whole.ancestors().skip(1).find(|above| above.canonicalize().is_ok_and(|above| above == root))?;
    let way = whole.strip_prefix(above).ok()?;
    way.components().all(|part| matches!(part, Component::Normal(_))).then(|| way.to_path_buf())
}

/// The text of a workflow file. One of the checkout `root` is opened below its folder, and what is open is what is read: `.github/workflows/ci.yml ->
/// /home/me/.netrc` would bring the lines of that file into the message that says why it is no workflow. A file elsewhere is one that a person named.
pub(crate) fn text_in(root: Option<&Path>, path: &Path, name: &str) -> Result<String, String> {
    let Some((root, way)) = root.and_then(|root| Some((root, way_in(root, path)?))) else { return crate::fsio::read_text_capped_as(path, name, LARGEST_FILE) };
    let failed = |why: std::io::Error| format!("{name}: {why}");
    let root = root.canonicalize().map_err(failed)?;
    let real = root.join(way).canonicalize().map_err(failed)?;
    let below = real.strip_prefix(&root).map_err(|_| format!("{name}: a link that leads out of the checkout is no workflow of it"))?;
    let below = below.to_str().ok_or_else(|| format!("{name}: its name is not UTF-8"))?.replace('\\', "/");
    // a link that was put there since then is refused here
    crate::step_read::file(&root, &below)?.text(LARGEST_FILE)
}

/// The path with the links of its folders followed, and not the one that may stand at its end.
fn in_its_folder(path: &Path) -> PathBuf {
    let folder = path.parent().map(|folder| if folder.as_os_str().is_empty() { Path::new(".") } else { folder });
    match (folder.and_then(|folder| folder.canonicalize().ok()), path.file_name()) {
        (Some(folder), Some(name)) => folder.join(name),
        _ => path.to_path_buf(),
    }
}

/// Reads the file at `path`. A file that is too large is refused before it is read.
pub fn read_file(path: &Path, options: &Options) -> Result<Workflow, String> {
    read_path(path, options, true)
}

fn read_path(path: &Path, options: &Options, top: bool) -> Result<Workflow, String> {
    let name = path.display().to_string();
    let text = text_in(options.root.as_deref(), path, &name)?;
    let short = path.file_name().map_or(name.clone(), |n| n.to_string_lossy().into_owned());
    read_inner(&text, &short, options, top)
}

/// The folders of the workflow files: that of GitHub, else that of Forgejo, else that of Gitea.
pub static FOLDERS: [&str; 3] = [".github/workflows", ".forgejo/workflows", ".gitea/workflows"];

/// Whether a path below the checkout is a workflow file or beside one.
pub fn is_workflow_path(path: &str) -> bool {
    FOLDERS.iter().any(|folder| path.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/')))
}

/// The workflow files of a checkout, by name: those of the first folder that has any. A repository that lives on two forges has the same jobs
/// in two folders, and they run once. A link that leads out of the checkout is no workflow of it.
pub fn find(root: &Path) -> Vec<std::path::PathBuf> {
    let within = |folder: &&str| {
        let files = fs::read_dir(root.join(folder)).into_iter().flatten().flatten().map(|entry| entry.path());
        let mut found: Vec<std::path::PathBuf> = files.filter(|path| path.extension().is_some_and(|end| end == "yml" || end == "yaml") && !is_outside(root, path)).collect();
        found.sort();
        found
    };
    FOLDERS.iter().map(|folder| within(&folder)).find(|found| !found.is_empty()).unwrap_or_default()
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
pub const DEEPEST_CALLED: usize = 3;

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
    /// a status function (`always()`): GitHub does the same. A job whose `if:` asks how a job ended that is left out gets the answer. A job
    /// whose `if:` is not known stays not known.
    pub fn settle(&mut self) {
        for _ in 0..=self.jobs.len() {
            let skipped: BTreeSet<String> =
                self.jobs.iter().filter(|j| j.condition == Tri::False).map(|j| j.id.clone()).collect();
            let keys = self.skipped_keys();
            let left_out: Vec<bool> = self.needs_of(&skipped).iter().map(|groups| groups.values().any(|(some, all)| *some && *all)).collect();
            let mut moved = false;
            for (job, left_out) in self.jobs.iter_mut().zip(left_out) {
                let before = job.condition;
                if before != Tri::False && !job.status_check && left_out {
                    job.condition = Tri::False;
                } else if before == Tri::Unknown {
                    job.condition = job.judged_after(&keys);
                }
                moved |= job.condition != before;
            }
            if !moved {
                break;
            }
        }
        // a called workflow has ended when some of its jobs did not run: nothing waits for those
        let skipped: BTreeSet<String> = self.jobs.iter().filter(|job| job.condition == Tri::False).map(|job| job.id.clone()).collect();
        let part: Vec<bool> = self.needs_of(&skipped).iter().map(|groups| groups.values().any(|(some, all)| *some && !*all)).collect();
        for (job, part) in self.jobs.iter_mut().zip(part) {
            if part {
                job.needs.retain(|need| !skipped.contains(need));
            }
        }
        // how a job ended is as open as the ref that its own `if:` waits for
        let open: Vec<String> = self.jobs.iter().filter(|job| job.waits_for_the_ref()).map(|job| job.key.to_ascii_lowercase()).collect();
        for job in self.jobs.iter_mut().filter(|job| job.condition == Tri::Unknown) {
            let of_open = |name: &&String| name.to_ascii_lowercase().strip_prefix("needs.").and_then(|rest| rest.strip_suffix(".result")).is_some_and(|key| open.iter().any(|there| there == key));
            let found: Vec<String> = job.asks.iter().filter(of_open).filter(|name| !job.asks_of_ref.contains(name)).cloned().collect();
            job.asks_of_ref.extend(found);
        }
    }

    /// For each job, by the names that its `needs` has in the file: whether some of the jobs behind the name are `skipped`, and whether all are.
    fn needs_of(&self, skipped: &BTreeSet<String>) -> Vec<BTreeMap<String, (bool, bool)>> {
        let keys: BTreeMap<&str, &str> = self.jobs.iter().map(|job| (job.id.as_str(), job.key.as_str())).collect();
        let of = |job: &Job| {
            let mut groups: BTreeMap<String, (bool, bool)> = BTreeMap::new();
            for need in &job.needs {
                let Some(key) = keys.get(need.as_str()) else { continue };
                let group = groups.entry(name_in_needs(&job.key, key)).or_insert((false, true));
                let out = skipped.contains(need);
                *group = (group.0 || out, group.1 && out);
            }
            groups
        };
        self.jobs.iter().map(of).collect()
    }

    /// The names that `needs` can have for jobs of which none runs: a job with all its cells, a called workflow with all its jobs.
    fn skipped_keys(&self) -> BTreeSet<String> {
        let mut all: BTreeMap<String, bool> = BTreeMap::new();
        for job in &self.jobs {
            let ends = job.key.match_indices(" / ").map(|(at, _)| at).chain([job.key.len()]);
            for end in ends {
                *all.entry(job.key[..end].to_string()).or_insert(true) &= job.condition == Tri::False;
            }
        }
        all.into_iter().filter(|(_, skipped)| *skipped).map(|(key, _)| key).collect()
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
        // the called files that read the ref: what they give is worked out from it
        let mut speaking: Vec<String> = Vec::new();
        let mut replaced: BTreeMap<String, Vec<String>> = BTreeMap::new();
        // how many jobs wait for a job: each of them waits for all the jobs that come in its place
        let mut waiting: BTreeMap<String, usize> = BTreeMap::new();
        for need in self.jobs.iter().flat_map(|job| &job.needs) {
            *waiting.entry(need.clone()).or_default() += 1;
        }
        for job in std::mem::take(&mut self.jobs) {
            let Some(path) = job.reusable.clone() else {
                jobs.push(job);
                continue;
            };
            let relative = Path::new(path.trim_start_matches("./"));
            let inside = relative.components().all(|c| matches!(c, Component::Normal(_)));
            let mut open_inputs: Vec<String> = Vec::new();
            let read_it = if inside {
                let mut facts = options.facts.without("inputs");
                give_inputs(&job.call.step, &job.known.0, &mut facts);
                // an input that is worked out is known in the called file: only one that is not is still open
                open_inputs = job.gives_of_ref.iter().filter(|name| facts.get(&format!("inputs.{name}")).is_unknown()).cloned().collect();
                let called = Options { root: options.root.clone(), facts };
                read_path(&root.join(relative), &called, false)
            } else {
                Err(format!("{path}: a called workflow must be a file inside the checkout"))
            };
            // GitHub refuses a file without a job; taken for one with nothing to do, what waits for it would start
            let read_it = read_it.and_then(|called| if called.defined_jobs == 0 { Err(format!("{path}: a workflow has one job or more")) } else { Ok(called) });
            let mut called = match read_it {
                Ok(called) => called,
                Err(why) => {
                    self.diagnostics.push(format!("{}: {why}", job.id));
                    jobs.push(job);
                    continue;
                }
            };
            called.include_called_at(options, depth + 1);
            called.settle();
            if called.jobs.iter().any(|inner| inner.speaks_of_ref) {
                speaking.push(job.key.clone());
            }
            if jobs.len() + called.jobs.len() > MOST_EXPANDED {
                self.diagnostics
                    .push(format!("{}: the called workflow would make more than {MOST_EXPANDED} jobs", job.id));
                jobs.push(job);
                continue;
            }
            let named = |names: &[String]| size_of_names(names) + names.len() * (job.id.len() + 3);
            let ids: Vec<String> = called.jobs.iter().map(|inner| format!("{} / {}", job.id, inner.id)).collect();
            let first = called.jobs.iter().filter(|inner| inner.needs.is_empty()).count();
            let waits = job.needs.iter().map(|need| replaced.get(need).map_or(size_of::<String>() + need.len(), |ids| size_of_names(ids))).sum::<usize>();
            let outer = if job.name.is_empty() { job.key.clone() } else { job.name.clone() };
            // what each called job gets of this one
            let handed = outer.len() + job.key.len() + size_of_names(&job.asks) + size_of_names(&job.asks_of_ref);
            let names = called.jobs.iter().map(|inner| named(&inner.needs)).sum::<usize>()
                + called.jobs.len().saturating_mul(handed)
                + first.saturating_mul(waits)
                + size_of_names(&ids).saturating_mul(1 + waiting.get(&job.id).copied().unwrap_or(0));
            let weight = self.weight.saturating_add(called.weight).saturating_add(names);
            if weight > MOST_BYTES {
                self.diagnostics.push(format!("{}: the called workflow would make this one too large", job.id));
                jobs.push(job);
                continue;
            }
            self.weight = weight;
            for need in job.needs.iter().filter(|need| !replaced.contains_key(*need)) {
                *waiting.entry(need.clone()).or_default() += first;
            }
            for (mut inner, id) in called.jobs.into_iter().zip(ids.iter().cloned()) {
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
                // it is answered with the names of its own file, which are gone now
                inner.condition_text = String::new();
                inner.conditional = inner.conditional || job.conditional;
                let given = inner.asks.iter().filter(|name| name.to_ascii_lowercase().strip_prefix("inputs.").is_some_and(|name| open_inputs.iter().any(|given| given == name)));
                let given: Vec<String> = given.cloned().collect();
                inner.asks_of_ref.extend(given.into_iter().chain(job.asks_of_ref.iter().cloned()));
                inner.asks.extend(job.asks.iter().cloned());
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
            job.ask_outputs_of(&speaking);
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
