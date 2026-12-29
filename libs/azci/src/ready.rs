//! What a job needs besides its programs: the artifacts of other jobs, the network, secrets and the context of the run.
//!
//! `check` says whether the programs of a job have tools. That is not enough to start the job alone: a job that downloads
//! the tree another job made fails at once when that job did not run, and so does a job that reads an input of the
//! dispatch, a secret that is not given, or a site that cannot be reached. This module finds those needs in the workflow
//! file and its scripts, and says for every job one of:
//!
//! - `ready`: nothing else is needed;
//! - `ready after <job>`: the job takes an artifact or an output of that job;
//! - `needs network`: a step downloads or publishes something (curl, pip install, git clone, cargo vendor, ...);
//! - `needs secret X`: the name of a secret a step reads (never its value);
//! - `needs context Y`: a value of the run that AzCI does not give (`github.event.inputs.x`, `$GITHUB_STEP_SUMMARY`,
//!   an input nobody passes).
//!
//! The reading is of the text of the file: what a script does that the reader cannot see (a Python program that opens a
//! socket) is not found. `cargo build` and `cargo test` are not counted as network: the registry comes from the cargo home
//! of the node.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Value};

use crate::{
    expr::{self, Context, Tri, Value as Expr},
    github, inventory,
    shell::{program_base, Command, Kind},
    workflow::{self, Job, LocalAction, What, Workflow},
};

/// A variable that starts with one of these is set by GitHub alone, unless a step finds it here ([`provided`]).
static GITHUB_PREFIXES: [&str; 2] = ["GITHUB_", "RUNNER_"];
/// The names that start a `${{ }}` reference a node does not know, and what the reference asks of the run: `classify` answers
/// for these. `env`, `matrix`, `runner`, `steps` and `job` are the job's own, and `needs` is the output of another job.
static REFERENCE_MARKERS: [(&str, &str); 4] = [("secrets", "secret"), ("inputs", "context"), ("vars", "context"), ("github", "context")];
/// What a run of a node is taken to be: a push, which has no event inputs. A job that reads
/// `github.event.inputs.x` finds it empty, as it does on GitHub for a push.
pub const ASSUMES: &str = "the run is a push: github.event_name is push and github.event.inputs.* are empty";

/// What a run is taken to be, as the end of the sentence "A run is judged as ...": a push, unless the reader was told an
/// event (`--event`, `--input`).
pub fn judged_as(facts: &Context) -> String {
    match crate::event::describe(facts) {
        Some(run) => format!(
            "{run}: github.event_name and the inputs are those of the run; an input that was not given has the default of the file"
        ),
        None => ASSUMES.trim_start_matches("the run is ").to_string(),
    }
}
/// Local actions are opened this deep.
const DEEPEST_ACTION: usize = 5;
/// More needs than this are not kept.
pub const MOST_DEMANDS: usize = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Ask {
    /// `actions/download-artifact`: the name or a pattern of names, `*` for all.
    Artifact,
    /// `${{ needs.<job>.outputs.x }}`: the key of the job.
    Output,
    Network,
    Secret,
    Context,
}

/// One need of a step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Demand {
    /// The key of the job in the file.
    pub job: String,
    pub step: Option<usize>,
    pub kind: Ask,
    pub what: String,
}

/// What a job's steps see: the platform, the matrix cell, and the inputs of the local action being read.
#[derive(Clone, Debug, Default)]
pub struct Scope {
    os: Option<&'static str>,
    arch: Option<&'static str>,
    matrix: Vec<(String, String)>,
    inputs: Vec<BTreeMap<String, String>>,
    /// What an earlier step of the job gave, as `steps.<id>.outputs.<name>`: the cache steps answer `cache-hit` with `false`,
    /// because nothing is restored here.
    outputs: Vec<(String, String)>,
    /// What the workflow was read for (`--event`): the event and the inputs. `None`: a push, as `ASSUMES` says.
    run: Option<Context>,
}

impl Scope {
    pub fn of(job: &Job) -> Scope {
        Scope {
            os: job.platform.runner_os(),
            arch: job.platform.runner_arch(),
            matrix: job.matrix.clone(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            run: None,
        }
    }

    /// The scope of a job of `workflow`: the run the file was read for, when the reader was told one.
    pub fn of_in(workflow: &Workflow, job: &Job) -> Scope {
        let mut scope = Scope::of(job);
        if let Expr::Text(_) = workflow.facts.get("github.event_name") {
            // the inputs of a job of a called workflow are what its caller gives, which is not known here
            scope.run = Some(if job.id.contains(" / ") { workflow.facts.without("inputs") } else { workflow.facts.clone() });
        }
        scope
    }

    /// The step `id` gave `name` the value `value`, for the steps after it.
    pub fn set_output(&mut self, id: &str, name: &str, value: &str) {
        self.outputs.push((format!("steps.{id}.outputs.{name}"), value.to_string()));
    }

    /// Enters a local action with the inputs it sees.
    pub fn push(&mut self, inputs: BTreeMap<String, String>) {
        self.inputs.push(inputs);
    }

    pub fn pop(&mut self) {
        self.inputs.pop();
    }

    pub fn depth(&self) -> usize {
        self.inputs.len()
    }

    /// Whether this variable is about the event or the ref of the run, and the run does not know it: a script would read an empty text.
    fn lacks(&self, variable: &str) -> bool {
        static OF_THE_RUN: [&str; 5] = ["GITHUB_EVENT_NAME", "GITHUB_REF_NAME", "GITHUB_REF_TYPE", "GITHUB_BASE_REF", "GITHUB_HEAD_REF"];
        let name = variable.trim_start_matches("GITHUB_").to_ascii_lowercase();
        OF_THE_RUN.contains(&variable) && self.run.as_ref().is_some_and(|run| run.get(&format!("github.{name}")).is_unknown())
    }

    /// The variables of GitHub in a script that a step of this run does not find.
    pub fn missing_variables(&self, script: &str) -> Vec<String> {
        variables_in(script).into_iter().filter(|name| self.lacks(name) || !provided(name)).collect()
    }

    fn context(&self) -> Context {
        let mut context = match &self.run {
            Some(run) => run.clone(),
            None => {
                let mut context = Context::new();
                context.set("github.event_name", Expr::Text("push".to_string()));
                context.set_null_under("github.event.inputs");
                context
            }
        };
        if let Some(os) = self.os {
            context.set("runner.os", Expr::Text(os.to_string()));
        }
        if let Some(arch) = self.arch {
            context.set("runner.arch", Expr::Text(arch.to_string()));
        }
        if !self.matrix.is_empty() {
            let cell: Vec<(String, serde_yaml::Value)> =
                self.matrix.iter().map(|(k, v)| (k.clone(), serde_yaml::Value::String(v.clone()))).collect();
            context.set_matrix(&cell);
        }
        if let Some(inputs) = self.inputs.last() {
            for (name, value) in inputs {
                context.set(&format!("inputs.{name}"), Expr::Text(value.clone()));
            }
        }
        for (name, value) in &self.outputs {
            context.set(name, Expr::Text(value.clone()));
        }
        context
    }

    /// Whether a script of an opened action is for another system than the one of this job (`if: runner.os == 'macOS'`). Everything else in an `if:`
    /// is known when the action runs, and stays unknown here.
    pub fn is_for_another_system(&self, step: &workflow::Step) -> bool {
        let mut context = Context::new();
        if let Some(os) = self.os {
            context.set("runner.os", Expr::Text(os.to_string()));
        }
        // the job fetches the actions that the steps use, whatever their `if:` says
        matches!(step.what, What::Run { .. }) && step.condition_source.as_ref().is_some_and(|source| expr::condition(source, &context) == Tri::False)
    }

    /// The text with the `${{ }}` that are known put in; the others stay as written.
    pub fn fill(&self, text: &str) -> String {
        if !text.contains("${{") {
            return text.to_string();
        }
        expr::fill(text, &self.context())
    }

    /// The `with` of a step, filled. What would make it longer than a text may be stays as written.
    pub fn fill_all(&self, with: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        let mut size = 0;
        let mut one = |text: &String| {
            let filled = if size > expr::LONGEST_MADE { text.clone() } else { self.fill(text) };
            size += filled.len();
            filled
        };
        with.iter().map(|(name, text)| (name.clone(), one(text))).collect()
    }

    /// The bytes that a copy of it takes.
    pub(crate) fn size(&self) -> usize {
        let texts = |(name, text): (&String, &String)| 64 + name.len() + text.len();
        let pairs = |list: &[(String, String)]| list.iter().map(|(name, text)| texts((name, text))).sum::<usize>();
        pairs(&self.matrix) + pairs(&self.outputs) + self.inputs.iter().flatten().map(texts).sum::<usize>() + self.run.as_ref().map_or(0, Context::size)
    }

    /// The inputs a local action gets from the step that uses it.
    pub fn bind(&self, action: &LocalAction, with: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        workflow::bind_inputs(action, &self.fill_all(with))
    }
}

/// What a name in `${{ }}` asks of the run, if it is not something the job has itself. `None` for what is known: `env`,
/// `matrix`, `runner`, `steps` (an earlier step of the job), the repository, the commit and the ref.
pub fn classify(reference: &str) -> Option<(Ask, String)> {
    let mut parts = reference.split('.');
    let first = parts.next().unwrap_or("").to_ascii_lowercase();
    let marker = REFERENCE_MARKERS.iter().find(|(name, _)| *name == first).map(|(_, kind)| *kind);
    match (first.as_str(), marker) {
        // `needs` alone (`toJSON(needs)`) reads the result of every job in the list `needs:`
        ("needs", _) => match parts.next() {
            None => Some((Ask::Output, "*".to_string())),
            Some(job) => (!job.is_empty()).then(|| (Ask::Output, job.to_string())),
        },
        ("github", _) => {
            let second = parts.next().unwrap_or("").to_ascii_lowercase();
            if second == "token" {
                return Some((Ask::Secret, crate::action_context::TOKEN.to_string()));
            }
            let known = github::KNOWN.contains(&second.as_str()) && parts.next().is_none();
            (!known).then(|| (Ask::Context, reference.to_string()))
        }
        (_, Some("secret")) => parts.next().filter(|n| !n.is_empty()).map(|name| (Ask::Secret, name.to_string())),
        (_, Some(_)) => Some((Ask::Context, reference.to_string())),
        _ => None,
    }
}

/// The needs in the `${{ }}` of a text. A part that the scope can work out asks nothing: `a == 'x' && github.run_id || ''` is
/// empty when `a` is empty, and does not read the run.
pub fn demands_of_text(scope: &Scope, job: &str, step: Option<usize>, text: &str) -> Vec<Demand> {
    let context = scope.context();
    let mut out: Vec<Demand> = Vec::new();
    for part in expr::parts(text) {
        if !expr::evaluate(&part, &context).is_unknown() {
            continue;
        }
        for reference in expr::references(&part) {
            if !context.get(&reference).is_unknown() {
                continue;
            }
            if let Some((kind, what)) = classify(&reference) {
                let demand = Demand { job: job.to_string(), step, kind, what };
                if !out.contains(&demand) {
                    out.push(demand);
                }
            }
        }
    }
    out
}

/// Whether a step finds this variable of GitHub on a node of AzCI (`github.rs`). Another `GITHUB_*` or `RUNNER_*` is context.
fn provided(name: &str) -> bool {
    github::KNOWN_VARIABLES.contains(&name) || name.strip_prefix("GITHUB_").is_some_and(|field| github::KNOWN.contains(&field.to_ascii_lowercase().as_str()))
}

/// The `$GITHUB_*` and `$RUNNER_*` variables a script reads. A variable with a default (`${GITHUB_ACTIONS:-}`) is not a need.
fn variables_in(script: &str) -> Vec<String> {
    let chars: Vec<char> = script.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        if chars[at] != '$' {
            at += 1;
            continue;
        }
        let braces = chars.get(at + 1) == Some(&'{');
        let start = at + if braces { 2 } else { 1 };
        let mut end = start;
        while end < chars.len() && (chars[end].is_ascii_uppercase() || chars[end].is_ascii_digit() || chars[end] == '_') {
            end += 1;
        }
        let name: String = chars[start..end].iter().collect();
        let plain = !braces || chars.get(end) == Some(&'}');
        at = end.max(at + 1);
        let github = GITHUB_PREFIXES.iter().any(|prefix| name.starts_with(prefix));
        if github && plain && !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// The options that take the next word, in front of the word that names a command.
static OPTIONS_WITH_VALUE: [&str; 5] = ["-C", "-c", "--git-dir", "--work-tree", "--prefix"];

/// The word that says what a command does: the first that is not an option.
fn first_word<'a>(args: &[&'a str]) -> Option<&'a str> {
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        if OPTIONS_WITH_VALUE.contains(arg) {
            it.next();
        } else if !arg.starts_with('-') {
            return Some(*arg);
        }
    }
    None
}

/// Programs that reach out over the network whatever they are asked to do.
static NETWORK_ALWAYS: [&str; 23] = [
    "curl", "wget", "ssh", "scp", "sftp", "rsync", "ftp", "nc", "ncat", "telnet", "ping", "dig", "nslookup", "gh", "aws", "gcloud", "az",
    "skopeo", "crane", "aria2c", "npx", "bunx", "pnpx",
];
/// Programs that reach out for some of their commands: the words that name such a command. The word is the first one that is not
/// an option, and for cargo the word `cargo_subcommand` finds.
static NETWORK_WORDS: [(&[&str], &[&str]); 7] = [
    (&["pip", "pip3", "pipx", "uv", "poetry", "conda", "mamba"], &["install", "download", "add", "sync", "update", "upgrade", "lock", "wheel"]),
    (
        &["npm", "yarn", "pnpm", "bun"],
        &["install", "i", "ci", "add", "publish", "update", "up", "upgrade", "view", "info", "audit", "login", "whoami", "dlx", "exec", "create"],
    ),
    // git: what a step asks for is read here
    (&["git"], &["clone", "fetch", "pull", "push", "ls-remote"]),
    (
        &["cargo"],
        &["fetch", "install", "publish", "search", "login", "logout", "owner", "yank", "update", "add", "vendor", "generate-lockfile"],
    ),
    (&["apt-get", "apt"], &["update", "install", "upgrade", "dist-upgrade", "download", "source"]),
    (&["go"], &["get", "install", "mod", "work"]),
    (&["docker", "podman"], &["pull", "push", "login"]),
];

/// What a command needs the network for, in a few words, or `None`.
pub fn network_of(command: &Command) -> Option<String> {
    if command.kind != Kind::Program {
        return None;
    }
    let program = program_base(&command.program);
    let args: Vec<&str> = command.args.iter().map(String::as_str).collect();
    let has = |words: &[&str]| args.iter().any(|a| words.contains(a));
    let named = |sub: &str| Some(format!("{program} {sub}"));
    if NETWORK_ALWAYS.contains(&program) {
        return Some(program.to_string());
    }
    let words = |name: &str| NETWORK_WORDS.iter().find(|(names, _)| names.contains(&name)).map(|(_, words)| *words);
    match program {
        p if p.starts_with("python") => {
            let module = args.windows(2).find(|w| w[0] == "-m").map(|w| w[1])?;
            let rest: Vec<&str> = args.iter().copied().skip_while(|a| *a != module).skip(1).collect();
            let sub = first_word(&rest)?;
            (matches!(module, "pip" | "ensurepip") && matches!(sub, "install" | "download" | "wheel")).then(|| format!("pip {sub}"))
        }
        "git" => {
            let sub = first_word(&args)?;
            match sub {
                _ if words("git")?.contains(&sub) => named(sub),
                "submodule" if has(&["update", "sync"]) => named("submodule update"),
                "lfs" if has(&["pull", "fetch", "push"]) => named("lfs"),
                "remote" if has(&["update"]) => named("remote update"),
                _ => None,
            }
        }
        "cargo" => {
            let sub = inventory::cargo_subcommand(command)?;
            words("cargo")?.contains(&sub).then(|| format!("cargo {sub}"))
        }
        "rustup" => {
            let sub = first_word(&args)?;
            let adds = has(&["add", "install", "update"]);
            (matches!(sub, "update" | "install" | "self") || (matches!(sub, "toolchain" | "target" | "component") && adds))
                .then(|| format!("rustup {sub}"))
        }
        _ => {
            let sub = first_word(&args)?;
            words(program)?.contains(&sub).then(|| format!("{program} {sub}"))
        }
    }
}

/// What an action from outside needs, from its `with`: the artifacts it downloads, the repository it clones.
pub fn action_demands(job: &str, step: Option<usize>, action: &str, with: &BTreeMap<String, String>) -> Vec<Demand> {
    let mut out = Vec::new();
    let mut add = |kind: Ask, what: String| out.push(Demand { job: job.to_string(), step, kind, what });
    if action.contains("download-artifact") {
        let other_run = ["run-id", "repository", "github-token"].iter().any(|k| with.get(*k).is_some_and(|v| !v.is_empty()));
        let name = with.get("name").or_else(|| with.get("pattern")).map_or("*", String::as_str);
        if other_run {
            add(Ask::Context, format!("artifact {name} of another run"));
        } else {
            add(Ask::Artifact, name.to_string());
        }
    }
    if action.starts_with("actions/checkout") {
        if let Some(repository) = with.get("repository").filter(|r| !r.is_empty()) {
            add(Ask::Network, format!("checkout of {repository}"));
        }
        if with.get("submodules").is_some_and(|v| v != "false" && !v.is_empty()) {
            add(Ask::Network, "checkout of the submodules".to_string());
        }
    }
    out
}

/// The artifacts a workflow's jobs upload: the key of the job and the name, which holds `*` for a part that is not known.
pub fn uploads(workflow: &Workflow) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for job in &workflow.jobs {
        let mut scope = Scope::of_in(workflow, job);
        each_upload(workflow, &job.steps, &mut scope, &mut |scope, with| out.push((job.key.clone(), upload_name(scope, with))));
    }
    out.sort();
    out.dedup();
    out
}

/// An artifact that a job of the file makes: which one, its name, and its files as the workflow names them.
pub struct Made {
    pub maker: String,
    name: String,
    files: Vec<String>,
}

impl Made {
    /// Whether it is the artifact `name` and holds the program.
    pub fn holds(&self, name: &str, program: &str) -> bool {
        let by_name = glob(&self.name, name) || glob(name, &self.name);
        by_name && self.files.iter().any(|file| file.trim_end_matches(".exe").rsplit('/').next() == Some(program))
    }
}

pub fn made(workflow: &Workflow) -> Vec<Made> {
    let mut out = Vec::new();
    for maker in &workflow.jobs {
        let mut scope = Scope::of_in(workflow, maker);
        each_upload(workflow, &maker.steps, &mut scope, &mut |scope, with| {
            let files = with.get("path").map(|text| scope.fill(text)).unwrap_or_default();
            let files = files.lines().map(|line| line.trim().to_string()).filter(|line| !line.is_empty() && !line.starts_with('!')).collect();
            out.push(Made { maker: maker.key.clone(), name: upload_name(scope, with), files });
        });
    }
    out
}

fn upload_name(scope: &Scope, with: &BTreeMap<String, String>) -> String {
    wildcard(&scope.fill(with.get("name").map_or("artifact", String::as_str)))
}

/// Calls `on` for every upload of an artifact in `steps`, also in those of local actions.
fn each_upload(workflow: &Workflow, steps: &[workflow::Step], scope: &mut Scope, on: &mut dyn FnMut(&Scope, &BTreeMap<String, String>)) {
    for step in steps {
        if step.condition == Tri::False {
            continue;
        }
        let What::Uses { action, with, .. } = &step.what else { continue };
        if action.contains("upload-artifact") {
            on(scope, with);
        } else if let Some(local) = action.starts_with("./").then(|| workflow.action(action)).flatten() {
            if scope.depth() < DEEPEST_ACTION {
                let inputs = scope.bind(local, with);
                scope.push(inputs);
                each_upload(workflow, &local.steps, scope, on);
                scope.pop();
            }
        }
    }
}

/// A name with every `${{ }}` that is left turned into `*`.
fn wildcard(name: &str) -> String {
    let mut out = String::new();
    let mut rest = name;
    while let Some(start) = rest.find("${{") {
        out.push_str(&rest[..start]);
        out.push('*');
        match rest[start..].find("}}") {
            Some(end) => rest = &rest[start + end + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// Whether `text` fits `pattern`, where `*` stands for any text.
pub fn glob(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == text;
    }
    let mut rest = text;
    for (index, part) in parts.iter().enumerate() {
        if index == 0 {
            match rest.strip_prefix(part) {
                Some(after) => rest = after,
                None => return false,
            }
        } else if index == parts.len() - 1 {
            return rest.ends_with(part);
        } else {
            match rest.find(part) {
                Some(at) => rest = &rest[at + part.len()..],
                None => return false,
            }
        }
    }
    true
}

/// What a job needs besides its programs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Readiness {
    /// The keys of the jobs whose artifacts or outputs it takes.
    pub after: BTreeSet<String>,
    pub network: BTreeSet<String>,
    pub secrets: BTreeSet<String>,
    pub context: BTreeSet<String>,
}

impl Readiness {
    /// Nothing else is needed.
    pub fn ready(&self) -> bool {
        self.after.is_empty() && self.network.is_empty() && self.secrets.is_empty() && self.context.is_empty()
    }

    /// `ready`, `ready after a, b`, or what is needed.
    pub fn label(&self) -> String {
        if self.ready() {
            return "ready".to_string();
        }
        if self.network.is_empty() && self.secrets.is_empty() && self.context.is_empty() {
            return format!("ready after {}", join(&self.after));
        }
        let mut parts = Vec::new();
        if !self.network.is_empty() {
            parts.push(format!("needs network ({})", join(&self.network)));
        }
        if !self.secrets.is_empty() {
            parts.push(format!("needs secret {}", join(&self.secrets)));
        }
        if !self.context.is_empty() {
            parts.push(format!("needs context {}", join(&self.context)));
        }
        if !self.after.is_empty() {
            parts.push(format!("after {}", join(&self.after)));
        }
        parts.join("; ")
    }

    /// The group the job is counted in: what holds it up most.
    pub fn group(&self) -> &'static str {
        if !self.context.is_empty() {
            "needs context"
        } else if !self.secrets.is_empty() {
            "needs secret"
        } else if !self.network.is_empty() {
            "needs network"
        } else if !self.after.is_empty() {
            "ready after"
        } else {
            "ready"
        }
    }

    pub fn json(&self) -> Value {
        json!({
            "ready": self.ready(),
            "state": self.label(),
            "after": self.after,
            "network": self.network,
            "secrets": self.secrets,
            "context": self.context,
        })
    }
}

fn join(set: &BTreeSet<String>) -> String {
    set.iter().cloned().collect::<Vec<_>>().join(", ")
}

/// The keys of the jobs that `job` waits for, through every `needs`.
pub fn needs_closure(workflow: &Workflow, key: &str) -> BTreeSet<String> {
    let by_id: BTreeMap<&str, &Job> = workflow.jobs.iter().map(|j| (j.id.as_str(), j)).collect();
    let mut keys = BTreeSet::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut work: Vec<&str> = workflow.jobs.iter().filter(|j| j.key == key).map(|j| j.id.as_str()).collect();
    while let Some(id) = work.pop() {
        let Some(job) = by_id.get(id) else { continue };
        for need in &job.needs {
            if seen.insert(need.as_str()) {
                if let Some(found) = by_id.get(need.as_str()) {
                    keys.insert(found.key.clone());
                }
                work.push(need.as_str());
            }
        }
    }
    keys
}

/// The keys of the jobs in the `needs:` of a job.
fn direct_needs(workflow: &Workflow, key: &str) -> BTreeSet<String> {
    let by_id: BTreeMap<&str, &Job> = workflow.jobs.iter().map(|j| (j.id.as_str(), j)).collect();
    let mut keys = BTreeSet::new();
    for job in workflow.jobs.iter().filter(|j| j.key == key) {
        for need in &job.needs {
            if let Some(found) = by_id.get(need.as_str()).filter(|f| f.key != key) {
                keys.insert(found.key.clone());
            }
        }
    }
    keys
}

/// The key of the job a `needs.<name>` means, as seen from the job `from`: a job of a called workflow is `outer / name`.
fn job_named(workflow: &Workflow, from: &str, name: &str) -> Option<String> {
    let prefix = from.rsplit_once(" / ").map_or("", |(outer, _)| outer);
    let wanted = if prefix.is_empty() { name.to_string() } else { format!("{prefix} / {name}") };
    workflow.jobs.iter().find(|j| j.key == wanted || j.key == name).map(|j| j.key.clone())
}

/// What every job needs, by the key of the job.
pub fn judge(workflow: &Workflow, demands: &[Demand]) -> BTreeMap<String, Readiness> {
    let mut out: BTreeMap<String, Readiness> = workflow.jobs.iter().map(|j| (j.key.clone(), Readiness::default())).collect();
    let uploads = uploads(workflow);
    for demand in demands {
        let entry = out.entry(demand.job.clone()).or_default();
        match demand.kind {
            Ask::Network => {
                entry.network.insert(demand.what.clone());
            }
            Ask::Secret => {
                entry.secrets.insert(demand.what.clone());
            }
            Ask::Context => {
                entry.context.insert(demand.what.clone());
            }
            Ask::Output if demand.what == "*" => {
                entry.after.extend(direct_needs(workflow, &demand.job));
            }
            Ask::Output => match job_named(workflow, &demand.job, &demand.what) {
                Some(key) if key != demand.job => {
                    entry.after.insert(key);
                }
                Some(_) => {}
                None => {
                    entry.context.insert(format!("needs.{}", demand.what));
                }
            },
            Ask::Artifact => {
                let closure = needs_closure(workflow, &demand.job);
                let all = demand.what == "*";
                let others = || uploads.iter().filter(|(maker, _)| *maker != demand.job);
                let by_name = |name: &str| glob(name, &demand.what) || glob(&demand.what, name);
                let mut makers: BTreeSet<String> = others()
                    .filter(|(maker, name)| if all { closure.contains(maker) } else { name.chars().any(|c| c != '*') && by_name(name) })
                    .map(|(maker, _)| maker.clone())
                    .collect();
                if makers.is_empty() && !all {
                    // a name made up when the job runs may be anything: it counts only when no other upload has the name
                    makers = others().filter(|(_, name)| name.chars().all(|c| c == '*') && by_name(name)).map(|(maker, _)| maker.clone()).collect();
                }
                if makers.is_empty() {
                    let what = if all { "the artifacts of the run".to_string() } else { format!("artifact {}", demand.what) };
                    entry.context.insert(format!("{what}: no job of this file makes it"));
                } else {
                    entry.after.extend(makers);
                }
            }
        }
    }
    out
}

#[cfg(test)]
#[path = "ready_test.rs"]
mod tests;
