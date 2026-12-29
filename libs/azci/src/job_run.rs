//! One job of a workflow, run through AzCI: `azci job <file.yml> <job> [--assume JOB=DIR]... [--collect DIR] [--native]`.
//!
//! The jobs this one waits for (`needs:`) are not run. They count as passed, and the report says so: "passed (assumed)". What an earlier job made for this one (an artifact) is taken from a folder: `--assume JOB=DIR` has one folder for
//! each artifact the job uploads, and a `download-artifact` step copies from there into its `path`. The folder can come from a
//! run of the job that makes it (`--collect DIR` keeps what its `upload-artifact` steps would send).
//!
//! The steps run one after the other, each in a shell of its own, with the `env` of the job and of the step and what the earlier
//! steps wrote to `GITHUB_ENV` and `GITHUB_PATH`. In a guest each step has a guest of its own on the folder the earlier ones left.
//! With `--native` they run on this machine in the current folder, which only a CI runner may do.
//!
//! Never run: a step that publishes (a release, a deploy, a signature, an upload to a registry or a cloud). It is left out with its cause, the
//! steps after it run, and the job ends as "partly" and not as passed (`end.rs`). The upload of an artifact goes into a folder with `--collect`.
//! A step of `actions/cache` restores and saves folders in the directory cache of this machine (`dircache`). A step that cannot run here is said,
//! with the reason; the result is then "blocked".

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    rc::Rc,
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use crate::{
    action_context::Places,
    disk_names::{self, DiskNames},
    docker_run,
    action_fetch, action_js, action_live, check, dircache,
    end::{self, Agreed, Basis, Cause, Full, Left, StepEnd, Verdict},
    export::{self, Unknown},
    metrics_cmd, metrics_flow,
    expr::Tri,
    follow::{self, StepLine},
    clock::seconds,
    job::{Code, Printed, Spec, State, Status, Store, LOST_AFTER_MS},
    ready::{self, Scope},
    repo_steps,
    said::{self, Heard},
    lanes::{LaneModel, Reason},
    native_linux,
    own_end::{BoxEnd, Limit, NoAnswer},
    own_lane,
    own_size::Size,
    package::{FromRegistry, Package},
    processor::{Emulation, Machine, Runs},
    runner, secrets,
    shell::{self, Shell},
    step_class::{self, Class, Context as ClassContext, PathState},
    standing::KeptFor,
    step_place::{self, Whose}, step_plan,
    stepwise::{tail_in, tail_of, Workspace},
    swallow,
    system::{signal_text, Ended, LIMIT_EXIT},
    tool_use,
    upload_paths::{self, Hidden, Seen},
    workaround,
    workflow::{self, Arch, Job, Step, What, Workflow},
};

/// The folder of the files this command writes in the folder the steps run in.
const WORK: &str = ".azci-job";
/// An artifact larger than this is not copied.
const MOST_ARTIFACT_BYTES: u64 = 4 << 30;
/// A longer list of the programs that a step did not find is not read.
const MOST_MISSING_BYTES: u64 = 1 << 20;
/// The limit of a step when the job names none: what GitHub gives a job.
pub(crate) const DEFAULT_LIMIT_S: u64 = 6 * 3600;
const MOST_LINE: usize = 200;
/// How deep a script of the checkout is read for a step that publishes.
const DEEPEST_SCRIPT: usize = 2;

// ---------------------------------------------------------------------------------------------------------------
// the plan: what each step of the job is, here

/// What a step is, and so what is done with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Run { script: String, interpreter: String, env: Vec<(String, String)>, dir: Option<String>, keep_going: bool },
    Download { name: Option<String>, pattern: Option<String>, path: String, merge: bool },
    /// `must`: a step that finds no file has failed (`if-no-files-found: error`).
    Upload { name: String, paths: Vec<String>, must: bool, hidden: Hidden },
    /// `actions/cache`: restore the folders, and save them when the job has passed. `left_out` paths were not below the job's folder.
    Cache { key: String, restore_keys: Vec<String>, paths: Vec<String>, restore: bool, save: bool, left_out: usize },
    Toolchain { command: String },
    /// `actions/checkout`; `sparse` are the paths of its `sparse-checkout`, none when it takes the whole tree. `whole`: with the history
    /// (`fetch-depth: 0`). `unknown` is a `ref` that only a run on GitHub knows.
    Checkout { sparse: Vec<String>, whole: bool, unknown: Option<String> },
    /// `actions/checkout` of another repository, or into a folder: fetched from GitHub without a login.
    CheckoutOther(repo_steps::Other),
    /// An action that sets a program up (`actions/setup-python`): its inputs, the tools of the store that stand in for it, and the version it asks
    /// for in words.
    StandIn { action: String, with: std::collections::BTreeMap<String, String>, tools: &'static [&'static str], asked: String },
    /// The workflow leaves it out, and why.
    Skip(String),
    /// azci does it in a way of its own that needs nothing here: why, and the outputs of the step.
    Own(String, Vec<(String, String)>),
    /// azci leaves it out, and what it saw.
    LeftOut(Cause, String),
    /// A step that writes to GitHub and nowhere else, the cause when it is left out, what it does, and whether it starts `gh`: it runs where azci
    /// answers for GitHub, and never elsewhere.
    Asks(Box<Act>, Cause, String, bool),
    /// A step that cannot run here, and the reason.
    NoRun(String),
    /// A step of a local action: its own steps follow.
    Opens(String),
    /// `azci cache step restore NAME ...`: the outputs of the step come from the step cache ahead of the first step.
    Restore { step: step_plan::StepSpec, id: Option<String> },
    /// `azci cache step save NAME`: the outputs are kept after the last step, when the job passed and the restore missed.
    SaveStep { name: String },
    /// An action that azci does not do itself: `action_live.rs` opens it when the step runs.
    Foreign,
    /// A JavaScript action, ready to start.
    Action(Box<action_js::Call>),
}

impl Act {
    /// The script of a step and its interpreter, also of one that writes to GitHub.
    pub(crate) fn script(&self) -> Option<(&str, &str)> {
        match self {
            Act::Run { script, interpreter, .. } => Some((script, interpreter)),
            Act::Asks(run, ..) => run.script(),
            _ => None,
        }
    }

    /// A step that changes what the job does when it is left out.
    pub(crate) fn matters(&self) -> bool {
        self.needs_run()
    }

    /// A step that is not done after one that failed.
    pub(crate) fn needs_run(&self) -> bool {
        matches!(self, Act::Run { .. } | Act::Asks(..) | Act::Download { .. } | Act::Toolchain { .. } | Act::CheckoutOther(_) | Act::Foreign | Act::Action(_))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planned {
    /// The place of the step in the list with the local actions opened, from 1.
    pub number: usize,
    pub label: String,
    /// The place among the steps of the job itself (for the workaround entries), `None` inside a local action.
    pub raw: Option<usize>,
    /// The step was left out or run because its `if` is not known.
    pub guess: bool,
    pub act: Act,
    /// The step of the file, which is read again when it runs.
    pub source: Option<Rc<Step>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The container of the job.
    pub image: Option<workflow::Image>,
    /// The architecture `RUNNER_ARCH` says in the steps.
    pub arch: Arch,
    pub job_env: Vec<(String, String)>,
    /// `env: AZCI_MEMORY` of the workflow or of the job, in megabytes.
    pub memory_mb: Option<u64>,
    pub steps: Vec<Planned>,
    /// Lines for what could not be resolved.
    pub unresolved: Vec<String>,
    /// What to do with a step whose `if` stays open while the job runs.
    pub unknown: Unknown,
    /// The checkout.
    pub root: PathBuf,
}

/// The command for the `shell:` of a step, with `{0}` for its script, else the word that names a shell that is not here. They are the ones
/// of GitHub: without a `shell:` a failure inside of a pipeline is let pass, with `shell: bash` it is not, and a command with `{0}` runs as
/// it stands there.
pub(crate) fn interpreter_of(shell: Option<&str>) -> Result<String, String> {
    let named = shell.map(str::trim);
    let known = match named {
        None => "bash -e {0}",
        Some("bash") => "bash --noprofile --norc -eo pipefail {0}",
        Some("sh") => "sh -e {0}",
        Some("python") => "python3 {0}",
        Some(own) => {
            let words: Vec<&str> = own.split_whitespace().collect();
            let program = match words[..] {
                ["bash" | "sh" | "python3", ..] => words[0],
                ["python", ..] => "python3",
                _ => return Err(own.to_string()),
            };
            // GitHub refuses a command that does not say where its script goes; a quoted word with spaces in it is not taken apart here
            if !words.contains(&"{0}") || own.contains(['\'', '"', '\\']) {
                return Err(own.to_string());
            }
            let plain = |word: &str| word == "{0}" || word.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-+_=/.,:@".contains(&byte));
            let rest = words[1..].iter().map(|word| if plain(word) { word.to_string() } else { shell::quote(word) });
            return Ok(std::iter::once(program.to_string()).chain(rest).collect::<Vec<_>>().join(" "));
        }
    };
    Ok(known.to_string())
}

/// `interpreter` for the script in the file `path`, which is a word of a shell.
pub(crate) fn started(interpreter: &str, path: &str) -> String {
    interpreter.replace("{0}", path)
}

/// A relative path without `..`, below the folder the job runs in.
pub(crate) fn plain_relative(path: &str) -> bool {
    let p = Path::new(path);
    !path.is_empty() && p.is_relative() && p.components().all(|c| matches!(c, std::path::Component::Normal(_) | std::path::Component::CurDir))
}

/// `*` in a pattern is any text. Nothing else is special.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let (pattern, text) = (pattern.as_bytes(), text.as_bytes());
    let (mut at, mut here) = (0, 0);
    // the last star, and where the text goes on behind what it stands for: only that one is tried again, so a pattern of many stars ends too
    let mut star: Option<(usize, usize)> = None;
    while here < text.len() {
        match (pattern.get(at), star) {
            (Some(b'*'), _) => {
                star = Some((at + 1, here));
                at += 1;
            }
            (Some(letter), _) if *letter == text[here] => (at, here) = (at + 1, here + 1),
            (_, Some((behind, from))) => {
                star = Some((behind, from + 1));
                (at, here) = (behind, from + 1);
            }
            (_, None) => return false,
        }
    }
    pattern[at..].iter().all(|letter| *letter == b'*')
}

/// `owner/name` of the checkout, when its origin is on github.com.
fn own_name(root: &Path) -> Option<String> {
    crate::github::origin(root)?.strip_prefix("github.com/").map(str::to_string)
}

/// What a script sends out.
#[derive(Clone)]
struct Sends {
    /// The first command that does.
    why: String,
    /// Each of them sends it to GitHub, where azci answers.
    github: bool,
    /// A command of the script, or of one that it starts, is `gh`.
    gh: bool,
    /// The script does something else besides, which does not run either when it is left out.
    more: bool,
}

impl Sends {
    /// The cause when the step is left out, and what azci saw.
    fn left_out(&self) -> (Cause, String) {
        match (self.more, self.github) {
            (true, _) => (Cause::SendsAndMore, format!("{}; what else the step does did not run either", self.why)),
            (false, true) => (Cause::NoAnswerHere, self.why.clone()),
            (false, false) => (Cause::Publishes, self.why.clone()),
        }
    }
}

/// The text of a script of the checkout, also behind a link that stays in it. A step before can have left a link to any file of this
/// machine: that one is not read, as the guest does not read it either.
fn script_below(root: &Path, path: &str) -> Option<String> {
    crate::step_read::text_inside(root, path, shell::LARGEST_SCRIPT as u64)
}

/// What the script does that a command starts.
#[derive(Clone)]
enum Started {
    /// The command starts none, the checkout does not have it, or scripts start scripts too deep.
    NoScript,
    SendsNothing,
    Sends(Sends),
}

/// Reads the script that a command starts: `bash -o pipefail x.sh`, `bash -c TEXT`, `./x.sh`. One that is read in (`. x.sh`) is left out: it can be a list of
/// functions of which nobody calls the one that publishes.
fn sent_by(root: &Path, command: &shell::Command, kind: Shell, depth: usize, known: &mut HashMap<shell::Reading, Started>) -> Started {
    if command.kind != shell::Kind::Program || depth >= DEEPEST_SCRIPT {
        return Started::NoScript;
    }
    let (file, shell) = match command.script() {
        shell::Script::Text(text) => return sends_of(root, &text, Shell::Bash, depth + 1, known).map_or(Started::SendsNothing, Started::Sends),
        shell::Script::File(file) => (file, Shell::Bash),
        // a file `gh` of the checkout is not the program `gh`
        shell::Script::NoShell if command.program.contains('/') => (command.program.as_str(), kind),
        shell::Script::NoShell | shell::Script::Input => return Started::NoScript,
    };
    let reading = (file.to_string(), depth, shell);
    if let Some(found) = known.get(&reading) {
        return found.clone();
    }
    let text = if plain_relative(file) { script_below(root, file) } else { None };
    let found = match text {
        None => Started::NoScript,
        Some(text) => match sends_of(root, &text, shell, depth + 1, known) {
            None => Started::SendsNothing,
            Some(sends) => Started::Sends(Sends { why: format!("{file}: {}", sends.why), ..sends }),
        },
    };
    known.insert(reading, found.clone());
    found
}

/// What a script sends out, with the scripts of the checkout that it starts.
fn publishers_in(root: &Path, script: &str, kind: Shell) -> Option<Sends> {
    sends_of(root, script, kind, 0, &mut HashMap::new())
}

fn sends_of(root: &Path, script: &str, kind: Shell, depth: usize, known: &mut HashMap<shell::Reading, Started>) -> Option<Sends> {
    let functions = step_class::functions_of(script);
    let path_state = |p: &str| if script_below(root, p).is_some() { PathState::Script } else { PathState::Missing };
    let read_text = |p: &str| script_below(root, p);
    let earlier: Vec<(usize, String, Option<Class>)> = Vec::new();
    let cx = ClassContext { path_state: &path_state, read_text: &read_text, earlier: &earlier, functions: &functions, artifacts: false, checkout: true };
    // the first command that sends to GitHub, and the first that sends elsewhere
    let (mut to_github, mut elsewhere): (Option<String>, Option<String>) = (None, None);
    let (mut gh, mut more) = (false, false);
    for command in shell::commands(script, kind) {
        gh |= shell::program_base(&command.program) == "gh";
        match sent_by(root, &command, kind, depth, known) {
            Started::NoScript => {}
            // it does something else
            Started::SendsNothing => {
                more = true;
                continue;
            }
            Started::Sends(sends) => {
                gh |= sends.gh;
                more |= sends.more;
                let first = if sends.github { &mut to_github } else { &mut elsewhere };
                first.get_or_insert(sends.why);
                continue;
            }
        }
        match step_class::judge(&command, &cx) {
            Some(judgement) if judgement.class == Some(Class::Publisher) => {
                let why = format!("{}: {}", command.text(), judgement.why);
                let first = if crate::door_reach::is_github_call(&command, &|| own_name(root)) { &mut to_github } else { &mut elsewhere };
                first.get_or_insert(why);
            }
            Some(_) => more |= !step_class::is_shell_work(&command),
            None => more |= !functions.contains(&command.program) && !step_class::is_shell_work(&command),
        }
    }
    let github = elsewhere.is_none();
    elsewhere.or(to_github).map(|why| Sends { why, github, gh, more })
}

/// Whether a step of the plan calls GitHub, itself or in a script of the checkout that it starts.
fn asks_github(root: &Path, plan: &Plan) -> bool {
    plan.steps.iter().any(|step| matches!(step.act, Act::Asks(..)) || step.act.script().is_some_and(|(script, interpreter)| calls_github(root, script, kind_of(interpreter))))
}

fn calls_github(root: &Path, script: &str, kind: Shell) -> bool {
    let is = |command: &shell::Command| crate::door_reach::is_github_call(command, &|| own_name(root));
    shell::any_command(script, kind, DEEPEST_SCRIPT, &|file| if plain_relative(file) { script_below(root, file) } else { None }, &is)
}

/// The shell command that installs the toolchain a `rust-toolchain` step names, or why it cannot be said.
fn toolchain_command(version: &str, with: &std::collections::BTreeMap<String, String>) -> Result<String, String> {
    let plain = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ','));
    let toolchain = with.get("toolchain").map(String::as_str).unwrap_or(version);
    if !plain(toolchain) {
        return Err(format!("the toolchain {toolchain:?} is not a name"));
    }
    let mut command = format!("rustup toolchain install {toolchain} --profile minimal --no-self-update");
    for (input, flag) in [("components", "-c"), ("targets", "-t")] {
        for word in with.get(input).map(|t| t.split(',').map(str::trim).filter(|w| !w.is_empty()).collect::<Vec<_>>()).unwrap_or_default() {
            if !plain(word) {
                return Err(format!("the {input} {word:?} is not a name"));
            }
            command.push_str(&format!(" {flag} {word}"));
        }
    }
    command.push_str(&format!(" && rustup default {toolchain}"));
    Ok(command)
}

/// An `actions/cache` step: the key with its `hashFiles` worked out from the checkout, the restore keys and the paths below the
/// job's folder.
fn cache_act(action: &str, with: &std::collections::BTreeMap<String, String>, listing: &dircache::Listing) -> Act {
    let (restore, save) = match action.strip_prefix("actions/cache/") {
        None => (true, true),
        Some("restore") => (true, false),
        Some("save") => (false, true),
        Some(other) => return Act::NoRun(format!("the action actions/cache/{other} is not run here")),
    };
    let lines = |name: &str| -> Vec<String> {
        with.get(name)
            .map(|text| text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('!')).map(|l| listing.expand(l)).collect())
            .unwrap_or_default()
    };
    let key = with.get("key").map(|k| listing.expand(k.trim())).unwrap_or_default();
    if key.is_empty() || key.contains("${{") {
        return Act::Own(format!("the key of the cache is not known here: {key:?}"), dircache::outputs(&key, None));
    }
    let restore_keys: Vec<String> = lines("restore-keys").into_iter().filter(|k| !k.contains("${{")).collect();
    let all = lines("path");
    // a path of the home folder, of the system or with a pattern in it is not kept
    let inside = |p: &str| plain_relative(p) && !p.starts_with('~') && !p.contains(['*', '?', '[', '$']);
    let left_out = all.iter().filter(|p| !inside(p)).count();
    let paths: Vec<String> = all.into_iter().filter(|p| inside(p)).collect();
    if paths.is_empty() {
        return Act::Own("no path of the cache is a folder below the job's folder".to_string(), dircache::outputs(&key, None));
    }
    Act::Cache { key, restore_keys, paths, restore, save, left_out }
}

/// What a step that uses an action is.
fn uses_act(action: &str, version: &str, with: &std::collections::BTreeMap<String, String>, root: &Path, listing: &dircache::Listing) -> Act {
    let is = |name: &str| action == name || action.strip_prefix(name).is_some_and(|rest| rest.starts_with('/'));
    if is("actions/checkout") {
        let sparse = with.get("sparse-checkout").map(|t| t.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()).unwrap_or_default();
        return match repo_steps::asked(with, root) {
            Err(why) => Act::NoRun(why),
            Ok(repo_steps::Asked::Other(other)) => Act::CheckoutOther(other),
            Ok(repo_steps::Asked::Here(unknown)) => Act::Checkout { sparse, whole: with.get("fetch-depth").is_some_and(|depth| depth.trim() == "0"), unknown },
        };
    }
    if is("actions/download-artifact") {
        let path = with.get("path").cloned().unwrap_or_else(|| ".".to_string());
        if !plain_relative(&path) {
            return Act::NoRun(format!("the path {path:?} of the download is not a folder below the job's"));
        }
        // the step reads the artifacts of its own run and no others: with the same name it would give another file than the one that is asked for
        if let Some(run) = with.get("run-id").map(|run| run.trim()).filter(|run| !run.is_empty() && !run.contains("github.run_id")) {
            let artifact = with.get("name").or_else(|| with.get("pattern")).map_or("*", String::as_str);
            return Act::NoRun(format!("it asks for the artifact {artifact} of the run {run}, and azci gives a step the artifacts of its own run only"));
        }
        return Act::Download {
            name: with.get("name").cloned().filter(|n| !n.is_empty()),
            pattern: with.get("pattern").cloned().filter(|n| !n.is_empty()),
            path,
            merge: with.get("merge-multiple").is_some_and(|v| v == "true"),
        };
    }
    if is("actions/upload-artifact/merge") {
        return Act::NoRun("azci does not put artifacts together".to_string());
    }
    if is("actions/upload-artifact") {
        let paths = with.get("path").map(|p| p.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()).unwrap_or_default();
        let hidden = if with.get("include-hidden-files").is_some_and(|v| v == "true") { Hidden::Taken } else { Hidden::LeftOut };
        return Act::Upload { name: with.get("name").cloned().unwrap_or_else(|| "artifact".to_string()), paths, must: with.get("if-no-files-found").is_some_and(|v| v == "error"), hidden };
    }
    // the pages of a site are an artifact; where they go is the business of the run (`ci_pages.rs`)
    if is("actions/upload-pages-artifact") {
        let (name, paths) = crate::ci_pages::upload_of(with);
        return Act::Upload { name, paths, must: true, hidden: Hidden::Taken };
    }
    if is(crate::processor::ACTION) {
        return Act::Own("programs of other processors run by the emulator that this machine has".to_string(), Vec::new());
    }
    if is("actions/configure-pages") {
        return Act::Own("the address of the pages is the one that azproxy serves".to_string(), Vec::new());
    }
    if is("actions/cache") {
        return cache_act(action, with, listing);
    }
    if action.contains("rust-cache") {
        return Act::Own("the compile cache of azci keeps what rustc made".to_string(), vec![("cache-hit".to_string(), "false".to_string())]);
    }
    if is("dtolnay/rust-toolchain") || is("actions-rs/toolchain") {
        return match toolchain_command(version, with) {
            Ok(command) => Act::Toolchain { command },
            Err(why) => Act::NoRun(why),
        };
    }
    let tools = check::action_tools(action);
    if !tools.is_empty() {
        let versions = with.iter().filter(|(name, value)| name.ends_with("-version") && !value.trim().is_empty());
        let asked = versions.map(|(name, value)| format!("{name} {}", value.trim())).collect::<Vec<_>>().join(", ");
        return Act::StandIn { action: action.to_string(), with: with.clone(), tools, asked };
    }
    let judgement = step_class::judge_action(action);
    if judgement.class == Some(Class::Publisher) {
        let cause = if is(crate::ci_pages::DEPLOYS) {
            Cause::DeploysPages
        } else if is("docker/build-push-action") {
            // it builds the image too
            Cause::SendsAndMore
        } else {
            Cause::Publishes
        };
        return Act::LeftOut(cause, judgement.why);
    }
    match check::refusal_of_action(action) {
        Some(why) => Act::NoRun(format!("{action}: {why}")),
        None => Act::Foreign,
    }
}

/// The steps that send something out, also those that build it first: a forge would do both, so a job that has one is not given to it.
fn senders_of(plan: &Plan) -> Vec<String> {
    let sends = |act: &Act| match act {
        Act::LeftOut(cause, why) if cause.sends() => Some(why.clone()),
        Act::Asks(_, _, why, _) => Some(why.clone()),
        Act::LeftOut(..)
        | Act::Run { .. }
        | Act::Upload { .. }
        | Act::Download { .. }
        | Act::Cache { .. }
        | Act::Toolchain { .. }
        | Act::Checkout { .. }
        | Act::CheckoutOther(_)
        | Act::StandIn { .. }
        | Act::Skip(_)
        | Act::Own(..)
        | Act::NoRun(_)
        | Act::Opens(_)
        | Act::Restore { .. }
        | Act::SaveStep { .. }
        | Act::Foreign
        | Act::Action(_) => None,
    };
    plan.steps.iter().filter_map(|step| sends(&step.act).map(|why| format!("step {} {}: {why}", step.number, step.label))).collect()
}

/// Whether azci does the work of an action in its own way: no file of the action is read, by the job or by the check.
pub(crate) fn does_itself(action: &str) -> bool {
    let nothing = std::collections::BTreeMap::new();
    let act = uses_act(action, "", &nothing, Path::new("."), &dircache::Listing::new(Path::new(".")));
    matches!(act, Act::Checkout { .. } | Act::CheckoutOther(_) | Act::Upload { .. } | Act::Download { .. } | Act::Cache { .. } | Act::Own(..))
}

/// Whether azci opens the action and runs its code: it does not do it in its own way, and does not refuse it.
pub(crate) fn is_marketplace(action: &str) -> bool {
    let nothing = std::collections::BTreeMap::new();
    let own = ["actions/checkout", "actions/cache"].iter().any(|name| action == *name || action.strip_prefix(name).is_some_and(|rest| rest.starts_with('/')));
    !own && uses_act(action, "", &nothing, Path::new("."), &dircache::Listing::new(Path::new("."))) == Act::Foreign
}

/// The plan of a job. `root` is the checkout, where scripts are read to see whether a step publishes.
pub fn plan(workflow: &Workflow, job: &Job, unknown: Unknown, root: &Path) -> Result<Plan, String> {
    plan_with(workflow, job, unknown, &dircache::Listing::new(root))
}

/// The plan of a job, with the files of the checkout listed by the caller: the plans of the jobs of a run share the listing.
pub fn plan_with(workflow: &Workflow, job: &Job, unknown: Unknown, listing: &dircache::Listing) -> Result<Plan, String> {
    let root = listing.root();
    let flat = export::flat(workflow, job)?;
    // what is filled in below: a short text can name a long value many times
    let mut made = 0;
    let mut takes = |bytes: usize| {
        made += bytes;
        if made > export::MOST_OPENED { Err(export::too_large(job)) } else { Ok(()) }
    };
    let mut unresolved = Vec::new();
    let mut job_env = Vec::new();
    for (key, value) in &job.env {
        job_env.push((export::env_name(key)?.to_string(), value.clone()));
    }
    let job_scope = Scope::of(job);
    for (key, text) in &job.env_open {
        let filled = job_scope.fill(text);
        takes(filled.len())?;
        if filled.contains("${{") {
            unresolved.push(format!("unresolved: job {}, env of the job: {key} = {filled}", job.id));
        } else {
            job_env.push((export::env_name(key)?.to_string(), filled));
        }
    }
    let mut steps = Vec::new();
    let mut raw = 0usize;
    for (index, (step, depth, scope)) in flat.iter().enumerate() {
        let number = index + 1;
        let raw_index = (*depth == 0).then(|| {
            raw += 1;
            raw - 1
        });
        let label = if !step.name.is_empty() {
            step.name.replace('\n', " ")
        } else {
            match &step.what {
                What::Uses { action, .. } => action.clone(),
                _ => format!("step {number}"),
            }
        };
        let mut filled = (*step).clone();
        match &mut filled.what {
            What::Run { script, .. } => {
                *script = scope.fill(script);
                takes(script.len())?;
                for reference in export::open_parts(script) {
                    unresolved.push(format!("unresolved: job {}, step {number}: script = ${{{{ {reference} }}}}", job.id));
                }
            }
            What::Uses { with, .. } => {
                *with = scope.fill_all(with);
                takes(with.values().map(String::len).sum())?;
            }
            What::Nothing => {}
        }
        let mut open_env = Vec::new();
        for (key, text) in std::mem::take(&mut filled.env_open) {
            let value = scope.fill(&text);
            takes(value.len())?;
            if value.contains("${{") {
                open_env.push(format!("unresolved: job {}, step {number}: {key} = {value}", job.id));
            } else {
                filled.env.insert(key, value);
            }
        }
        let act = act_of(&filled, root, listing, number)?;
        if act.script().is_some() {
            unresolved.extend(open_env);
        }
        let (act, guess) = match step.condition {
            Tri::True => (act, false),
            Tri::False => (Act::Skip("its `if` is false".to_string()), false),
            // the step decides itself when it runs: more is known then
            Tri::Unknown if unknown == Unknown::Block => (act, false),
            Tri::Unknown if unknown == Unknown::Skip && act.matters() => {
                (Act::LeftOut(Cause::IfUnknown, "its `if` is not known (--unknown run runs it)".to_string()), true)
            }
            Tri::Unknown => {
                let matters = act.matters();
                (act, matters)
            }
        };
        steps.push(Planned { number, label, raw: raw_index, guess, act, source: Some(Rc::new((*step).clone())) });
    }
    let memory_mb = crate::job_memory::asked_in(&job_env)?;
    Ok(Plan { image: job.image.clone(), arch: export::runner_arch(job), job_env, memory_mb, steps, unresolved, unknown, root: root.to_path_buf() })
}

/// What is done with a step whose texts are filled in. `root` is the checkout, `listing` the folder whose files a `hashFiles` reads.
pub(crate) fn act_of(step: &Step, root: &Path, listing: &dircache::Listing, _number: usize) -> Result<Act, String> {
    Ok(match &step.what {
        What::Nothing => Act::Skip("nothing to run".to_string()),
        What::Uses { action, .. } if action.starts_with("./") => Act::Opens(action.clone()),
        What::Uses { action, version, with } => uses_act(action, version, with, root, listing),
        What::Run { script, shell } => match interpreter_of(shell.as_deref()) {
            Err(other) => Act::NoRun(format!("the shell {other} is not here")),
            Ok(interpreter) => {
                let cache_line = if interpreter.starts_with("bash") || interpreter.starts_with("sh") { step_plan::read_line(script) } else { None };
                match (cache_line, publishers_in(root, script, Shell::of(shell.as_deref(), false))) {
                    (Some(Ok(step_plan::Line::Restore(spec))), _) => Act::Restore { step: spec, id: step.id.clone() },
                    (Some(Ok(step_plan::Line::Save(name))), _) => Act::SaveStep { name },
                    (Some(Err(why)), _) => Act::NoRun(why),
                    (None, Some(sends)) if !sends.github => {
                        let (cause, why) = sends.left_out();
                        Act::LeftOut(cause, why)
                    }
                    (None, asks) => {
                        let env = step.env.iter().map(|(key, value)| Ok((export::env_name(key)?.to_string(), value.clone()))).collect::<Result<Vec<_>, String>>()?;
                        let run = Act::Run { script: script.clone(), interpreter: interpreter.clone(), env, dir: step.working_directory.clone(), keep_going: step.continue_on_error };
                        match asks {
                            Some(sends) => {
                                let (cause, why) = sends.left_out();
                                Act::Asks(Box::new(run), cause, why, sends.gh)
                            }
                            None => run,
                        }
                    }
                }
            }
        },
    })
}

// ---------------------------------------------------------------------------------------------------------------
// running a step

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Guest,
    Native,
}

impl Place {
    pub fn word(self) -> &'static str {
        match self {
            Place::Guest => "guest",
            Place::Native => "native",
        }
    }
}

/// What a command came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ran {
    pub exit: Option<i32>,
    /// What ended the command when something other than the command ended it.
    pub stopped: Option<Stop>,
    pub ms: u64,
    pub tail: Vec<String>,
    /// The job of the store that holds the whole log, for a step that failed outside a guest.
    pub log: Option<Code>,
    /// What the whole output says about failures and about programs that were not found.
    pub said: said::Heard,
}

/// What ends a command besides the command itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    /// Its limit of this many seconds.
    Limit(u64),
    /// A limit of the box that it ran in.
    Over(Limit),
    /// Somebody cancelled the job.
    Cancelled,
    /// The guest gave no sign of life any more.
    Silent,
    /// No program of it started, and why. What the log holds is azci's.
    NotStarted(String),
    /// Its box did not say how it ended.
    NoAnswer(NoAnswer),
    Signal(i32),
    /// Something of this machine was used up.
    Full(Full),
    /// It ended, and its exit code is not known.
    Unknown,
}

impl Stop {
    pub fn text(&self) -> String {
        match self {
            Stop::Limit(seconds) => format!("the step limit of {seconds} s ended it"),
            Stop::Over(limit) => limit.to_string(),
            Stop::Cancelled => "it was cancelled".to_string(),
            Stop::Silent => format!("the heartbeat of the job stopped for {} s", LOST_AFTER_MS / 1000),
            Stop::NotStarted(why) => format!("it did not start: {why}"),
            Stop::NoAnswer(why) => why.to_string(),
            Stop::Signal(signal) => format!("signal {} ended it", signal_text(*signal)),
            Stop::Full(full) => full.text(),
            Stop::Unknown => "the step ended and its exit code is unknown".to_string(),
        }
    }
}

impl Ran {
    /// How the command ended, for the reason of a failed step: its exit code, and what stopped it when something else ended it.
    pub fn end_text(&self) -> String {
        match (&self.stopped, self.exit) {
            // the code beside it is azci's own
            (Some(stopped @ Stop::NotStarted(_)), _) => stopped.text(),
            (Some(stopped), Some(code)) => format!("{} (exit {code})", stopped.text()),
            (Some(stopped), None) => stopped.text(),
            (None, Some(code)) => format!("exit {code}"),
            (None, None) => Stop::Unknown.text(),
        }
    }

    /// Why the command failed: how it ended, and what `said` makes of its own output. One that did not start has none.
    pub fn why(&self, said: impl FnOnce() -> String) -> String {
        match &self.stopped {
            Some(Stop::NotStarted(_)) => self.end_text(),
            Some(Stop::Limit(_) | Stop::Over(_) | Stop::Cancelled | Stop::Silent | Stop::NoAnswer(_) | Stop::Signal(_) | Stop::Full(_) | Stop::Unknown) | None => format!("{}: {}", self.end_text(), said()),
        }
    }

    /// The end of a step whose command did not come out well. `says_nothing`: a program of it was not there, or something else makes its result
    /// worth nothing.
    pub fn end_of_failure(&self, says_nothing: bool) -> StepEnd {
        match &self.stopped {
            Some(Stop::Cancelled) => StepEnd::Cancelled,
            Some(Stop::NotStarted(_)) => StepEnd::CouldNotRun,
            Some(Stop::Full(full)) => full.end(),
            Some(Stop::Over(Limit::Memory { .. })) => StepEnd::OutOfMemory,
            Some(Stop::Over(Limit::MachineFull { .. })) => StepEnd::DiskFull,
            Some(Stop::Over(Limit::Log { .. } | Limit::Disk { .. } | Limit::Files { .. })) => StepEnd::OverLimit,
            Some(Stop::Over(Limit::JobTime { .. })) => StepEnd::JobTimedOut,
            Some(Stop::Silent | Stop::NoAnswer(_) | Stop::Unknown | Stop::Over(Limit::NotCounted(_))) => StepEnd::NoResult,
            Some(Stop::Limit(_) | Stop::Over(Limit::StepTime { .. }) | Stop::Signal(_)) | None if says_nothing => StepEnd::NoResult,
            Some(Stop::Limit(_) | Stop::Over(Limit::StepTime { .. })) => StepEnd::TimedOut,
            Some(Stop::Signal(_)) | None => StepEnd::Failed,
        }
    }
}

/// Where the steps run.
pub trait Exec {
    fn place(&self) -> Place;
    /// Whether the steps had what the line in azci.json asks for.
    fn size(&self) -> Size {
        Size::AsAsked
    }
    /// The clock that the limit of the job is measured with.
    fn now(&self) -> Instant {
        Instant::now()
    }
    /// The folder the steps run in. Files are put there (the scripts, the artifacts that are given).
    fn work(&self) -> PathBuf;
    /// The name of that folder for the steps.
    fn seen(&self) -> Seen {
        match self.place() {
            Place::Guest => Seen::At(PathBuf::from(action_js::GUEST_ROOT)),
            Place::Native => Seen::Here,
        }
    }
    /// The folders of the job by their names for the steps, which the expressions of a step give.
    fn places(&self) -> Places {
        Places::of(&self.seen(), &self.work())
    }
    /// Runs `command` (a shell command line) in the folder, at most `limit_s` seconds.
    fn run(&mut self, command: &str, limit_s: u64) -> Result<Ran, String>;
    /// Looks at the programs that `script` names by their path, which begins in the folder `dir`, before the step runs. The error is why it does not start.
    fn judge(&mut self, _script: &str, _dir: Option<&str>) -> Result<Runs, String> {
        Ok(Runs::Itself)
    }
    /// The program of another processor that the kernel refused in the middle of a step, which printed `tail`.
    fn foreign(&self, _tail: &[String], _dir: Option<&str>) -> Option<String> {
        None
    }
    /// The job has `total` steps and is about to start the first: whoever follows the job may be told how far it is.
    fn begin(&mut self, _total: usize) {}
    /// A step has ended (also one that was left out): whoever follows the job may be told.
    fn progress(&mut self, _report: &StepReport) {}
    /// The next command gets these secrets of the job and no other.
    fn give(&mut self, _names: &std::collections::BTreeSet<String>) -> Result<(), String> {
        Ok(())
    }
    /// The seeded files of this run are in `folder` of the host: a guest gets it at `/seed` for the steps that follow.
    fn seeded(&mut self, _folder: &Path) {}
    /// Lays the packages that cargo takes from git below `folder`, the folder of this run: the variables for the steps, and what there is to say. Only a
    /// guest gets them: a cargo of this machine fetches them itself.
    fn git_packages(&mut self, _work: &Path, _folder: &Path) -> (Vec<(String, String)>, Vec<String>) {
        (Vec::new(), Vec::new())
    }
    /// What the next command gets besides the secrets that [`Exec::give`] names.
    fn grant(&mut self, _grant: action_js::Grant) {}
    /// The secrets of the job with their values: a text that comes back from a step is searched for them.
    fn known(&self) -> Vec<(String, azlin_secrets::Zeroizing<String>)> {
        Vec::new()
    }
    /// What of this machine does for an action that sets up the programs `tools` in the version `asked`: their names, or why nothing does.
    /// `None`: the place has no programs of the machine.
    fn stands_in(&mut self, _tools: &[&str], _asked: &str) -> Option<Result<String, String>> {
        None
    }
    /// Whether the folder of a native job is a checkout of azci's own, which is made anew for each job.
    fn has_own_place(&self) -> bool {
        false
    }
    /// The values that the last command asked to blank, in what it printed. They are told once.
    fn blanked(&self) -> Vec<String> {
        Vec::new()
    }
    /// The whole log of the last run, where there is one.
    fn log_of_last(&self) -> Option<PathBuf> {
        None
    }
    /// Whether the calls to GitHub are answered here (`door.rs`).
    fn answers(&self) -> bool {
        false
    }
    /// What the last command did at the door of the job. It is told once.
    fn at_the_door(&mut self) -> crate::door::Said {
        crate::door::Said::default()
    }
    /// A secret of the job in a file or a folder that is about to leave the job, with the file that holds it.
    fn secret_in(&self, _path: &Path) -> Result<Option<(String, PathBuf)>, String> {
        Ok(None)
    }
    /// The same for a text.
    fn secret_in_text(&self, _text: &str) -> Option<String> {
        None
    }
    /// Whether that secret may not leave the job at all. A job whose repository has no azci.json keeps what it always kept, and the report names the
    /// secret: a key that ends up in the pages of a site is one that everybody may read.
    fn is_strict(&self, _secret: &str) -> bool {
        true
    }
    /// A secret whose stand-in is in a file or a folder: at GitHub its value would be there.
    fn stand_in_in(&self, _path: &Path) -> Result<Option<(String, PathBuf)>, String> {
        Ok(None)
    }
}

/// What ended a guest job when something other than the step ended it: the limit of the step, a request to cancel, the loss of the job
/// (its heartbeat is older than `LOST_AFTER_MS`), memory or disk that was used up, or a signal.
pub fn guest_stop(state: &State, exit: Option<i32>, limited: bool, limit_s: u64) -> Option<Stop> {
    match state.status {
        Status::Cancelled if limited => Some(Stop::Limit(limit_s)),
        Status::Cancelled => Some(Stop::Cancelled),
        Status::Lost => Some(Stop::Silent),
        // the job of a step has no steps of its own, so it is never one that ran in part
        Status::Failed | Status::Partly => match (&state.printed, state.full, exit, state.signal) {
            (_, Some(full), ..) => Some(Stop::Full(full)),
            (Printed::NotStarted(why), None, ..) => Some(Stop::NotStarted(why.clone())),
            (Printed::NotKnown | Printed::Between(..), None, Some(_), _) => None,
            (Printed::NotKnown | Printed::Between(..), None, None, Some(signal)) => Some(Stop::Signal(signal)),
            (Printed::NotKnown | Printed::Between(..), None, None, None) => Some(Stop::Unknown),
        },
        Status::Passed => None,
        // it is read after its end, so nobody wrote one
        Status::Preparing | Status::Running => Some(Stop::Unknown),
    }
}

/// Each step in a guest of its own, on the folder the steps before it left.
pub struct GuestExec<'a> {
    pub store: &'a Store,
    pub workspace: Workspace,
    pub like: Spec,
    /// The packed secrets of the job. A step gets the ones that its own `env:` or the one of the job reads.
    pub secrets: secrets::Packed,
    /// The guest job and the exit code of the step that has just run, for the line of `steps` that `progress` writes.
    pub last: Option<(Code, Option<i32>)>,
    /// The number of each step that ran, and its guest job: the numbers of the step are there.
    pub measured: Vec<(usize, Code)>,
    /// What the next step gets besides those.
    pub grant: action_js::Grant,
    /// The door of the job and its secrets; `None` for a job of a test.
    pub keeper: Option<crate::door_guest::Keeper>,
    /// The secrets that the next step names, and what the last one did at the door.
    pub named: std::collections::BTreeSet<String>,
    pub said: crate::door::Said,
}

impl Exec for GuestExec<'_> {
    fn place(&self) -> Place {
        Place::Guest
    }

    fn give(&mut self, names: &std::collections::BTreeSet<String>) -> Result<(), String> {
        self.workspace.secrets = crate::ci_secrets::only(&self.secrets, names)?;
        self.named.clone_from(names);
        Ok(())
    }

    fn seeded(&mut self, folder: &Path) {
        self.like.seed = Some(folder.to_path_buf());
    }

    fn git_packages(&mut self, work: &Path, folder: &Path) -> (Vec<(String, String)>, Vec<String>) {
        self.keeper.as_ref().and_then(|keeper| keeper.packages.as_ref()).map_or_else(Default::default, |way| way.before_step(work, folder))
    }

    fn work(&self) -> PathBuf {
        self.workspace.work()
    }

    fn run(&mut self, command: &str, limit_s: u64) -> Result<Ran, String> {
        // while a value is in the job, its log is searched before anybody else sees a line of it
        let waits = self.keeper.as_ref().is_some_and(|keeper| keeper.vault.searches());
        let weave = (!waits).then(|| crate::ci_log::Weave::start(self.store, &self.workspace.job));
        let grant = std::mem::take(&mut self.grant);
        let mut values = secrets::unpack(&self.workspace.secrets)?;
        values.extend(grant.values);
        // what the step does not name is blanked in its log all the same, and does not enter its guest
        let others: Vec<azlin_secrets::Zeroizing<String>> = secrets::unpack(&self.secrets)?.into_iter().filter(|(name, _)| !values.contains_key(name)).map(|(_, value)| value).collect();
        for text in others.iter().chain(&grant.blank) {
            secrets::add_blank(&mut values, text);
        }
        if let Some(why) = self.keeper.as_ref().and_then(|keeper| keeper.refuses(&self.named)) {
            return Err(why);
        }
        let mut pass = None;
        self.workspace.via = None;
        if let (Some(keeper), Some((number, label, action))) = (&self.keeper, &grant.step) {
            // a host could tell the job what the job was not given
            let held: Vec<String> = keeper.vault.values().map(|value| value.to_string()).collect();
            held.iter().for_each(|text| secrets::add_blank(&mut values, text));
            let own: Vec<(String, azlin_secrets::Zeroizing<String>)> = values.iter().filter(|(name, _)| keeper.vault.is_in_job(name)).map(|(name, value)| (name.clone(), value.clone())).collect();
            own.iter().for_each(|(name, value)| secrets::add_search(&mut values, name, value));
            if let Some((via, let_in)) = keeper.let_in(*number, label, *action, &self.named)? {
                (self.workspace.via, pass) = (Some(via), Some(let_in));
            }
        }
        self.workspace.secrets = azlin_secrets::Zeroizing::new(secrets::pack(&values));
        // the older way to GitHub is for an engine without a door, and for no step that has no network at all
        let closed = self.keeper.as_ref().is_some_and(|keeper| keeper.has_a_door() || keeper.vault.is_sealed(&self.named));
        self.workspace.hosts = if closed { Vec::new() } else { grant.hosts };
        let run = self.workspace.run_step_limited(self.store, command, &self.like, limit_s);
        if let Some(keeper) = &self.keeper {
            // the pass goes here, and with it the port of the door on the loopback
            self.said = pass.take().map(|pass| keeper.end(&pass)).unwrap_or_default();
            self.said.notes.extend(keeper.told_of_the_loopback(&self.named));
        }
        let mut run = run?;
        drop(weave);
        if self.search_the_log(&run)? {
            // what stands there now is a line of azci: the output of the step is gone
            run.state.printed = Printed::NotKnown;
            run.tail = tail_in(&run.log, &run.state.printed);
        }
        if waits {
            crate::ci_log::whole(&self.workspace.job, &run.log);
        }
        let exit = run.exit.or(run.passed.then_some(0));
        self.last = Some((run.code, exit));
        let stopped = guest_stop(&run.state, exit, run.limited, limit_s);
        Ok(Ran { exit, stopped, ms: run.wall_ms, said: said::read_in(&run.log, &run.state.printed), tail: run.tail, log: None })
    }

    fn grant(&mut self, grant: action_js::Grant) {
        self.grant = grant;
    }

    fn known(&self) -> Vec<(String, azlin_secrets::Zeroizing<String>)> {
        secrets::unpack(&self.secrets).unwrap_or_default().into_iter().collect()
    }

    fn blanked(&self) -> Vec<String> {
        self.last.as_ref().and_then(|(code, _)| self.store.job(*code).ok()).map(|job| secrets::take_blanked(&job.dir)).unwrap_or_default()
    }

    fn answers(&self) -> bool {
        self.keeper.as_ref().is_some_and(crate::door_guest::Keeper::answers)
    }

    fn at_the_door(&mut self) -> crate::door::Said {
        std::mem::take(&mut self.said)
    }

    fn secret_in(&self, path: &Path) -> Result<Option<(String, PathBuf)>, String> {
        self.keeper.as_ref().map_or(Ok(None), |keeper| keeper.vault.in_files(path))
    }

    fn secret_in_text(&self, text: &str) -> Option<String> {
        self.keeper.as_ref().and_then(|keeper| keeper.vault.inside(text.as_bytes())).map(str::to_string)
    }

    fn is_strict(&self, secret: &str) -> bool {
        self.keeper.as_ref().is_none_or(|keeper| keeper.is_strict(secret))
    }

    fn stand_in_in(&self, path: &Path) -> Result<Option<(String, PathBuf)>, String> {
        self.keeper.as_ref().map_or(Ok(None), |keeper| keeper.vault.stand_in_in(path))
    }

    fn log_of_last(&self) -> Option<PathBuf> {
        self.last.as_ref().and_then(|(code, _)| self.store.job(*code).ok()).map(|job| job.log_path())
    }

    fn begin(&mut self, total: usize) {
        let _ = follow::write_total(&self.workspace.job, total);
    }

    fn progress(&mut self, report: &StepReport) {
        let (job, exit) = self.last.take().map_or((None, None), |(job, exit)| (Some(job), exit));
        self.measured.extend(job.map(|job| (report.number, job)));
        follow::note_step(&self.workspace.job, &StepLine::of(report, exit, job));
        crate::ci_log::line(&self.workspace.job, &report.line());
    }
}

impl GuestExec<'_> {
    /// A secret that a step wrote into its log in another way than it is: in base64, in hex, over several lines. The value itself is blanked while
    /// the log is written, and so are the first two; what is spread over lines is found here, and the log goes: `true`.
    fn search_the_log(&mut self, run: &crate::stepwise::StepRun) -> Result<bool, String> {
        let Some(keeper) = self.keeper.as_ref().filter(|keeper| keeper.vault.searches()) else { return Ok(false) };
        let mut gone = false;
        let mut names = self.store.job(run.code).map(|job| secrets::take_found(&job.dir)).unwrap_or_default();
        if let Some((name, _)) = keeper.vault.in_files(&run.log).unwrap_or(None) {
            crate::private::write(&run.log, format!("AzCI: this log held the secret {name} in another form, so it is gone\n")).map_err(|e| crate::fsio::io_error(&run.log, &e))?;
            names.insert(name);
            gone = true;
        }
        for name in names {
            let text = format!("the step wrote the secret {name} into its log in another form");
            if keeper.is_strict(&name) { self.said.stopped.insert(text) } else { self.said.notes.insert(text) };
        }
        Ok(gone)
    }
}

/// On this machine, in the folder it is in. Only for a CI runner.
pub struct NativeExec {
    pub work: PathBuf,
    count: usize,
    /// The first step has said which variables were left out.
    told: bool,
    /// The host's pool of the research scheduler (`fifo:PATH`, `[sched] on`): the steps get it as `CARGO_MAKEFLAGS` and `MAKEFLAGS`.
    jobserver: Option<String>,
    /// Whose job the steps belong to; the caller sets it from a verified source of the repository. The jobs started from the terminal
    /// of the owner are the owner's.
    owner: crate::landlock::JobOwner,
    /// The store that takes the log of a step that failed, as a job of its own.
    logs: Option<Store>,
    /// The own lane (`own_lane.rs`): the job of the store that shows this one, its place and its variables.
    own: Option<own_lane::Own>,
    /// The exit code of the last step, for the line about it.
    last_exit: Option<i32>,
    /// The door of a job of the own lane whose steps ask GitHub, with what it is to say about the next step and what it said about the last one.
    keeper: Option<crate::door_guest::Keeper>,
    step: Option<(usize, String, bool)>,
    said: crate::door::Said,
    /// Whether the job asks for programs of other processors by an emulator. In the own lane its place says it.
    emulation: Emulation,
    machine: Machine,
}

impl NativeExec {
    pub fn new(work: PathBuf) -> NativeExec {
        NativeExec { work, count: 0, told: false, jobserver: None, owner: crate::landlock::JobOwner::Own, logs: None, own: None, last_exit: None, keeper: None, step: None, said: crate::door::Said::default(), emulation: Emulation::default(), machine: Machine::here() }
    }

    /// In the place of the own lane, with a job of the store that shows the log while the steps run.
    pub fn in_own_place(own: own_lane::Own) -> NativeExec {
        NativeExec { own: Some(own), ..NativeExec::new(PathBuf::new()) }.at_its_place()
    }

    fn at_its_place(mut self) -> NativeExec {
        if let Some(own) = &self.own {
            self.work.clone_from(&own.place.dir);
        }
        self
    }

    /// Runs a step in the own lane: what it prints goes into the log of the job as it comes, and from there into the file `log` for the report.
    fn run_own(own: &own_lane::Own, mut step: crate::own_box::Step, log: &Path, limit_s: u64) -> Result<BoxEnd, String> {
        let whole = own.record.job.log_path();
        let open = || crate::private::append(&whole).map_err(|e| format!("{}: {e}", whole.display()));
        let (out, errors) = (open()?, open()?);
        let from = out.metadata().map_err(|e| crate::fsio::io_error(&whole, &e))?.len();
        step.command.stdout(out).stderr(errors);
        crate::private::like_the_user(&mut step.command);
        let end = own_lane::run_noted(&own.record.job, &own.sealed, step, Duration::from_secs(limit_s), &crate::own_leave::Leave::of_the_person());
        let copied = (|| {
            let mut all = fs::File::open(&whole)?;
            std::io::Seek::seek(&mut all, std::io::SeekFrom::Start(from))?;
            std::io::copy(&mut all, &mut fs::File::create(log)?)
        })();
        copied.map_err(|e| crate::fsio::io_error(log, &e))?;
        Ok(end)
    }

    /// The log of a step that fails becomes a job of `store`, so that `azci logs CODE` shows the whole of it.
    pub fn with_logs(mut self, store: Store) -> NativeExec {
        self.logs = Some(store);
        self
    }

    pub fn with_emulation(mut self, emulation: Emulation) -> NativeExec {
        self.emulation = emulation;
        self
    }

    fn with_member(&self, foreign: &crate::processor::Foreign) -> String {
        self.logs.as_ref().map_or_else(|| foreign.to_string(), |store| foreign.with_member(store))
    }

    pub fn with_owner(mut self, owner: crate::landlock::JobOwner) -> NativeExec {
        self.owner = owner;
        self
    }

    pub fn with_jobserver(mut self, jobserver: Option<String>) -> NativeExec {
        self.jobserver = jobserver;
        self
    }
}

/// `--native` without `--at` runs the steps in this folder, which only a CI runner may do. The runner says so in the environment of this
/// process (`var` reads it); the variables of a job are not asked.
fn native_gate(var: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
    if var("GITHUB_ACTIONS").is_some_and(|v| v == "true") {
        Ok(())
    } else {
        Err("--native runs the steps on this machine in this folder: only on a CI runner (GITHUB_ACTIONS=true)".to_string())
    }
}

/// The variables that hand the host's pool to a native step: cargo reads `CARGO_MAKEFLAGS`, make and the `cc` crate `MAKEFLAGS`.
pub(crate) fn jobserver_env(auth: &str) -> [(String, String); 2] {
    let flags = format!("-j --jobserver-auth={auth}");
    [("CARGO_MAKEFLAGS".to_string(), flags.clone()), ("MAKEFLAGS".to_string(), flags)]
}

/// A variable that may hold a secret is not given to a step.
pub(crate) fn withheld(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    ["TOKEN", "SECRET", "PASSWORD", "PASSWD", "CREDENTIAL", "PRIVATE_KEY"].iter().any(|w| upper.contains(w))
}

/// The variable of this machine that lists more names (separated by commas) that reach the steps, also a name that looks like a secret.
pub static KEEP_VARIABLE: &str = "AZCI_STEP_KEEP";

/// Whether this machine says by its name that a variable reaches the steps ([`KEEP_VARIABLE`], in `keep`).
fn is_kept(name: &str, keep: Option<&str>) -> bool {
    keep.is_some_and(|list| list.split(',').map(str::trim).any(|kept| !kept.is_empty() && kept.eq_ignore_ascii_case(name)))
}

/// Whether a variable reaches a step of the native lane: a name of the list ([`crate::step_names`]) that looks like no secret ([`withheld`]), or one
/// that this machine keeps ([`KEEP_VARIABLE`], in `keep`). The job sets the rest in the wrapper script of the step (`env:` of the workflow).
pub(crate) fn step_gets(name: &str, keep: Option<&str>) -> bool {
    is_kept(name, keep) || (!withheld(name) && crate::step_names::has(name))
}

/// The variable that names the wrapper of rustc. The compile cache of azci is such a wrapper (`RUSTC_WRAPPER=azci`), so the steps of a job that
/// builds with the cache need it.
pub(crate) static WRAPPER_VARIABLE: &str = "RUSTC_WRAPPER";

/// Whether the value of RUSTC_WRAPPER leads to the program that runs this job, `own`: that program is the compile cache of azci, a program that
/// this machine already runs.
fn names_this_program(value: &str, own: Option<&Path>) -> bool {
    let Some(own) = own else { return false };
    match (fs::canonicalize(value), fs::canonicalize(own)) {
        (Ok(given), Ok(mine)) => given == mine,
        _ => false,
    }
}

/// The environment of a native step out of the variables of this process: the ones that reach the step (those of the list, those that this
/// machine keeps, and RUSTC_WRAPPER when it names `own`), and the names that were left out.
pub(crate) fn step_environment(vars: Vec<(String, String)>, keep: Option<&str>, own: Option<&Path>) -> (Vec<(String, String)>, Vec<String>) {
    let (kept, left): (Vec<_>, Vec<_>) =
        // an address can have a login in it, whatever the name of its variable
        vars.into_iter().partition(|(name, value)| (step_gets(name, keep) && (is_kept(name, keep) || !crate::own_sources::names_a_login(value))) || (name == WRAPPER_VARIABLE && names_this_program(value, own)));
    let mut left: Vec<String> = left.into_iter().map(|(name, _)| name).collect();
    left.sort();
    (kept, left)
}

/// The variables of this machine that a command of another member gets: these names, and nothing else that stands in the environment here.
static MEMBER_NAMES: [&str; 4] = ["LANG", "LANGUAGE", "TERM", "CI"];

/// The environment of a command that another member sent. What this machine lets through to its own steps ([`KEEP_VARIABLE`]) is not for it.
pub(crate) fn member_environment(vars: Vec<(String, String)>) -> Vec<(String, String)> {
    vars.into_iter().filter(|(name, value)| MEMBER_NAMES.contains(&name.as_str()) && !crate::own_sources::names_a_login(value)).collect()
}

/// The line that tells which variables are left out of the steps, at most eight names.
pub(crate) fn left_out_text(left: &[String]) -> String {
    let shown = left.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
    let more = if left.len() > 8 { format!(" and {} more", left.len() - 8) } else { String::new() };
    let list = "the steps of this job get the variables of the list (PATH, HOME, those of GitHub and a few more)";
    format!("AzCI: {list}; left out: {shown}{more}. A step reads one of them when the workflow sets it in env:, or when {KEEP_VARIABLE} names it on this machine")
}

impl Exec for NativeExec {
    fn place(&self) -> Place {
        Place::Native
    }

    fn size(&self) -> Size {
        self.own.as_ref().map_or(Size::AsAsked, |own| own.record.job.state().size)
    }

    fn seen(&self) -> Seen {
        self.own.as_ref().and_then(|own| own.sealed.name_inside(&self.work)).map_or(Seen::Here, Seen::At)
    }

    fn places(&self) -> Places {
        let temp = match &self.own {
            Some(_) => crate::own_box::TEMPORARY.to_string(),
            // as the script around a step names it (`export::prelude`)
            None => ["RUNNER_TEMP", "TMPDIR"].iter().find_map(|name| std::env::var(name).ok().filter(|folder| !folder.is_empty())).unwrap_or_else(|| "/tmp".to_string()),
        };
        Places { temp, ..Places::of(&self.seen(), &self.work) }
    }

    fn work(&self) -> PathBuf {
        self.work.clone()
    }

    fn run(&mut self, command: &str, limit_s: u64) -> Result<Ran, String> {
        let lane = if self.own.is_some() { crate::lock_cases::Lane::LinuxBox } else { crate::native_policy::lane_without_a_box() };
        crate::native_policy::may_start_natively(self.owner, lane)?;
        self.count += 1;
        // the log of a job in a box lies where the box does not reach: a link in its place would lead what the step prints anywhere
        let log = match &self.own {
            Some(own) => own.record.job.dir.join(format!("step.{}.log", self.count)),
            None => self.work.join(WORK).join(format!("log.{}", self.count)),
        };
        let vars = crate::environment::variables();
        let own = std::env::current_exe().ok();
        let (mut kept, left) = step_environment(vars, std::env::var(KEEP_VARIABLE).ok().as_deref(), own.as_deref());
        if let Some(auth) = &self.jobserver {
            kept.retain(|(name, _)| name != "CARGO_MAKEFLAGS" && name != "MAKEFLAGS");
            kept.extend(jobserver_env(auth));
        }
        if !self.told && !left.is_empty() {
            eprintln!("{}", left_out_text(&left));
        }
        self.told = true;
        let mut pass = None;
        if let Some(own) = &self.own {
            let mut variables = own.variables.clone();
            if let (Some(keeper), Some((number, label, _))) = (&self.keeper, &self.step) {
                if let Some((more, let_in)) = keeper.let_native_in(own.sealed.seen(), *number, label)? {
                    variables.extend(more);
                    pass = Some(let_in);
                }
            }
            kept = own_lane::merged(kept, &variables, &own.programs);
        }
        kept.push((step_plan::IN_A_STEP.to_string(), "1".to_string()));
        let began = Instant::now();
        let started_ms = crate::clock::now_ms();
        let (exit, stopped) = match &self.own {
            Some(own) => {
                let end = NativeExec::run_own(own, own.sealed.step(command, &kept), &log, limit_s);
                if let (Some(keeper), Some(pass)) = (&self.keeper, &pass) {
                    self.said = keeper.end(pass);
                }
                let end = end?;
                let exit = end.exit();
                match end {
                    BoxEnd::NotStarted(why) => return Err(why.to_string()),
                    BoxEnd::Passed | BoxEnd::Code(_) => (exit, None),
                    BoxEnd::Signal(signal) => (exit, Some(Stop::Signal(signal))),
                    BoxEnd::Cancelled | BoxEnd::TakenBack(_) => (exit, Some(Stop::Cancelled)),
                    // a code would look like one that the program gave
                    BoxEnd::Limit(limit) => (None, Some(Stop::Over(limit))),
                    BoxEnd::NoAnswer(why) => (exit, Some(Stop::NoAnswer(why))),
                }
            }
            None => {
                let file = fs::File::create(&log).map_err(|e| format!("{}: {e}", log.display()))?;
                let errors = file.try_clone().map_err(|e| crate::fsio::io_error(&log, &e))?;
                let mut process = Command::new("bash");
                process.arg("-c").arg(command).env_clear().envs(kept).current_dir(&self.work).stdin(Stdio::null()).stdout(file).stderr(errors);
                crate::private::like_the_user(&mut process);
                match crate::system::run_limited_how(&mut process, Duration::from_secs(limit_s), Duration::from_secs(10)).map_err(|e| format!("starting bash: {e}"))? {
                    Ended::Code(code) => (Some(code), None),
                    Ended::Limit => (Some(LIMIT_EXIT), Some(Stop::Limit(limit_s))),
                    Ended::Signal(signal) => (None, Some(Stop::Signal(signal))),
                    Ended::Unknown => (None, Some(Stop::Unknown)),
                }
            }
        };
        let ms = began.elapsed().as_millis() as u64;
        let tail = tail_of(&log);
        let said = said::read(&log);
        // the whole log of a step that failed stays, as a job of the store
        self.last_exit = exit;
        let signal = match &stopped {
            Some(Stop::Signal(signal)) => Some(*signal),
            Some(Stop::Limit(_) | Stop::Over(_) | Stop::Cancelled | Stop::Silent | Stop::NotStarted(_) | Stop::NoAnswer(_) | Stop::Full(_) | Stop::Unknown) | None => None,
        };
        let kept = self.logs.as_ref().filter(|_| exit != Some(0) && self.own.is_none()).map(|store| crate::log_keep::keep_step(store, command, &log, exit, signal, started_ms));
        let _ = fs::remove_file(&log);
        let log = match kept {
            Some(Ok(code)) => Some(code),
            Some(Err(why)) => {
                eprintln!("AzCI: the whole log of the step was left out: {why}");
                None
            }
            None => None,
        };
        let log = log.or_else(|| self.own.as_ref().map(|own| own.record.job.code));
        Ok(Ran { exit, stopped, ms, tail, log, said })
    }

    fn grant(&mut self, grant: action_js::Grant) {
        self.step = grant.step;
    }

    fn answers(&self) -> bool {
        self.keeper.as_ref().is_some_and(crate::door_guest::Keeper::answers)
    }

    fn at_the_door(&mut self) -> crate::door::Said {
        std::mem::take(&mut self.said)
    }

    fn has_own_place(&self) -> bool {
        self.own.is_some()
    }

    fn judge(&mut self, script: &str, dir: Option<&str>) -> Result<Runs, String> {
        let wanted = self.own.as_ref().map_or(&self.emulation, |own| &own.emulation);
        let runs = self.machine.check_script(script, &self.work, Path::new(dir.unwrap_or("")), wanted).map_err(|foreign| self.with_member(&foreign))?;
        if let (Runs::Emulated(by), Some(own)) = (&runs, &self.own) {
            own_lane::note_emulated(&own.record.job, by);
        }
        Ok(runs)
    }

    fn foreign(&self, tail: &[String], dir: Option<&str>) -> Option<String> {
        self.machine.refused_in(tail, &self.work, Path::new(dir.unwrap_or(""))).map(|foreign| self.with_member(&foreign))
    }

    fn stands_in(&mut self, tools: &[&str], asked: &str) -> Option<Result<String, String>> {
        self.own.as_mut().map(|own| own.stand_in(tools, asked))
    }

    fn begin(&mut self, total: usize) {
        if let Some(own) = &self.own {
            own.record.total(total);
        }
    }

    fn progress(&mut self, report: &StepReport) {
        let exit = self.last_exit.take();
        if let Some(own) = &self.own {
            own.record.step(report, exit);
        }
    }
}

/// The file in the folder of the job where the shells of step `number` write the programs that they did not find.
fn missing_file(number: usize) -> String {
    format!("{WORK}/missing.{number}")
}

/// The lines of shell that note every program that a shell of the step does not find. A script can hide the message and the exit code
/// (`if grep ...; then`, `x 2>/dev/null || true`, `$(x)`), so the name goes into a file. The function is exported: the shells that the step
/// starts have it too.
fn missing_handler(number: usize) -> String {
    format!(
        "export AZCI_MISSING=\"$PWD/{}\"\ncommand_not_found_handle() {{ [ -z \"${{AZCI_MISSING:-}}\" ] || printf '%s\\n' \"$1\" >> \"$AZCI_MISSING\"; printf '%s: %s: command not found\\n' \"$0\" \"$1\" >&2; return 127; }}\nexport -f command_not_found_handle\n",
        missing_file(number)
    )
}

/// `sudo` in a guest: there is one user, so it runs what follows. Its own flags go, and `NAME=value` in front of the command is set for it.
static SUDO: &str = r#"sudo() { local e=(); while [ $# -gt 0 ]; do case $1 in --) shift; break ;; -[ughpCDRTU]) shift; [ $# = 0 ] || shift ;; -*) shift ;; *=*) e+=("$1"); shift ;; *) break ;; esac; done; [ $# = 0 ] && return; if [ ${#e[@]} = 0 ]; then "$@"; else env "${e[@]}" "$@"; fi; }
export -f sudo
"#;

/// The first program that step `number` did not find: from the file of [`missing_handler`], else from its output (a shell that lost the
/// variables of the step, and a program that starts others, say it there only).
fn missing_program(work: &Path, number: usize, said: &said::Said) -> Option<String> {
    // a link that the step put there is not followed: the file would be one of this machine
    let noted = crate::step_read::file(work, &missing_file(number)).ok().and_then(|open| open.text(MOST_MISSING_BYTES).ok());
    let noted = noted.and_then(|text| text.lines().map(str::trim).find(|line| !line.is_empty()).map(short_line));
    noted.or_else(|| said.missing.clone())
}

/// How a step with exit status 0 ended by what its output says, and the text for its report: empty when it says nothing of a failure. In a guest
/// the status can be a lie, so a failure that the script does not let pass fails the step, and `continue-on-error` does with it what it does with
/// every failure; on a machine of its own the status stands, and the line is a note.
fn judge_output(said: &said::Said, planned: &Planned, script: &str, interpreter: &str, place: Place, read: &dyn Fn(&str) -> Option<String>) -> (StepEnd, String) {
    let told = |failure: &said::Failure| format!("the output says that {} failed: \"{}\"", failure.runner, failure.line);
    if place == Place::Native {
        return (StepEnd::Passed, said.failures.first().map_or_else(String::new, |failure| format!("exit 0, and {}", told(failure))));
    }
    let lets = |failure: &&said::Failure| swallow::on_purpose(script, kind_of(interpreter), failure.programs, read);
    if let Some(failure) = said.failures.iter().find(|failure| !lets(failure)) {
        let passes = if matches!(&planned.act, Act::Run { keep_going: true, .. }) { ", which continue-on-error lets pass" } else { "" };
        return (StepEnd::Failed, format!("exit 0, but {}{passes}", told(failure)));
    }
    (StepEnd::Passed, said.failures.first().map_or_else(String::new, |failure| format!("exit 0, and {}, which the script lets pass", told(failure))))
}

/// The text of the script that runs one step: the variables of the job, what the earlier steps carried on, the variables of the
/// step, its folder and its shell. The step's own script is a file next to it.
#[allow(clippy::too_many_arguments)]
fn wrapper_text(arch: Arch, place: Place, docker: &str, job_env: &[(String, String)], number: usize, interpreter: &str, env: &[(String, String)], dir: Option<&str>) -> String {
    let mut text = String::from("#!/usr/bin/env bash\n");
    // the files are in the folder of the job, so that the steps after this one find what it wrote there
    text.push_str("export GITHUB_ENV=\"$PWD/.azci-github-env\" GITHUB_PATH=\"$PWD/.azci-github-path\" GITHUB_OUTPUT=\"$PWD/.azci-github-output\"\n");
    text.push_str(": >> \"$GITHUB_ENV\"; : >> \"$GITHUB_PATH\"; : >> \"$GITHUB_OUTPUT\"\n");
    text.push_str(&export::prelude(arch));
    if place == Place::Guest {
        text.push_str(&missing_handler(number));
        text.push_str(SUDO);
        text.push_str(docker);
    }
    text.push_str("AZCI_ROOT=\"$PWD\"\n");
    for (key, value) in job_env {
        text.push_str(&format!("export {key}={}\n", crate::ci_secrets::shell_value(value)));
    }
    text.push_str("azci_carry\n( ");
    for (key, value) in env {
        text.push_str(&format!("export {key}={}; ", crate::ci_secrets::shell_value(value)));
    }
    if let Some(dir) = dir {
        text.push_str(&format!("cd {} && ", shell::quote(dir)));
    }
    text.push_str(&started(interpreter, &format!("\"$AZCI_ROOT/{WORK}/script.{number}.sh\"")));
    text.push_str(" )\n");
    text
}

// ---------------------------------------------------------------------------------------------------------------
// artifacts

/// The size of a file or of everything below a folder. Links are not followed.
fn bytes_of(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else { return 0 };
    if !meta.is_dir() {
        return meta.len();
    }
    fs::read_dir(path).into_iter().flatten().flatten().map(|e| bytes_of(&e.path())).sum()
}

/// What `download-artifact` does: the folders of the artifacts that match, from the folders given with `--assume`.
fn download(options: &Options, uploads: &[(String, String)], work: &Path, name: &Option<String>, pattern: &Option<String>, path: &str, merge: bool) -> (StepEnd, String) {
    let want = name.as_deref().or(pattern.as_deref()).unwrap_or("*");
    let mut found: Vec<(String, PathBuf, String)> = Vec::new();
    for (job, root) in &options.assume {
        let mut names: Vec<(String, PathBuf)> = fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().is_dir())
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
            .filter(|(n, _)| glob_match(want, n))
            .collect();
        names.sort();
        found.extend(names.into_iter().map(|(n, p)| (n, p, job.clone())));
    }
    if found.is_empty() {
        let makers: Vec<&str> = uploads.iter().filter(|(_, n)| glob_match(n, want) || glob_match(want, n)).map(|(j, _)| j.as_str()).collect();
        let why = if makers.is_empty() {
            format!("no job of the file uploads {want}")
        } else {
            format!("artifact {want} is made by {}: --assume JOB=DIR gives it (a folder {want} in DIR)", makers.join(", "))
        };
        return (StepEnd::CouldNotRun, why);
    }
    let total: u64 = found.iter().map(|(_, p, _)| bytes_of(p)).sum();
    if total > MOST_ARTIFACT_BYTES {
        return (StepEnd::CouldNotRun, format!("artifact {want} is {total} bytes, more than {MOST_ARTIFACT_BYTES}"));
    }
    for (artifact, from, _) in &found {
        let below = if name.is_some() || merge { path.to_string() } else { format!("{path}/{artifact}") };
        // the checkout can bring a link that leads out of the folder of the job, for the folder and for each file in it
        let linked = link_on_the_way(work, &below).or_else(|| crate::speculate::scan(from).keys().find_map(|file| link_on_the_way(work, &format!("{below}/{file}"))));
        if let Some(link) = linked {
            return (StepEnd::CouldNotRun, format!("artifact {artifact} cannot be put there: {} is a link", link.display()));
        }
        let to = if name.is_some() || merge { step_place::joined("", path) } else { step_place::joined(path, artifact) };
        if let Err(why) = give_artifact(from, work, &to) {
            return (StepEnd::CouldNotRun, format!("copying artifact {artifact}: {why}"));
        }
    }
    let names: Vec<String> = found.iter().map(|(n, _, j)| format!("{n} (of {j})")).collect();
    if found.iter().all(|(_, _, job)| options.ran.contains(job)) {
        return (StepEnd::Provided, format!("{}, {total} bytes", names.join(", ")));
    }
    (StepEnd::Assumed, format!("{} from the folder given for it, {total} bytes", names.join(", ")))
}

pub(crate) use step_place::link_on_the_way;

/// Copies the files of an artifact to the folder `to` of the work folder. A step before this one can have left a link in the work folder that
/// names any place of this machine, so every file goes through open folders; an artifact holds no link.
fn give_artifact(from: &Path, work: &Path, to: &str) -> Result<(), String> {
    if !to.is_empty() {
        // an artifact without a file still makes its folder
        step_place::copy_below(work, to, from, Whose::Azci)?;
    }
    for path in crate::speculate::scan(from).keys() {
        let source = from.join(path);
        if fs::symlink_metadata(&source).map_err(|e| crate::fsio::io_error(&source, &e))?.file_type().is_symlink() {
            return Err(format!("{path} is a link: an artifact holds files and folders only"));
        }
        step_place::copy_below(work, &step_place::joined(to, &path.replace('\\', "/")), &source, Whose::Azci)?;
    }
    Ok(())
}

/// Copies a file of the work folder into an artifact. `from` is its real place ([`upload_paths::Chosen`]), so a link on the way there is one that
/// came since, and it is refused.
fn take_artifact(work: &Path, from: &Path, to: &Path, room: &mut u64) -> Result<(), String> {
    let out = || format!("{} leads out of the job's folder", from.display());
    let place = from.strip_prefix(work).map_err(|_| out())?.to_str().ok_or_else(out)?;
    crate::step_read::file(work, &place.replace('\\', "/"))?.copy_to(to, room)
}

/// Moves the files of an artifact to `name` in the folder of `--collect`, into the one that is there when a step before made an artifact of this name. The
/// folder can lie in the checkout, and a link there is refused: `site` can lead to a folder of the person. The answer is how many files of a `.git` stayed
/// out of a checkout.
fn move_into(from: &Path, into: &Path, name: &str) -> Result<usize, String> {
    let whose = whose(into);
    let mut of_git = 0;
    fs::create_dir_all(into).map_err(|e| crate::fsio::io_error(into, &e))?;
    step_place::copy_below(into, name, from, whose)?;
    for path in crate::speculate::scan(from).keys() {
        let (source, place) = (from.join(path), step_place::joined(name, &path.replace('\\', "/")));
        if whose == Whose::Person && step_place::names_git(path) {
            of_git += usize::from(!source.is_dir());
        } else if source.is_dir() {
            step_place::copy_below(into, &place, &source, whose)?;
        } else {
            step_place::place_below(into, &place, &source, whose)?;
        }
    }
    Ok(of_git)
}

/// Whose folder `--collect` names. The option takes a folder below the current one, or one of the job store by its absolute path: there `azci run` keeps the
/// artifacts for the next job, which gets them as they are.
pub(crate) fn whose(collect: &Path) -> Whose {
    if collect.is_absolute() { Whose::Azci } else { Whose::Person }
}

/// What `upload-artifact` does with `--collect`: the files that the lines of `path` take ([`upload_paths`]) go into a folder of the artifact's name.
fn collect(into: &Path, work: &Path, name: &str, paths: &[String], hidden: Hidden, seen: Seen) -> (StepEnd, String) {
    if !plain_relative(name) || name.contains('/') {
        return (StepEnd::CouldNotRun, format!("the artifact name {name:?} is not a folder name"));
    }
    let target = into.join(name);
    if let Err(why) = fs::create_dir_all(&target) {
        return (StepEnd::CouldNotRun, format!("{}: {why}", target.display()));
    }
    let chosen = match upload_paths::choose(work, paths, hidden, seen) {
        Ok(chosen) => chosen,
        Err(why) => return (StepEnd::CouldNotRun, why.text()),
    };
    if chosen.files.iter().map(|(file, _)| fs::metadata(file).map_or(0, |meta| meta.len())).sum::<u64>() > MOST_ARTIFACT_BYTES {
        return (StepEnd::CouldNotRun, format!("artifact {name} is larger than {MOST_ARTIFACT_BYTES} bytes"));
    }
    let mut room = MOST_ARTIFACT_BYTES;
    // only files come here, so there is no link to write through
    let mut names = DiskNames::of(&target);
    let mut take = |file: &Path, place: &str| -> Result<(), String> {
        names.check(place, disk_names::Kind::Single)?;
        let to = target.join(place);
        if let Some(folder) = to.parent() {
            fs::create_dir_all(folder).map_err(|e| crate::fsio::io_error(folder, &e))?;
        }
        take_artifact(work, file, &to, &mut room)?;
        names.placed(place)
    };
    for (file, place) in &chosen.files {
        if let Err(why) = take(file, place) {
            return (StepEnd::CouldNotRun, format!("copying {}: {why}", file.display()));
        }
    }
    let count = |number: usize, one: &str, many: &str| if number == 1 { format!("1 {one}") } else { format!("{number} {many}") };
    let mut said = format!("{} copied to {}", count(chosen.files.len(), "file", "files"), target.display());
    if chosen.hidden > 0 {
        said.push_str(&format!("; {} stayed out, as on GitHub without include-hidden-files", count(chosen.hidden, "hidden name", "hidden names")));
    }
    if chosen.broken > 0 {
        said.push_str(&format!("; {} stayed out, as on GitHub", count(chosen.broken, "link to nothing", "links to nothing")));
    }
    if chosen.system > 0 {
        said.push_str(&format!("; nobody looked behind {} into the system", count(chosen.system, "link", "links")));
    }
    if let Some(link) = chosen.outside.first() {
        let more = if chosen.outside.len() > 1 { format!(" and {} more", chosen.outside.len() - 1) } else { String::new() };
        said.push_str(&format!("; the link {}{more} leads to a folder out of the job's folder: what a line takes there is missing", link.display()));
        return (StepEnd::LeftOut(Cause::FilesNotHere), said);
    }
    (StepEnd::Collected, said)
}

// ---------------------------------------------------------------------------------------------------------------
// the run and its report

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepReport {
    pub number: usize,
    pub label: String,
    pub end: StepEnd,
    pub ms: u64,
    pub reason: String,
    /// Left out or run because its `if` is not known, or something stood in for what GitHub has.
    pub guess: bool,
    pub tail: Vec<String>,
    /// For a step that ran natively: why it did not run in a guest, from the closed list, or that no reason is known.
    pub lane: String,
    /// The outputs that azci itself gives the step, instead of a program.
    pub outputs: Option<Vec<(String, String)>>,
    /// For a step that was left out: whether the owner said that the job passes without it.
    pub agreed: Agreed,
}

impl StepReport {
    pub fn new(number: usize, label: &str, end: StepEnd, reason: &str) -> StepReport {
        StepReport { number, label: label.to_string(), end, ms: 0, reason: reason.to_string(), guess: false, tail: Vec::new(), lane: String::new(), outputs: None, agreed: Agreed::No }
    }

    /// Its entry in the list of what was left out.
    fn left(&self, cause: Cause) -> Left {
        Left { number: Some(self.number), step: self.label.clone(), cause, what: self.reason.clone(), agreed: self.agreed }
    }

    /// Its line in the log of the job.
    pub fn line(&self) -> String {
        let reason = if self.reason.is_empty() { String::new() } else { format!(": {}", self.reason) };
        format!("step {} {}: {}, {}{reason}", self.number, self.label, self.end.word(), seconds(self.ms))
    }

    fn set(&mut self, end: StepEnd, reason: String) {
        (self.end, self.reason) = (end, reason);
    }
}

/// A step that stops the job from running here, and what could help.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocker {
    pub number: usize,
    pub label: String,
    pub reason: String,
    /// The workaround entries that match the step: id, and whether the entry is available.
    pub workarounds: Vec<(String, bool)>,
    /// Why the step cannot run in a guest: one of the closed list with what shows it, or "unknown, needs a look" with the error.
    pub native: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub job: String,
    pub place: Place,
    pub steps: Vec<StepReport>,
    pub blockers: Vec<Blocker>,
    /// The jobs it waits for that did not run before it: counted as passed, said to be assumed.
    pub needs: Vec<String>,
    pub unresolved: Vec<String>,
    pub wall_ms: u64,
    /// What each step of `actions/cache` found and kept.
    pub caches: Vec<CacheNote>,
    /// The outputs of the job, for the jobs that need it, the names of those that nobody knows here, and what the steps wrote to
    /// `GITHUB_STEP_SUMMARY`.
    pub outputs: Value,
    pub outputs_open: Vec<String>,
    pub summary: String,
    /// A step asked GitHub or a host: the answer is another one the next time, though nothing here has changed.
    pub asked: bool,
    /// Whether its box had what the line in azci.json asks for.
    pub size: Size,
}

/// The directory cache for one key: what the restore found, and what the save did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheNote {
    pub key: String,
    pub what: String,
}

impl Report {
    pub fn verdict(&self) -> Verdict {
        end::judge(self.steps.iter().map(|step| step.end.part(|cause| step.left(cause))))
    }

    /// Every step that was left out.
    pub fn left_out(&self) -> Vec<Left> {
        self.steps.iter().filter_map(|step| if let StepEnd::LeftOut(cause) = step.end { Some(step.left(cause)) } else { None }).collect()
    }

    /// What the result rests on besides the steps that ran.
    pub fn basis(&self) -> Basis {
        Basis { assumed: !self.needs.is_empty() || self.steps.iter().any(|step| step.end == StepEnd::Assumed), approximated: self.steps.iter().any(|step| step.guess), asked: self.asked }
    }

    /// `passed`, `passed (assumed)`
    pub fn result(&self) -> String {
        let verdict = self.verdict();
        let less = match verdict {
            Verdict::Failed | Verdict::TimedOut => self.size.at_a_failure().map_or(String::new(), |less| format!(", {less}")),
            Verdict::Passed { .. } | Verdict::Partly(_) | Verdict::NotRun | Verdict::Cancelled | Verdict::Lost => String::new(),
        };
        format!("{} {}{less}", verdict.word(), self.basis().text()).replace(" ,", ",").trim_end().to_string()
    }

    /// Whether all of the job was tried here: `yes`, `partly` or `no`.
    pub fn ran(&self) -> &'static str {
        let is_missing = |step: &&StepReport| matches!(step.end, StepEnd::LeftOut(_) | StepEnd::CouldNotRun | StepEnd::NotReached);
        if !self.steps.iter().any(|step| step.end.has_run()) {
            "no"
        } else if self.steps.iter().find(is_missing).is_some() {
            end::Standing::Partly.word()
        } else {
            "yes"
        }
    }
}

/// How to run a job.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// The jobs whose artifacts are given, and the folder of each.
    pub assume: Vec<(String, PathBuf)>,
    /// The jobs that ran before this one in the same run: nothing of them is assumed.
    pub ran: Vec<String>,
    /// The steps that this job passes without, by their names, as azci.json says and the owner of this machine approved.
    pub pass_without: Vec<String>,
    /// The engine took too much memory before the first step: no step runs, and the first one that would says why.
    pub unready: Option<(crate::end::Full, runner::Preparing)>,
    /// Where `upload-artifact` steps put what they would send.
    pub collect: Option<PathBuf>,
    pub keep_going: bool,
    /// The most seconds of one step; without it the `timeout-minutes` of the job.
    pub step_limit_s: Option<u64>,
    /// The folder of the directory cache; without it the steps of `actions/cache` restore no entry and save none.
    pub dircache: Option<dircache::Shelf>,
    /// Every restore of the directory cache is a miss.
    pub no_cache: bool,
    /// The folder below which each run makes a folder of its own for the files of the seed cache, written before the first program
    /// step of a job (the lock files of the job pick them); without it nothing is written.
    pub seed_out: Option<PathBuf>,
    /// The tools of the store that the guest has, by name.
    pub tools: Vec<String>,
    /// The checkout that the guest gets a git repository of: set when a step runs git.
    pub repository: Option<PathBuf>,
    /// What each restore step of the step cache said ahead of the first step: the place of the step in the plan and the line.
    pub restored: Vec<(usize, String)>,
    /// What is known of the run: the commit, the ref, the event.
    pub facts: crate::github::Facts,
    /// The names of the secrets that the job was given.
    pub secret_names: Vec<String>,
    /// The word that counts as the token for GitHub at the door of a native job.
    pub own_token: Option<String>,
}

/// What a step that failed says about why: the program that is not there, a binary of another machine, no network, a file. `tail` is what the step
/// printed itself.
pub fn reason_of_failure(tail: &[String], place: Place) -> String {
    let lower: Vec<String> = tail.iter().map(|l| l.to_ascii_lowercase()).collect();
    let find = |words: &[&str]| lower.iter().position(|l| words.iter().any(|w| l.contains(w)));
    if let Some(at) = find(&["command not found"]) {
        let line = &tail[at];
        let program = line.split(": command not found").next().and_then(|head| head.rsplit([' ', ':']).next()).unwrap_or("a program");
        return format!("the program {program} is not {}", if place == Place::Guest { "in the guest" } else { "on this machine" });
    }
    if find(&["exec format error", "cannot execute binary file"]).is_some() {
        return "a program built for another machine (x86_64 or ARM code) cannot run in a WASM guest".to_string();
    }
    if find(&["could not resolve host", "temporary failure in name resolution", "network is unreachable", "failed to lookup address", "dns error", "name or service not known"]).is_some() {
        return "no network: a name does not resolve".to_string();
    }
    if find(&["not a git repository"]).is_some() {
        return "there is no git repository here (the folder has the files git tracks, not .git)".to_string();
    }
    if find(&["externally-managed-environment"]).is_some() {
        return "pip cannot install into this python (externally managed)".to_string();
    }
    if let Some(at) = find(&["no such file or directory"]) {
        return format!("a file is missing: {}", short_line(&tail[at]));
    }
    if let Some(at) = find(&["error"]) {
        return format!("the step printed: {}", short_line(&tail[at]));
    }
    match tail.last() {
        Some(line) => format!("the step ended with: {}", short_line(line)),
        None => "the step failed and printed nothing".to_string(),
    }
}

fn short_line(line: &str) -> String {
    let line: String = line.chars().filter(|c| !c.is_control()).collect();
    if line.chars().count() > MOST_LINE {
        format!("{}...", line.chars().take(MOST_LINE - 3).collect::<String>())
    } else {
        line
    }
}

/// The interpreter of a step as the reader of scripts knows it.
pub(crate) fn kind_of(interpreter: &str) -> Shell {
    if interpreter.starts_with("python") {
        Shell::Interpreter("python")
    } else {
        Shell::Bash
    }
}

/// The Wasmer package that has a program the steps of the plan run, and the step that runs it first. A package named with
/// `--use` is not added a second time.
pub fn packages_wanted(plan: &Plan, named: &[Package], tools: &[String]) -> Vec<(&'static str, usize)> {
    const PACKAGES: [(&str, &str); 2] = [("python3", "python/python"), ("python", "python/python")];
    // the python of the tool store is the pinned one
    if tools.iter().any(|tool| tool == "python") {
        return Vec::new();
    }
    let mut found: Vec<(&'static str, usize)> = Vec::new();
    for step in &plan.steps {
        let Some((script, interpreter)) = step.act.script() else { continue };
        let kind = kind_of(interpreter);
        for command in shell::commands(script, kind) {
            let program = shell::program_base(&command.program);
            for (name, package) in PACKAGES {
                let wanted = program == name || command.wrappers.iter().any(|w| w == name);
                if wanted && !named.iter().any(|named| matches!(named, Package::Registry(name) if name == package)) && !found.iter().any(|(p, _)| *p == package) {
                    found.push((package, step.number));
                }
            }
        }
    }
    found
}

/// The tools of the store that the steps of a job need besides those that are `named`, each with the number of the first step that needs it.
/// The base of every job is left out. Without a tool list there are none, and a line says so.
fn tools_wanted(workflow: &Workflow, job: &Job, root: &Path, named: &[String]) -> Vec<(String, usize)> {
    let catalogue = check::catalogue_of(&[]).and_then(|catalogue| if catalogue.is_empty() { Err(catalogue.source_or_none()) } else { Ok(catalogue) });
    let catalogue = match catalogue {
        Ok(catalogue) => catalogue,
        Err(why) => {
            crate::say(&format!("tools: only the ones that --tool names: {why}"));
            return Vec::new();
        }
    };
    let report = check::check_here(workflow, &catalogue, Some(root));
    tools_besides(check::tools_of_cell(&report, &catalogue, &job.id), named)
}

/// What is printed for a tool of [`tools_wanted`].
fn added_line(tool: &str, step: usize) -> String {
    format!("tool {tool} added: step {step} needs it")
}

/// `needed` (steps from 0) without the base of every job and the tools that are `named`, with the steps from 1.
fn tools_besides(needed: std::collections::BTreeMap<String, usize>, named: &[String]) -> Vec<(String, usize)> {
    let base = |tool: &str| matches!(tool, "wasmer" | "bash") || tool_use::BASE.iter().any(|base| base.tool == tool);
    needed.into_iter().filter(|(tool, _)| !base(tool) && !named.contains(tool)).map(|(tool, step)| (tool, step + 1)).collect()
}

/// Why a job has to run on the machine that starts the run: it asks the repository of the checkout. Another machine gets the files and
/// neither the history nor the branch nor the address it was cloned from, so the job would find other files there, or git would find
/// no change where there is one.
pub fn stays_with_the_repository(workflow: &Workflow, job: &Job, plan: Option<&Plan>, tools: &std::collections::BTreeSet<String>) -> Option<String> {
    if tools.contains("git") {
        return Some("its steps run git, and the repository is on the machine that starts the run".to_string());
    }
    if plan.is_some_and(|plan| asks_github(&plan.root, plan)) {
        return Some("its steps ask GitHub, and azci answers from the runs of the machine that starts the run".to_string());
    }
    let names = |step: &workflow::Step| match &step.what {
        What::Uses { action, with, .. } if action == "actions/checkout" => ["repository", "ref"].iter().any(|input| with.get(*input).is_some_and(|value| !value.trim().is_empty())),
        _ => false,
    };
    let other = plan.is_some_and(|plan| plan.steps.iter().any(|step| matches!(&step.act, Act::CheckoutOther(_) | Act::Checkout { unknown: Some(_), .. })));
    // a job that is too large for a list of its steps runs nowhere
    let named = export::flat(workflow, job).is_ok_and(|flat| flat.iter().any(|(step, ..)| names(step)));
    (other || named).then(|| "it checks out a repository or a ref by name, and the repository is on the machine that starts the run".to_string())
}

/// The one reason of the closed list why a step cannot run in a guest, found by reading its script alone, and what shows it.
/// `None`: no reason is known, so the step has to run in a guest. `wasm-lib-fails` is not found by reading: it needs a run
/// that failed, and is named with the library and the run.
pub fn guest_reason(script: &str, kind: Shell, lanes: &LaneModel) -> Option<(Reason, String)> {
    let commands = shell::commands(script, kind);
    let over = lanes.over_cap(&commands);
    if !over.is_empty() {
        // a crate is over the cap in more than one class of command (a test and a dev build): the largest is told
        let mut largest: std::collections::BTreeMap<&str, u64> = std::collections::BTreeMap::new();
        for c in &over {
            let peak = largest.entry(c.name.as_str()).or_default();
            *peak = (*peak).max(c.peak_mb);
        }
        let crates: Vec<String> = largest.iter().map(|(name, mb)| format!("{name} ({mb} MiB)")).collect();
        return Some((Reason::Memory, format!("{} over the {} MiB of a wasm instance; {}", crates.join(", "), lanes.cap_mb, lanes.source)));
    }
    commands.iter().find_map(check::reason_of_command)
}

/// The sentence for a step over the memory of a guest: the step, the heap it needs, the crate, and the two ways out: a native node, or the step
/// written as a native step (only a command that begins with `@linux` runs from the list of a node). `None` for a
/// step that fits in a guest.
pub fn memory_sentence(number: usize, script: &str, kind: Shell, lanes: &LaneModel) -> Option<String> {
    let over = lanes.over_cap(&shell::commands(script, kind));
    let largest = over.iter().max_by_key(|c| c.peak_mb)?;
    Some(format!(
        "step {number} needs about {} MiB ({}); a wasm guest has {} MiB: it runs on a native node, or as the step `@linux cargo ...` once the node ran `{}`",
        largest.peak_mb,
        largest.name,
        lanes.cap_mb,
        native_linux::allow_line("cargo")
    ))
}

/// The options that the node of the guest accepts and does not act on. Each of them ends a program that node of a runner of GitHub ends with an error.
static NODE_IGNORES: [&str; 6] = ["--permission", "--experimental-permission", "--disable-proto", "--test-coverage-lines", "--test-coverage-branches", "--test-coverage-functions"];

/// The first of [`NODE_IGNORES`] that a command of the script gives to node.
fn ignored_by_node(script: &str, kind: Shell) -> Option<&'static str> {
    let calls = shell::commands(script, kind).into_iter().filter(|command| shell::program_base(shell::unquote(&command.program)) == "node");
    let words: Vec<String> = calls.flat_map(|command| command.args.iter().map(|word| shell::unquote(word).to_string()).collect::<Vec<_>>()).collect();
    NODE_IGNORES.into_iter().find(|option| words.iter().any(|word| word.split('=').next() == Some(option)))
}

/// The files of `folder` that a script starts by their path (`./build.sh`) although nobody may execute them. Linux ends such a step with 126.
/// The engine starts them, because older programs in a guest lose the bit when they copy or unpack a file.
#[cfg(unix)]
fn started_without_x(script: &str, kind: Shell, folder: &Path) -> Vec<String> {
    use std::os::unix::fs::PermissionsExt;
    let named = |command: shell::Command| shell::unquote(&command.program).to_string();
    let by_path = |program: &String| program.contains('/') && !program.starts_with(['/', '~', '$']);
    // Only a path that stays inside the work folder is looked at, so a `../` climb or a link a step
    // left behind cannot make azci stat a file of the machine.
    let cannot = |program: &String| {
        fs::canonicalize(folder.join(program))
            .ok()
            .filter(|real| fs::canonicalize(folder).is_ok_and(|root| real.starts_with(root)))
            .and_then(|real| fs::metadata(real).ok())
            .is_some_and(|file| file.is_file() && file.permissions().mode() & 0o111 == 0)
    };
    shell::commands(script, kind).into_iter().map(named).filter(by_path).filter(cannot).collect()
}

#[cfg(not(unix))]
fn started_without_x(_script: &str, _kind: Shell, _folder: &Path) -> Vec<String> {
    Vec::new()
}

/// The sentence for a file that [`started_without_x`] names.
fn x_bit_sentence(number: usize, program: &str) -> String {
    let file = program.strip_prefix("./").unwrap_or(program);
    format!("step {number} starts {program}, which nobody may execute: on Linux the step would end with 126. `git update-index --chmod=+x {file}` repairs it (or chmod +x)")
}

/// Runs the plan. `found` are the workaround entries that match steps of this job (a step of a local action has none).
pub fn run(plan: &Plan, job: &Job, uploads: &[(String, String)], exec: &mut dyn Exec, options: &Options, found: &[workaround::Found]) -> Report {
    run_with(plan, job, uploads, exec, options, found, None)
}

/// [`run`], with the place where the actions of the marketplace come from.
pub fn run_with(plan: &Plan, job: &Job, uploads: &[(String, String)], exec: &mut dyn Exec, options: &Options, found: &[workaround::Found], actions: Option<&dyn action_live::Actions>) -> Report {
    let began = exec.now();
    let work = exec.work();
    let place = exec.place();
    // `timeout-minutes` of the job is for all of its steps together
    let time_of_job = Duration::from_secs(job.timeout_minutes.map_or(DEFAULT_LIMIT_S, |minutes| u64::from(minutes) * 60));
    let lanes = LaneModel::of_repository(&plan.root);
    let mut steps: Vec<StepReport> = Vec::new();
    let mut caches: Vec<CacheNote> = Vec::new();
    // the saves that wait for the end of the job: the key, the paths and the place in `caches`
    let mut saves: Vec<(String, Vec<String>, usize)> = Vec::new();
    // the variables that point the tools of the steps to the seeded files, found before the first step that runs a program
    let mut seeded: Option<Vec<(String, String)>> = None;
    let mut told_x_bit = std::collections::BTreeSet::new();
    // the folder of this run below `options.seed_out`; it is removed unread when the steps are done
    let mut seed_folder: Option<PathBuf> = None;
    let mut live = action_live::Live::new(plan, job, options, place, exec.places(), &work, actions);
    exec.begin(live.count());
    let mut asked = false;
    while let Some(mut planned) = live.next(&work) {
        if let Act::Asks(run, cause, why, gh) = &planned.act {
            let runs = exec.answers() && (!gh || options.tools.iter().any(|tool| tool == "gh"));
            planned.act = if runs { (**run).clone() } else { Act::LeftOut(*cause, why.clone()) };
        }
        let planned = &planned;
        let held = live.hold();
        let of_step = live.limit(options.step_limit_s.unwrap_or(DEFAULT_LIMIT_S));
        let left_s = time_of_job.saturating_sub(exec.now().saturating_duration_since(began)).as_secs();
        let limit_s = of_step.min(left_s);
        exec.grant(live.grant(planned));
        let mut report = StepReport { guess: planned.guess, ..StepReport::new(planned.number, &planned.label, StepEnd::CouldNotRun, "") };
        match (&planned.act, &held) {
            (_, Some(hold)) => report.set(hold.end(), hold.why().to_string()),
            (act, None) if act.needs_run() && options.unready.is_some() => {
                if let Some((full, preparing)) = &options.unready {
                    report.set(full.end(), preparing.text(*full));
                }
            }
            (act, None) if act.needs_run() && limit_s == 0 => report.set(StepEnd::JobTimedOut, format!("the {} minutes of the job were over", time_of_job.as_secs() / 60)),
            (Act::Skip(why), _) => report.set(StepEnd::Skipped, why.clone()),
            (Act::Own(why, outputs), _) => {
                report.set(StepEnd::Provided, why.clone());
                report.outputs = Some(outputs.clone());
            }
            (Act::Opens(action), _) if action.starts_with("./") => report.set(StepEnd::Provided, format!("the steps of the local action {action} follow")),
            (Act::Opens(action), _) => report.set(StepEnd::Provided, format!("the steps of the action {action} follow")),
            (Act::Foreign, _) => report.reason = "the action is not run here".to_string(),
            (Act::Action(call), _) => action_js::run(exec, call, planned.number, &mut report, limit_s),
            (Act::Restore { step, .. }, _) => {
                let line = options.restored.iter().find(|(number, _)| *number == planned.number).map(|(_, line)| line.clone());
                report.set(StepEnd::Provided, line.unwrap_or_else(|| format!("restore {}: runs ahead of the first step of the job", step.name)));
            }
            (Act::SaveStep { name }, _) => report.set(StepEnd::Provided, format!("save {name}: after the last step, when every step passed and the restore missed")),
            (Act::LeftOut(cause, why), _) => {
                report.set(StepEnd::LeftOut(*cause), why.clone());
                report.agreed = if cause.only_sends() && options.pass_without.contains(&report.label) { Agreed::InAzciJson } else { Agreed::No };
            }
            // a step that writes to GitHub was made a script or one that is left out
            (Act::Asks(_, _, why, _) | Act::NoRun(why), _) => report.reason = why.clone(),
            (Act::Checkout { whole, unknown, .. }, _) => {
                report.end = StepEnd::Provided;
                report.reason = match (place, &options.repository) {
                    (Place::Guest, Some(root)) => match repo_steps::give(root, &work, *whole) {
                        Ok(()) => "the guest has the files git tracks in this checkout, and a git repository of its commit".to_string(),
                        Err(why) => {
                            report.guess = true;
                            format!("the guest has the files git tracks in this checkout and no git repository: {why}")
                        }
                    },
                    (Place::Guest, None) => "the guest has the files git tracks in this checkout".to_string(),
                    (Place::Native, _) => "the folder the job runs in is this checkout".to_string(),
                };
                if let Some(reference) = unknown {
                    report.guess = true;
                    report.reason.push_str(&format!("; the ref {reference} is not known here"));
                }
            }
            // a native job runs in the checkout of the person: its repository and its files stay as they are. In a place of azci's own a folder can
            // take another repository
            (Act::CheckoutOther(other), _) if place == Place::Native && !(exec.has_own_place() && !matches!(other.path.trim_end_matches('/'), "" | ".")) => {
                report.reason = format!("{} is not checked out into {}: a native job runs in this checkout, and its files would be replaced", other.repository, other.path);
            }
            (Act::CheckoutOther(other), _) => match repo_steps::fetch(other, &work) {
                Ok(commit) => report.set(StepEnd::Provided, format!("{} at {commit} is in {}", other.repository, other.path)),
                Err(why) => report.reason = why,
            },
            (Act::StandIn { tools, asked, .. }, _) if place == Place::Guest && tools.iter().all(|tool| options.tools.iter().any(|have| have == tool)) => {
                // the tool has one version: a job that asks for one is not told that it got it
                report.guess = !asked.is_empty();
                let version = if asked.is_empty() { String::new() } else { format!(" ({asked} is asked for)") };
                report.set(StepEnd::Provided, format!("{} of the tool store stands in{version}", tools.join(" and ")));
            }
            (Act::StandIn { action, tools, asked, .. }, _) => match exec.stands_in(tools, asked) {
                Some(Ok(found)) => {
                    report.guess = !asked.is_empty();
                    let version = if asked.is_empty() { String::new() } else { format!(" ({asked} is asked for)") };
                    report.set(StepEnd::Provided, format!("{found} of this machine stands in{version}"));
                }
                other => report.reason = other.and_then(Result::err).unwrap_or_else(|| format!("the action {action} is not run here")),
            },
            (Act::Toolchain { command }, _) => match place {
                Place::Guest if options.tools.iter().any(|tool| tool == "cargo") => {
                    report.guess = true;
                    report.set(StepEnd::Provided, "cargo and rustc of the tool store stand in for the toolchain that the step names".to_string());
                }
                Place::Guest => report.set(StepEnd::LeftOut(Cause::NotSupported), "no toolchain is installed in a guest: a step that calls cargo or rustc fails there (--tool rustc --tool cargo gives them)".to_string()),
                Place::Native => {
                    run_script(exec, plan, live.image(), planned, &mut report, command, "bash -e", &[], None, limit_s);
                    if report.end == StepEnd::Passed {
                        report.set(StepEnd::Provided, "installed with rustup".to_string());
                    }
                }
            },
            (Act::Cache { key, paths, restore: false, save: true, .. }, _) if !live.has_stopped() && secret_in_cache(exec, &work, paths).is_some() => {
                report.set(StepEnd::Provided, secret_in_cache(exec, &work, paths).unwrap_or_default());
                caches.push(CacheNote { key: key.clone(), what: report.reason.clone() });
            }
            (Act::Cache { key, restore_keys, paths, restore, save, left_out }, _) => {
                let (reason, outputs) = cache_step(options, &work, key, restore_keys, paths, (*restore, *save), *left_out, live.has_stopped(), &mut caches, &mut saves);
                report.set(StepEnd::Provided, reason);
                report.outputs = Some(outputs);
            }
            (Act::Download { name, pattern, path, merge }, _) => {
                let (end, reason) = download(options, uploads, &work, name, pattern, path, *merge);
                report.set(end, reason);
            }
            (Act::Upload { name, paths, must, hidden }, _) => match &options.collect {
                Some(into) => {
                    // beside the artifacts of the job until it is whole and was searched: nobody finds it there
                    let part = into.parent().unwrap_or(Path::new("")).join(format!(".part-{}-{}-{}", into.file_name().unwrap_or_default().to_string_lossy(), std::process::id(), planned.number));
                    let _ = fs::remove_dir_all(&part);
                    let (mut end, mut reason) = collect(&part, &work, name, paths, *hidden, exec.seen());
                    // with a link that nobody followed the files that were found are kept all the same
                    let looked = matches!(end, StepEnd::Collected | StepEnd::LeftOut(Cause::FilesNotHere));
                    let empty = looked && fs::read_dir(part.join(name)).map_or(true, |mut files| files.next().is_none());
                    if empty {
                        // GitHub makes no artifact then, and the step is green unless `if-no-files-found` says error
                        let none = format!("no file was found for the artifact {name} ({}): there is none", paths.join(", "));
                        reason = if end == StepEnd::Collected { none } else { format!("{none}; {reason}") };
                        if *must {
                            end = StepEnd::Failed;
                        }
                    }
                    let holds = if looked { exec.secret_in(&part.join(name)) } else { Ok(None) };
                    let place = |file: &Path| file.strip_prefix(part.join(name)).unwrap_or(file).display().to_string();
                    let mut notes = Vec::new();
                    let found = match holds {
                        Ok(Some((secret, file))) if exec.is_strict(&secret) => Some(format!("the secret {secret} is in {} of the artifact {name}", place(&file))),
                        Ok(Some((secret, file))) => {
                            notes.push(format!("the secret {secret} is in {} of it", place(&file)));
                            None
                        }
                        Ok(None) => None,
                        Err(why) => Some(why),
                    };
                    if let (None, true, Ok(Some((secret, file)))) = (&found, looked, exec.stand_in_in(&part)) {
                        report.guess = true;
                        notes.push(format!("{} of it has a stand-in where GitHub has the value of the secret {secret}", place(&file)));
                    }
                    if found.is_none() && looked && !empty {
                        match move_into(&part.join(name), into, name) {
                            Ok(of_git) => {
                                if of_git > 0 {
                                    notes.push(step_place::git_left_out(of_git));
                                }
                                reason = notes.iter().fold(reason.replace(&part.display().to_string(), &into.display().to_string()), |text, note| format!("{text}; {note}"));
                            }
                            Err(why) => (end, reason) = (StepEnd::CouldNotRun, why),
                        }
                    }
                    let _ = fs::remove_dir_all(&part);
                    if let Some(why) = found {
                        (end, reason) = (StepEnd::NoResult, format!("{why}: nothing of it was kept"));
                    }
                    report.set(end, reason);
                }
                None => report.set(StepEnd::Provided, "not uploaded: nothing leaves this machine (--collect DIR keeps the files)".to_string()),
            },
            (Act::Run { script, interpreter, env, dir, .. }, _) => {
                let too_big = if place == Place::Guest { memory_sentence(planned.number, script, kind_of(interpreter), &lanes) } else { None };
                match (too_big, options.keep_going) {
                    (Some(sentence), false) => report.reason = sentence,
                    (too_big, _) => {
                        let mut seed_note = String::new();
                        if let (Some(root), None) = (&options.seed_out, &seeded) {
                            let wants = Seeds { files: !options.no_cache, git: options.tools.iter().any(|tool| tool == "cargo") };
                            let (found, lines) = seed_before_step(exec, root, &work, place, &wants, &mut seed_folder);
                            for text in &lines {
                                crate::say(text);
                            }
                            seed_note = lines.join("; ");
                            seeded = Some(found);
                        }
                        if place == Place::Guest {
                            let folder = dir.as_deref().map_or_else(|| work.clone(), |dir| work.join(dir));
                            for program in started_without_x(script, kind_of(interpreter), &folder) {
                                if told_x_bit.insert(program.clone()) {
                                    crate::say(&x_bit_sentence(planned.number, &program));
                                }
                            }
                        }
                        let merged: Vec<(String, String)> = env.iter().cloned().chain(seeded.iter().flatten().cloned()).collect();
                        run_script(exec, plan, live.image(), planned, &mut report, script, interpreter, &merged, dir.as_deref(), limit_s);
                        if !seed_note.is_empty() {
                            report.reason = if report.reason.is_empty() { seed_note } else { format!("{}; {seed_note}", report.reason) };
                        }
                        if let Some(sentence) = too_big {
                            let said = format!("{sentence}; --keep-going runs it in this guest");
                            report.reason = if report.reason.is_empty() { said } else { format!("{}; {said}", report.reason) };
                        }
                        if place == Place::Native {
                            report.lane = match guest_reason(script, kind_of(interpreter), &lanes) {
                                Some((reason, why)) => format!("native because {}: {why}", reason.name()),
                                None => "native with no reason known: unknown, needs a look (try it in a guest)".to_string(),
                            };
                        }
                    }
                }
            }
        }
        let said = exec.at_the_door();
        asked |= said.asked;
        told_by_the_door(said, &mut report);
        if report.end == StepEnd::TimedOut && left_s < of_step {
            report.set(StepEnd::JobTimedOut, format!("the {} minutes of the job were over: {}", time_of_job.as_secs() / 60, report.reason));
        }
        live.done(planned, &mut report, exec);
        exec.progress(&report);
        steps.push(report);
    }
    let action_live::Outputs { known: mut outputs, open: outputs_open, mut notes } = live.outputs(job, &work);
    let held: Vec<(String, String)> = outputs.as_object().into_iter().flatten().filter_map(|(name, value)| Some((name.clone(), exec.secret_in_text(&format!("{name} {}", value.as_str()?))?))).collect();
    for (name, secret) in held {
        // another job could have the network that this one had not
        if let Some(outputs) = outputs.as_object_mut() {
            outputs.remove(&name);
        }
        if !exec.is_strict(&secret) {
            notes.push(format!("the output {name} of the job holds the secret {secret} and is left out"));
            continue;
        }
        steps.push(StepReport::new(steps.len() + 1, "the outputs of the job", StepEnd::NoResult, &format!("{name} holds the secret {secret}: it is not handed on")));
    }
    let wall_ms = u64::try_from(exec.now().saturating_duration_since(began).as_millis()).unwrap_or(u64::MAX);
    let mut report = Report { job: job.id.clone(), place, steps, blockers: Vec::new(), needs: job.needs.iter().filter(|need| !options.ran.contains(need)).cloned().collect(), unresolved: Vec::new(), wall_ms, caches: Vec::new(), outputs, outputs_open, summary: String::new(), asked, size: exec.size() };
    // what `actions/cache` saves after the last step, when the files of the job are whole
    if report.verdict().keeps_files() {
        if let Some(shelf) = &options.dircache {
            for (key, paths, at) in saves {
                if let Some(why) = secret_in_cache(exec, &work, &paths) {
                    caches[at].what = format!("{}; {why}", caches[at].what);
                    continue;
                }
                let said = match shelf.save(&key, &paths, &work, dircache::MOST_ENTRY_BYTES) {
                    Ok(dircache::Saved::Stored(bytes)) => format!("saved {bytes} bytes"),
                    Ok(dircache::Saved::Exists) => "an entry with this key is kept already".to_string(),
                    Ok(dircache::Saved::TooBig(bytes)) => format!("not saved: {bytes} bytes are more than an entry may have"),
                    Ok(dircache::Saved::Absent) => "not saved: none of the paths is there".to_string(),
                    Err(why) => format!("not saved: {why}"),
                };
                caches[at].what = format!("{}; {said}", caches[at].what);
            }
        }
    }
    if let (Some(root), Some(folder)) = (&options.seed_out, &seed_folder) {
        if let Err(why) = crate::cache_seed::remove_run_folder(root, folder) {
            crate::say(&format!("seed: the folder of this run stays: {why}"));
        }
    }
    let unresolved = if plan.unknown == Unknown::Block { live.unresolved.clone() } else { plan.unresolved.clone() };
    report.blockers = blockers_of(&report.steps, plan, found, job, &lanes);
    report.unresolved = unresolved.into_iter().chain(notes).collect();
    (report.caches, report.summary) = (caches, live.summary);
    report
}

/// Why the folders of a cache are not kept: a job that has the network could take them.
fn secret_in_cache(exec: &dyn Exec, work: &Path, paths: &[String]) -> Option<String> {
    paths.iter().filter(|path| work.join(path).symlink_metadata().is_ok()).find_map(|path| match exec.secret_in(&work.join(path)) {
        Ok(found) => found.filter(|(secret, _)| exec.is_strict(secret)).map(|(secret, _)| format!("not saved: the secret {secret} is in {path}")),
        Err(why) => Some(format!("not saved: {why}")),
    })
}

/// Puts what a step did at the door of the job into its report. One that sent a secret to where that may not go has no result, whatever it made of
/// the answer.
fn told_by_the_door(said: crate::door::Said, report: &mut StepReport) {
    let mut notes: Vec<String> = Vec::new();
    let mut part = |front: &str, list: &std::collections::BTreeSet<String>| {
        if !list.is_empty() {
            notes.push(format!("{front}{}", list.iter().cloned().collect::<Vec<_>>().join("; ")));
        }
    };
    part("", &said.stopped);
    part("", &said.notes);
    part("written: ", &said.wrote);
    part("not as at GitHub: ", &said.unknown);
    part("closed: ", &said.refused);
    if !notes.is_empty() {
        let notes = notes.join("; ");
        report.reason = if report.reason.is_empty() { notes } else { format!("{}; {notes}", report.reason) };
    }
    // at GitHub the step would have got an answer: what it made of a refusal is not its result there
    report.guess |= !said.unknown.is_empty() || !said.refused.is_empty();
    if !said.stopped.is_empty() {
        report.end = StepEnd::NoResult;
    }
}

/// What a job gets before its first step.
struct Seeds {
    /// The files of its lock files that the cache has.
    files: bool,
    /// The packages that cargo takes from git.
    git: bool,
}

/// The seeded files for the steps of a job: a folder of this run, the files the lock files of `work` pick, and for a guest the folder
/// set read-only and its variables in the paths of the guest. A failure is a line and no variables.
fn seed_before_step(exec: &mut dyn Exec, root: &Path, work: &Path, place: Place, wants: &Seeds, made: &mut Option<PathBuf>) -> (Vec<(String, String)>, Vec<String>) {
    let folder = match crate::cache_seed::run_folder(root) {
        Ok(folder) => folder,
        Err(why) => return (Vec::new(), vec![format!("seed: skipped: {why}")]),
    };
    *made = Some(folder.clone());
    let (mut found, mut lines) = if wants.files { crate::cache_seed::before_step(work, &folder) } else { Default::default() };
    if wants.git {
        let (more, said) = exec.git_packages(work, &folder);
        found.extend(more);
        lines.extend(said);
    }
    if place == Place::Native || found.is_empty() {
        return (found, lines);
    }
    match crate::cache_seed::make_read_only(&folder) {
        Ok(()) => {
            exec.seeded(&folder);
            (crate::cache_seed::for_guest(&folder, &found), lines)
        }
        Err(why) => (Vec::new(), vec![format!("seed: skipped: {why}")]),
    }
}

/// One step of `actions/cache`: the restore at the step, the save at the end of the job (at the step for `actions/cache/save`). What it says, and
/// its outputs.
#[allow(clippy::too_many_arguments)]
fn cache_step(
    options: &Options,
    work: &Path,
    key: &str,
    restore_keys: &[String],
    paths: &[String],
    (restore, save): (bool, bool),
    left_out: usize,
    stopped: bool,
    caches: &mut Vec<CacheNote>,
    saves: &mut Vec<(String, Vec<String>, usize)>,
) -> (String, Vec<(String, String)>) {
    let Some(shelf) = &options.dircache else {
        return ("there is no folder for the directory cache".to_string(), dircache::outputs(key, None));
    };
    let outside = if left_out > 0 { format!(" (not kept: {left_out} outside the job's folder)") } else { String::new() };
    let mut said = String::new();
    let mut outputs = dircache::outputs(key, None);
    if restore {
        let found = (!options.no_cache).then(|| shelf.lookup(key, restore_keys, paths));
        let (found, exact) = match found {
            Some((dircache::Hit::Exact, cache)) => (Some((key.to_string(), cache)), true),
            Some((dircache::Hit::Prefix(matched), cache)) => (Some((matched, cache)), false),
            Some((dircache::Hit::Miss, _)) | None => (None, false),
        };
        match found {
            Some((entry, cache)) => match cache.restore(&entry, paths, work) {
                Ok(bytes) => {
                    // a path that is not kept here is not there: the step that makes it has to run
                    outputs = dircache::outputs(key, Some((&entry, left_out == 0)));
                    said = if exact { format!("hit: {bytes} bytes restored") } else { format!("restored from the key {}: {bytes} bytes", dircache::short_key(&entry)) };
                }
                Err(why) => said = format!("miss: {why}"),
            },
            None => said = if options.no_cache { "miss: --no-cache".to_string() } else { "miss".to_string() },
        }
        // GitHub saves a key only when it did not hit exactly
        if save && !exact && !stopped {
            saves.push((key.to_string(), paths.to_vec(), caches.len()));
        }
        caches.push(CacheNote { key: key.to_string(), what: said.clone() });
    } else if save && !stopped {
        let result = match shelf.save(key, paths, work, dircache::MOST_ENTRY_BYTES) {
            Ok(dircache::Saved::Stored(bytes)) => format!("saved {bytes} bytes"),
            Ok(dircache::Saved::Exists) => "an entry with this key is kept already".to_string(),
            Ok(dircache::Saved::TooBig(bytes)) => format!("not saved: {bytes} bytes are more than an entry may have"),
            Ok(dircache::Saved::Absent) => "not saved: none of the paths is there".to_string(),
            Err(why) => format!("not saved: {why}"),
        };
        caches.push(CacheNote { key: key.to_string(), what: result.clone() });
        said = result;
    }
    (format!("{key}: {said}{outside}"), outputs)
}

#[allow(clippy::too_many_arguments)]
fn run_script(exec: &mut dyn Exec, plan: &Plan, image: Option<&workflow::Image>, planned: &Planned, report: &mut StepReport, script: &str, interpreter: &str, env: &[(String, String)], dir: Option<&str>, limit_s: u64) {
    let work = exec.work();
    let number = planned.number;
    // a native step that runs cargo test names its run: the test binaries it compiles wait in the cache until the tests have passed. Then azci
    // starts them on this machine to list their tests: never those of a box
    let pending = (exec.place() == Place::Native && !exec.has_own_place() && crate::rustc_cache::runs_tests(script)).then(crate::rustc_cache::new_run_id);
    let mut step_env = env.to_vec();
    if let Some(run) = &pending {
        step_env.push((crate::rustc_cache::PENDING_VARIABLE.to_string(), run.clone()));
    }
    if let Some(link) = ["script", "step"].iter().find_map(|kind| link_on_the_way(&work, &format!("{WORK}/{kind}.{number}.sh"))) {
        report.set(StepEnd::CouldNotRun, format!("the script could not be written: {} is a link", link.display()));
        return;
    }
    let _ = fs::remove_file(work.join(missing_file(number)));
    // through open folders: a step before this one can have put a link in the place of the folder of the scripts
    let put = |name: String, text: String| step_place::stream_below(&work, &format!("{WORK}/{name}"), &mut text.as_bytes(), 0o644);
    let docker = match docker_of_step(plan, image, exec.place(), script, interpreter).and_then(|(functions, line)| match functions {
        Some(functions) => step_place::stream_below(&work, docker_run::FILE, &mut functions.as_bytes(), 0o644).map(|_| line),
        None => Ok(line),
    }) {
        Ok(line) => line,
        Err(why) => return report.set(StepEnd::CouldNotRun, why),
    };
    let written = put(format!("script.{number}.sh"), format!("{script}\n"))
        .and_then(|()| put(format!("step.{number}.sh"), wrapper_text(plan.arch, exec.place(), &docker, &plan.job_env, number, interpreter, &step_env, dir)));
    if let Err(why) = written {
        return report.set(StepEnd::CouldNotRun, format!("the script could not be written: {why}"));
    }
    let flags = image.iter().flat_map(|image| &image.flags).map(String::as_str);
    let names = crate::ci_secrets::marked_in(plan.job_env.iter().chain(&step_env).map(|(_, value)| value.as_str()).chain(flags));
    // PowerShell and Python name their programs in another way
    let runs = if matches!(kind_of(interpreter), shell::Shell::Bash) { exec.judge(script, dir) } else { Ok(Runs::Itself) };
    let emulated = match &runs {
        Ok(Runs::Emulated(by)) => Some(by.clone()),
        Ok(Runs::Itself) | Err(_) => None,
    };
    let ran = runs.and_then(|_| exec.give(&names)).and_then(|()| exec.run(&format!("bash {WORK}/step.{number}.sh"), limit_s));
    let (notes, refused) = if docker.is_empty() { (Vec::new(), Vec::new()) } else { (docker_run::take_lines(&work, docker_run::NOTES), docker_run::take_lines(&work, docker_run::REFUSED)) };
    match ran {
        Ok(mut ran) => {
            report.ms = ran.ms;
            report.tail = std::mem::take(&mut ran.tail);
            let nothing = said::Said::default();
            let (said, unread) = match &ran.said {
                Heard::Whole(said) => (said, None),
                Heard::Unread(why) => (&nothing, Some(why)),
            };
            // a guest has fewer programs than the machine the step was written for: a step that went on without one has no result
            let missing = if exec.place() == Place::Guest { missing_program(&work, number, said) } else { None };
            if let Some(run) = &pending {
                crate::rustc_cache::settle(run, ran.exit == Some(0), script);
            }
            if let (Some(0), Some(program)) = (ran.exit, &missing) {
                report.set(StepEnd::NoResult, format!("the program {program} is not in the guest, and the step ended with exit 0 without it: that is no result"));
            } else if let (Some(0), Some(line), Place::Guest) = (ran.exit, &said.interactive, exec.place()) {
                // the engine says of every input that it is a terminal: `python3 - <<'PY'` prints an error and goes on
                report.set(StepEnd::NoResult, format!("exit 0, but a program read its script as an interactive terminal, where an error ends nothing: \"{line}\": that is no result. A script in a file has one"));
            } else if let (Some(0), Some(why), Place::Guest) = (ran.exit, unread, exec.place()) {
                // in a guest the status can be a lie, and the output is what would show it
                report.set(StepEnd::NoResult, format!("exit 0, but {why}: whether it says that something failed is not known, and that is no result"));
            } else if let (Some(0), Some(option), Place::Guest) = (ran.exit, ignored_by_node(script, kind_of(interpreter)), exec.place()) {
                report.set(StepEnd::NoResult, format!("the node of the guest takes {option} and does nothing with it: exit 0 is no result. Run the job natively, or leave the option out"));
            } else if ran.exit == Some(0) {
                let below = swallow::below(&work);
                // a script is named from the folder of the step
                let read = |path: &str| dir.and_then(|dir| below(&format!("{}/{path}", dir.trim_end_matches('/')))).or_else(|| below(path));
                let (end, text) = judge_output(said, planned, script, interpreter, exec.place(), &read);
                report.set(end, unread.cloned().unwrap_or(text));
            } else {
                report.set(ran.end_of_failure(false), ran.why(|| reason_of_failure(&report.tail, exec.place())));
                if let Some(program) = missing.filter(|program| !report.reason.contains(program.as_str())) {
                    report.reason.push_str(&format!("; the program {program} is not in the guest"));
                }
                if let Some(why) = exec.foreign(&report.tail, dir) {
                    report.reason.push_str(&format!("; {why}"));
                }
                if let Some(code) = ran.log {
                    report.reason.push_str(&format!("; the whole log: azci logs {code}"));
                }
            }
            if let Some(by) = &emulated {
                let after = if report.reason.is_empty() { "" } else { "; " };
                report.reason.push_str(&format!("{after}emulated: {by}"));
            }
        }
        Err(why) => {
            if let Some(run) = &pending {
                crate::rustc_cache::settle(run, false, script);
            }
            report.set(StepEnd::CouldNotRun, format!("the step could not be started: {why}"));
        }
    }
    if let (Some(first), true) = (refused.first(), report.end.has_run()) {
        // a script can hide the exit code (`if docker run ...`, `|| true`, `$(...)`): what was not run has no result
        if report.end == StepEnd::Passed {
            report.reason = format!("azci docker: {first}: the step went on without it, and that is no result");
        } else if !report.reason.contains(first.as_str()) {
            report.reason.push_str(&format!("; azci docker: {first}"));
        }
        report.end = StepEnd::NoResult;
    }
    if !notes.is_empty() {
        // another version than the one that was asked for: the step is a guess
        report.guess = true;
        let notes = notes.join("; ");
        report.reason = if report.reason.is_empty() { notes } else { format!("{}; {notes}", report.reason) };
    }
}

/// What the shell of a step needs for `docker`: the text of the functions, and the lines that load them. A job with a container has them in
/// every step, any other job in the steps that call `docker`.
fn docker_of_step(plan: &Plan, image: Option<&workflow::Image>, place: Place, script: &str, interpreter: &str) -> Result<(Option<String>, String), String> {
    if place != Place::Guest || (image.is_none() && !docker_run::calls_docker(&plan.root, script, kind_of(interpreter))) {
        return Ok((None, String::new()));
    }
    let table = crate::docker_image::Table::of(&plan.root)?;
    let mut lines = format!(". \"$PWD/{}\" || exit 125\n", docker_run::FILE);
    if let Some(image) = image {
        docker_run::of_job(&table, &image.name, &image.flags)?;
        let words: Vec<String> = [&image.name].into_iter().chain(&image.flags).map(|word| crate::ci_secrets::shell_value(word)).collect();
        lines.push_str(&format!("azci_docker_job {} || exit 125\n", words.join(" ")));
        // the folder of the checkout in a container of GitHub
        lines.push_str("azci_docker_here=${GITHUB_REPOSITORY-}; azci_docker_here=${azci_docker_here##*/}; [ -z \"$azci_docker_here\" ] || { mkdir -p \"/__w/$azci_docker_here\" && ln -sfn \"$PWD\" \"/__w/$azci_docker_here/$azci_docker_here\"; } || exit 125\n");
    }
    Ok((Some(docker_run::functions(&table)), lines))
}

/// The steps that stop the job from running here.
fn blockers_of(steps: &[StepReport], plan: &Plan, found: &[workaround::Found], job: &Job, lanes: &LaneModel) -> Vec<Blocker> {
    steps
        .iter()
        .filter(|s| s.end.is_a_blocker())
        .map(|s| {
            let raw = plan.steps.iter().find(|p| p.number == s.number).and_then(|p| p.raw);
            let workarounds = found
                .iter()
                .filter(|f| f.cell == job.id && Some(f.step) == raw)
                .map(|f| (f.id.clone(), f.available))
                .collect();
            let planned = plan.steps.iter().find(|p| p.number == s.number);
            let native = match planned.and_then(|p| p.act.script()).and_then(|(script, interpreter)| guest_reason(script, kind_of(interpreter), lanes)) {
                Some((reason, why)) => format!("{}: {why}", reason.name()),
                None => format!("unknown, needs a look: {}", s.reason),
            };
            Blocker { number: s.number, label: s.label.clone(), reason: s.reason.clone(), workarounds, native }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------------------------
// the report as text and as json

fn workarounds_text(list: &[(String, bool)]) -> String {
    if list.is_empty() {
        return "no workaround entry matches".to_string();
    }
    let words: Vec<String> = list.iter().map(|(id, available)| format!("{id} ({})", if *available { "available" } else { "not available yet" })).collect();
    format!("a workaround entry matches: {}", words.join(", "))
}

/// The reasons of the blockers and of the steps that ran natively, as `memory 1, unknown 2`.
pub fn reasons_text(report: &Report) -> String {
    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let word = |text: &str| -> String {
        let first = text.split(':').next().unwrap_or("").trim();
        if Reason::parse(first).is_some() {
            first.to_string()
        } else {
            "unknown".to_string()
        }
    };
    for blocker in &report.blockers {
        *counts.entry(word(&blocker.native)).or_default() += 1;
    }
    for step in report.steps.iter().filter(|s| !s.lane.is_empty()) {
        let reason = step.lane.strip_prefix("native because ").unwrap_or("unknown");
        *counts.entry(word(reason)).or_default() += 1;
    }
    if counts.is_empty() {
        return "none".to_string();
    }
    counts.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(", ")
}

/// One line: the job, whether it ran, where, how long, the result, the first blocker and what was left out.
pub fn line(report: &Report) -> String {
    let verdict = report.verdict();
    let left = match &verdict {
        Verdict::Partly(left) => format!(" | left out: {}", end::told(left)),
        Verdict::Passed { without } if !without.is_empty() => format!(" | passed without: {}", end::told(without)),
        Verdict::Passed { .. } | Verdict::Failed | Verdict::TimedOut | Verdict::NotRun | Verdict::Cancelled | Verdict::Lost => String::new(),
    };
    let first = report.blockers.first().map_or(String::new(), |b| format!(" | first blocker: step {} {}", b.number, b.reason));
    format!(
        "JOB {} | ran: {} | {} | {} | {} | blockers: {} | reasons: {}{}{left}",
        report.job,
        report.ran(),
        report.place.word(),
        seconds(report.wall_ms),
        report.result(),
        report.blockers.len(),
        reasons_text(report),
        first
    )
}

pub fn text(report: &Report) -> String {
    let mut out = String::new();
    out.push_str(&format!("job {} in a {}: {}\n", report.job, report.place.word(), report.result()));
    if !report.needs.is_empty() {
        out.push_str(&format!("the jobs it waits for are assumed, not run: {}\n", report.needs.join(", ")));
    }
    for step in &report.steps {
        let guess = if matches!(step.end, StepEnd::LeftOut(_)) && step.agreed == Agreed::InAzciJson {
            " (the job passes without it: azci.json)"
        } else if step.end == StepEnd::LetPass {
            " (continue-on-error)"
        } else if step.guess {
            " (approximated)"
        } else {
            ""
        };
        let time = if step.ms > 0 { format!(" {}", seconds(step.ms)) } else { String::new() };
        out.push_str(&format!("  step {:>2} {}: {}{}{}", step.number, step.label, step.end.word(), time, guess));
        if !step.reason.is_empty() {
            out.push_str(&format!("  [{}]", step.reason));
        }
        if !step.lane.is_empty() {
            out.push_str(&format!("  [{}]", step.lane));
        }
        out.push('\n');
        if step.end.is_a_blocker() {
            for line in step.tail.iter().rev().take(8).rev() {
                out.push_str(&format!("        | {}\n", short_line(line)));
            }
        }
    }
    for line in &report.unresolved {
        out.push_str(&format!("  {line}\n"));
    }
    for blocker in &report.blockers {
        out.push_str(&format!(
            "blocker: step {} {}: {}; reason for the native lane: {}; {}\n",
            blocker.number,
            blocker.label,
            blocker.reason,
            blocker.native,
            workarounds_text(&blocker.workarounds)
        ));
    }
    out.push_str(&line(report));
    out.push('\n');
    out
}

pub fn json(report: &Report) -> Value {
    let mut out = json!({
        "job": report.job,
        "place": report.place.word(),
        "ran": report.ran(),
        "result": report.verdict().word(),
        // every step that was left out, also of a job that failed
        "left_out": end::left_to_json(&report.left_out()),
        "wall_ms": report.wall_ms,
        "less": report.size.to_json(),
        "needs_assumed": report.needs,
        "unresolved": report.unresolved,
        "steps": report.steps.iter().map(|s| json!({
            "n": s.number,
            "label": s.label,
            "state": s.end.tag(),
            "ms": s.ms,
            "reason": s.reason,
            "approximated": s.guess,
            "lane": s.lane,
        })).collect::<Vec<_>>(),
        "outputs": report.outputs,
        "outputs_open": report.outputs_open,
        "summary": report.summary,
        "caches": report.caches.iter().map(|c| json!({ "key": c.key, "what": c.what })).collect::<Vec<_>>(),
        "blockers": report.blockers.iter().map(|b| json!({
            "n": b.number,
            "label": b.label,
            "reason": b.reason,
            "native": b.native,
            "workarounds": b.workarounds.iter().map(|(id, available)| json!({ "id": id, "available": available })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    });
    report.basis().put_into(&mut out);
    out
}

// ---------------------------------------------------------------------------------------------------------------
// the command

const USAGE: &str = "usage: azci job <file.yml> <job> [--assume JOB=DIR]... [--ran JOB]... [--collect DIR] [--native] [--no-cache] [--cell VALUE] [--unknown run|skip] [--keep-going] [--step-limit SECONDS] [--json] [--json-to FILE] [--use PKG]... [--tool NAME]... [--engine E] [--metrics-to PLACE] [--bust-cache NAME,NAME|all] [--forge NODE] [--allow-public]";

/// The workarounds that the steps of a run came across, as `(step, id, value)` of the record of a run. The value is 0 when
/// the entry keeps the result the same, 1 when it approximates, 2 when it is not available yet. A step that did not run
/// came across none.
fn used_workarounds(report: &Report, plan: &Plan, job: &Job, found: &[workaround::Found]) -> Vec<(usize, String, i64)> {
    let mut used = Vec::new();
    for step in report.steps.iter().filter(|s| s.end.has_run()) {
        let raw = plan.steps.iter().find(|p| p.number == step.number).and_then(|p| p.raw);
        for entry in found.iter().filter(|f| f.cell == job.id && Some(f.step) == raw) {
            let value = if !entry.available {
                2
            } else if entry.keeps == workaround::Keeps::Same {
                0
            } else {
                1
            };
            used.push((step.number, entry.id.clone(), value));
        }
    }
    used
}

/// The record of a job that has run.
struct Recorded {
    run: String,
    /// The steps that `azci report` has numbers of.
    steps: usize,
    samples: usize,
    /// What `azci explain` reads.
    workarounds: usize,
}

impl Recorded {
    /// Its lines on the screen: each names a command that has something to show.
    fn lines(&self) -> Vec<String> {
        let run = &self.run;
        let numbers = if self.steps == 0 { format!("run {run}: no step was measured") } else { format!("run {run}: {} steps, {} samples: azci report {run}", self.steps, self.samples) };
        let workarounds = (self.workarounds > 0).then(|| format!("run {run}: {} workaround records of the steps: azci explain {run}", self.workarounds));
        std::iter::once(numbers).chain(workarounds).collect()
    }
}

/// Puts the numbers of the steps that ran, from the guest job of each, and the workarounds that they came across into `recorder`.
fn record(store: &Store, recorder: &metrics_flow::Recorder, measured: &[(usize, Code)], used: &[(usize, String, i64)]) -> Recorded {
    for (step, job) in measured {
        recorder.read_here(store, job.value(), *step);
    }
    for (step, id, value) in used {
        recorder.workaround(metrics_flow::LOCAL, *step, id, *value);
    }
    let (steps, samples) = recorder.finish().map_or((0, 0), |report| (report.steps.len(), report.samples));
    Recorded { run: recorder.run.clone(), steps, samples, workarounds: used.len() }
}

/// Makes the record of a job: in the place that `--metrics-to` named, where `asked` is open since before the first step, else on this machine for a
/// job that came across workarounds. A job that has neither makes none.
fn record_job(store: &Store, root: &Path, asked: Option<metrics_flow::Recorder>, hidden: Vec<String>, measured: &[(usize, Code)], used: &[(usize, String, i64)]) -> Result<Option<Recorded>, String> {
    let recorder = match asked {
        Some(recorder) => Some(recorder),
        None if used.is_empty() => None,
        None => metrics_cmd::open(store, Some(root), None, hidden)?,
    };
    Ok(recorder.map(|recorder| record(store, &recorder, measured, used)))
}

/// What is read of a workflow file for one job.
struct ReadAsk<'a> {
    file: &'a str,
    job_name: &'a str,
    cell: Option<&'a str>,
    unknown: Unknown,
    root: &'a Path,
    /// The names of the secrets that the job is given.
    secrets: &'a [String],
    /// The word that a native job has as its token for GitHub.
    token: Option<&'a str>,
    /// Which kept things the job may write.
    kept_for: &'a KeptFor,
}

/// Reads the file and plans the job. `facts` are what is known about the run besides the file: the outputs of the restore steps
/// that ran, as `steps.ID.outputs.NAME`. The job is `workflow.jobs[at]`.
fn read_plan(ask: &ReadAsk<'_>, facts: &[(String, String)], say_cells: bool) -> Result<(Workflow, usize, Plan), String> {
    let mut options_file = workflow::options_near(Path::new(ask.file));
    crate::github::put_given(&mut options_file.facts, &|name| std::env::var(name).ok());
    for (name, value) in facts {
        options_file.facts.set(name, crate::expr::Value::Text(value.clone()));
    }
    for name in ask.token.iter().flat_map(|_| crate::action_context::TOKEN_NAMES) {
        options_file.facts.set(name, crate::expr::Value::Text(ask.token.unwrap_or("").to_string()));
    }
    let mut workflow = workflow::read_file(Path::new(ask.file), &options_file)?;
    workflow.include_called(&options_file);
    crate::ci_secrets::mark(&mut workflow, ask.secrets);
    let named = ask.job_name.to_string();
    let cells = export::chosen(&workflow, std::slice::from_ref(&named))?;
    let job = match ask.cell {
        Some(value) => cells
            .iter()
            .find(|j| j.matrix.iter().any(|(_, v)| v == value) || j.id == value)
            .copied()
            .ok_or_else(|| format!("no cell {value} in {}", ask.job_name))?,
        None => cells[0],
    };
    if say_cells && cells.len() > 1 {
        crate::say(&format!("job {} has {} cells; this is {}", ask.job_name, cells.len(), job.id));
    }
    let id = job.id.clone();
    let at = workflow.jobs.iter().position(|j| j.id == id).ok_or_else(|| format!("job {id} is missing in {}", ask.file))?;
    let planned = plan(&workflow, &workflow.jobs[at], ask.unknown, ask.root)?;
    Ok((workflow, at, planned))
}

/// The name of a workflow, as `github.workflow` says it: the `name:` of the file, else its path in the repository.
pub(crate) fn workflow_name(file: &str) -> String {
    let named = crate::fsio::read_text_capped(Path::new(file), 4 << 20).ok().and_then(|text| crate::yaml_read::read(&text).ok());
    let named = named.as_ref().and_then(|yaml| crate::action_meta::field(yaml, "name")).and_then(crate::action_meta::text).filter(|name| !name.is_empty() && !name.contains(char::is_control));
    named.unwrap_or_else(|| Path::new(file).file_name().map_or(file.to_string(), |name| format!(".github/workflows/{}", name.to_string_lossy())))
}

/// Runs the plan. When it has restore steps they run first: the restored files are copied into the folder of the steps, the
/// workflow is read again with the outputs of the restores as facts (the `if:` of the steps after a restore is decided), and the
/// save steps keep the outputs after the last step.
#[allow(clippy::too_many_arguments)]
fn run_with_step_cache(
    store: &Store,
    ask: &ReadAsk<'_>,
    plan0: &Plan,
    job0: &Job,
    uploads: &[(String, String)],
    exec: &mut dyn Exec,
    options: &mut Options,
    found: &[workaround::Found],
    busted: Vec<String>,
) -> Result<Report, String> {
    // the first job of a run that names an action by a tag decides the commit for the others
    let source = action_fetch::GitHub::public();
    let record = action_fetch::record_of_run(std::env::var_os("AZCI_CI_CODE_FILE").map(PathBuf::from).as_deref());
    let shelf = action_fetch::Shelf { root: action_js::shelf_root(&store.root), source: &source, record, names_hold: None };
    let actions: Option<&dyn action_live::Actions> = (exec.place() == Place::Guest).then_some(&shelf);
    // the files of a step are listed by git, and in a place of a native job the settings of git are what the job made of them: git on this machine
    // would start the programs that they name. The compile cache is the one of that lane
    if exec.has_own_place() || (step_plan::restores_of(plan0).is_empty() && !plan0.steps.iter().any(|s| matches!(s.act, Act::SaveStep { .. }))) {
        return Ok(run_with(plan0, job0, uploads, exec, options, found, actions));
    }
    let mut run_info = step_plan::Run::of(ask.root, busted).kept_for(ask.kept_for);
    // the files of the deps are read in the work copy of the job, and the outputs come to it and are kept from it
    run_info.root = exec.work();
    // the step cache is one for the whole machine: a job that another machine sent neither reads what the jobs here kept nor leaves something
    // that they, or the jobs of a third machine, would take
    let mut cache: Box<dyn step_plan::Cache> = if std::env::var_os(crate::ci_box::SENDER).is_some() {
        Box::new(step_plan::Closed("the job came from another machine, and the step cache is for the jobs of this one".to_string()))
    } else {
        step_plan::open_cache()
    };
    let staging = store.root.join("step-staging").join(std::process::id().to_string());
    fs::create_dir_all(&staging).map_err(|e| format!("{}: {e}", staging.display()))?;
    let done = step_plan::restore_all(plan0, &mut *cache, &run_info, &staging);
    let _ = fs::remove_dir_all(&staging);
    for item in &done {
        crate::say(&item.line());
    }
    options.restored = done.iter().map(|d| (d.number, d.line())).collect();
    let (workflow, at, plan) = read_plan(ask, &step_plan::facts_of(&done), false)?;
    let job = &workflow.jobs[at];
    let mut report = run_with(&plan, job, uploads, exec, options, found, actions);
    // The guest could write into the `.git` of its folder, and git on this machine starts the programs that its settings name: it goes before
    // the files are listed for a save. They are listed without git then, as they were for the restore.
    if exec.place() == Place::Guest && report.verdict().keeps_files() {
        if let Err(why) = repo_steps::without_repository(&exec.work()) {
            crate::say(&format!("azci step-cache: nothing is kept: {why}"));
            return Ok(report);
        }
    }
    match exec.secret_in(&exec.work()) {
        Ok(found) if found.as_ref().is_none_or(|(secret, _)| !exec.is_strict(secret)) => {}
        Ok(None) => {}
        Ok(Some((secret, file))) => {
            crate::say(&format!("azci step-cache: nothing is kept: the secret {secret} is in {}", file.display()));
            return Ok(report);
        }
        Err(why) => {
            crate::say(&format!("azci step-cache: nothing is kept: {why}"));
            return Ok(report);
        }
    }
    step_plan::save_all(&plan, &mut report, &done, &mut *cache, &run_info);
    Ok(report)
}

/// `azci job <file.yml> <job> [options]`
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    let (mut file, mut job_name, mut cell) = (None, None, None);
    let (mut native, mut as_json, mut unknown) = (false, false, Unknown::Block);
    // `--at SHA`, of `azci run --native`: the commit that the own lane puts into the place of the job
    let mut own_at: Option<String> = None;
    let mut json_to: Option<PathBuf> = None;
    let mut metrics_to: Option<String> = None;
    // `--forge NODE`: the job runs on the runner of a forge, with the options of this list
    let (mut forge, mut forward): (Option<String>, Vec<String>) = (None, Vec::new());
    let mut allow_public = false;
    let mut options = Options::default();
    let mut like = Spec::default();
    let mut tool_names = Vec::new();
    let mut tool_files: Vec<tool_use::Used> = Vec::new();
    let mut busted: Vec<String> = Vec::new();
    let mut secrets = azlin_secrets::Zeroizing::new(Vec::new());
    let mut of_the_run: Option<crate::approval::Loaded<crate::azci_json::JobRules>> = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--metrics-to" => metrics_to = Some(it.next().ok_or(USAGE)?.clone()),
            "--assume" => {
                let text = it.next().ok_or(USAGE)?;
                let (job, dir) = text.split_once('=').ok_or("--assume takes JOB=DIR")?;
                if job.is_empty() || !Path::new(dir).is_dir() {
                    return Err(format!("--assume {job}={dir}: DIR is not a folder"));
                }
                options.assume.push((job.to_string(), PathBuf::from(dir)));
            }
            // a job that this one needs and that ran before it in the same run
            "--ran" => options.ran.push(it.next().ok_or(USAGE)?.clone()),
            "--collect" => {
                let dir = it.next().ok_or(USAGE)?;
                // a folder of the job store is fine too: `ci run` gives each job one there
                if !(Path::new(dir).is_absolute() && Path::new(dir).starts_with(&store.root)) {
                    export::below(dir).map_err(|e| e.replace("--dir", "--collect"))?;
                    step_place::named_results(Path::new(dir)).map_err(|why| format!("--collect {why}"))?;
                }
                options.collect = Some(PathBuf::from(dir));
            }
            "--native" => native = true,
            "--at" => own_at = Some(it.next().ok_or(USAGE)?.clone()),
            "--no-cache" => {
                options.no_cache = true;
                forward.push(arg.clone());
            }
            "--json" => as_json = true,
            "--json-to" => {
                let dir = it.next().ok_or(USAGE)?;
                export::below(dir).map_err(|e| e.replace("--dir", "--json-to"))?;
                json_to = Some(PathBuf::from(dir));
            }
            "--forge" => forge = Some(it.next().ok_or(USAGE)?.clone()),
            "--allow-public" => allow_public = true,
            // what a run hands to the job: the rules and the packed secrets on the standard input, read before anything else starts
            "--from-run" => {
                let (rules, packed) = crate::approval::Loaded::read(&crate::ci_box::handed()?)?;
                (of_the_run, secrets) = (Some(rules), packed);
            }
            "--keep-going" => {
                options.keep_going = true;
                forward.push(arg.clone());
            }
            "--step-limit" => {
                options.step_limit_s = Some(it.next().and_then(|n| n.parse::<u64>().ok()).filter(|n| (1..=DEFAULT_LIMIT_S).contains(n)).ok_or(USAGE)?);
            }
            "--cell" => {
                let value = it.next().ok_or(USAGE)?;
                cell = Some(value.clone());
                forward.extend([arg.clone(), value.clone()]);
            }
            "--unknown" => {
                let value = it.next().ok_or(USAGE)?;
                unknown = match value.as_str() {
                    "run" => Unknown::Run,
                    "skip" => Unknown::Skip,
                    other => return Err(format!("--unknown {other}: run or skip")),
                };
                forward.extend([arg.clone(), value.clone()]);
            }
            "--bust-cache" => {
                let value = it.next().ok_or(USAGE)?;
                busted = step_plan::bust_names(value)?;
                forward.extend([arg.clone(), value.clone()]);
            }
            other if other.starts_with("--bust-cache=") => {
                busted = step_plan::bust_names(&other["--bust-cache=".len()..])?;
                forward.push(other.to_string());
            }
            "--use" => like.packages.push(Package::named(it.next().ok_or(USAGE)?)?),
            "--tool" => tool_names.push(it.next().ok_or(USAGE)?.clone()),
            // the very files that the machine which sent the job took: this one has them already
            "--tool-file" => tool_files.push(it.next().and_then(|text| tool_use::Used::parse(text)).ok_or("--tool-file: that is not a tool")?),
            "--engine" => like.engine = crate::job::Engine::parse(it.next().ok_or(USAGE)?)?,
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            other if file.is_none() => file = Some(other.to_string()),
            other if job_name.is_none() => job_name = Some(other.to_string()),
            _ => return Err(USAGE.to_string()),
        }
    }
    let (Some(file), Some(job_name)) = (file, job_name) else { return Err(USAGE.to_string()) };
    if own_at.is_some() && !native {
        return Err("--at goes with --native".to_string());
    }
    if native && own_at.is_none() {
        native_gate(&|name| std::env::var(name).ok())?;
    }
    let root = runner::checkout_root()?;
    options.facts = crate::github::Facts::of_job(&root);
    options.facts.set("workflow", workflow_name(&file));
    // a job that another machine sent has caches of its own (`ci_box.rs`)
    let sender = std::env::var(crate::ci_box::SENDER).ok().filter(|sender| !sender.is_empty());
    // the settings of this machine: the job as a whole, so its steps are not asked about one by one
    if let Some(applied) = crate::rights::here()? {
        let id = sender.as_deref().map(|sender| sender.split(' ').next().unwrap_or(""));
        let origin = id.map_or(crate::rights::Origin::Here, crate::rights::Origin::Member);
        applied.takes_from(origin)?;
        crate::rights::admit_secrets(&secrets)?;
        applied.takes_job(origin, Path::new(&file), &job_name, &root)?;
    }
    let mut secret_names: Vec<String> = crate::secrets::unpack(&secrets)?.into_keys().collect();
    if !secrets.is_empty() && (native || forge.is_some()) {
        return Err("a native job gets no secrets".to_string());
    }
    // a job that a person starts by itself has no run that worked the rules out
    let loaded = match of_the_run {
        Some(loaded) => loaded,
        None => {
            let at = crate::ci_ref::given(&|name| std::env::var(name).ok());
            let pull = crate::ci_run::is_pull(Some(options.facts.event_name()), at.as_ref());
            crate::azci_approve::load(&store.root, &root, pull.then_some(at.as_ref()))?.of_job(&crate::azci_json::Who::job(&root, Path::new(&file), &job_name))
        }
    };
    let kept_for = loaded.kept_for.clone().or_side(options.facts.field("ref"));
    options.dircache = crate::nodehome::node_dir().ok().map(|dir| dircache::Shelf::of(&dir, sender.as_deref(), &loaded.repository, &kept_for));
    // the door of the job is there before the workflow is read: the job has a token for GitHub by it
    let mut keeper = None;
    let native_door = own_at.is_some() && crate::door_guest::native_has_one();
    if forge.is_none() && (!native || native_door) {
        let has_engine = native || crate::door_guest::engine_has_one(&*crate::engine::select_from_env(like.engine, runner::announced(store)?)?);
        let workflow = options.facts.field("workflow").unwrap_or(&file).to_string();
        let opening = crate::door_guest::Opening { store, root: &root, clone: &root, facts: &options.facts, workflow: &workflow, job: &job_name, work: crate::door_guest::Work::File(&file), permissions: crate::github_rights::Rights::of(&file, &job_name), no_login: crate::github_rights::keeps_no_login(&file, &job_name), has_engine, away: sender.is_some(), seconds: 4 * DEFAULT_LIMIT_S, native };
        match crate::door_guest::Keeper::open(&opening, loaded.clone(), &secrets) {
            Ok((opened, packed, names)) => {
                opened.notes.iter().for_each(|line| eprintln!("AzCI: {line}"));
                (keeper, secrets, secret_names) = (Some(opened), packed, names);
            }
            // a native job goes its straight way without one
            Err(why) if native => eprintln!("AzCI: {why}"),
            Err(why) => return Err(why),
        }
    }
    if native {
        // the word for the door of this job is no secret: it is worth nothing elsewhere, and it is in the texts of the steps
        options.own_token = crate::secrets::unpack(&secrets)?.get(crate::action_context::TOKEN).map(|value| value.to_string());
        secrets = azlin_secrets::Zeroizing::new(Vec::new());
        secret_names.clear();
    }
    options.secret_names.clone_from(&secret_names);
    let own_token = options.own_token.clone();
    let asked = ReadAsk { file: &file, job_name: &job_name, cell: cell.as_deref(), unknown, root: &root, secrets: &secret_names, token: own_token.as_deref(), kept_for: &kept_for };
    let (mut workflow, mut at, mut plan) = read_plan(&asked, &[], true)?;
    // a job with restore steps is planned as if every restore missed: the packages and the tools of the steps that a hit leaves out
    // are made ready too
    if !step_plan::restores_of(&plan).is_empty() {
        let miss = step_plan::miss_facts(&plan, step_plan::Run::of(&root, Vec::new()).kept_for(&kept_for).scope);
        (workflow, at, plan) = read_plan(&asked, &miss, false)?;
    }
    let job = &workflow.jobs[at];
    loaded.rules.may_enter(&job.environment).map_err(|why| format!("the job {}: {why}", job.id))?;
    if let Some(node) = &forge {
        if native || !like.packages.is_empty() || !tool_names.is_empty() || options.step_limit_s.is_some() || metrics_to.is_some() {
            return Err("--forge runs the job natively on the runner of the forge: --native, --use, --tool, --step-limit and --metrics-to are not for it".to_string());
        }
        let offer = crate::offload::Offer {
            root: root.clone(),
            file: &file,
            job: &job_name,
            runner: crate::offload::runner_of(job)?,
            forward: &forward,
            assume: &options.assume,
            collect: options.collect.as_deref(),
            json_to: json_to.as_deref(),
            allow_public,
        };
        let secrets = crate::offload::secrets_named(&workflow, job);
        return crate::offload::command(store, node, offer, &secrets, &senders_of(&plan), job.reusable.is_some());
    }
    if let Some(why) = own_at.as_ref().and_then(|_| own_lane::unmet(job).or_else(|| own_lane::other_processor(job))) {
        let who = own_lane::other_processor(job).map(|_| format!(". {}", crate::processor::who_has(store, job.platform.arch))).unwrap_or_default();
        return Err(format!("the job {}: {why}{who}", job.id));
    }
    if !native {
        crate::services::tools(&job.services).map_err(|why| format!("the job {}: {why}", job.id))?;
    }
    let set = crate::workaround_cmd::load(Some(store))?;
    let facts = workaround::Facts::new(Some(root.clone()));
    let found = workaround::scan(&workflow, &set, &facts);
    let uploads = ready::uploads(&workflow);
    if sender.is_none() {
        // the machine that sends a job judges it again
        options.pass_without = loaded.rules.passes_without(&file, &job_name);
    }
    // a place that cannot be used is said before the first step runs
    let hidden = crate::hidden_in(std::slice::from_ref(&secrets));
    let asked_numbers = match metrics_to.as_deref() {
        Some(places) => metrics_cmd::open(store, Some(&root), Some(places), hidden.clone())?,
        None => None,
    };
    let mut measured = Vec::new();
    let mut counting = crate::stats::begin(store, &root, &file, &job.id);
    let report = if native {
        // the pool of `ci run` with `[sched] on`: the machine's ci.toml is read only when a run handed one
        let jobserver = std::env::var(crate::sched::JOBSERVER_VARIABLE)
            .ok()
            .and_then(|value| crate::sched::jobserver_for_job(&crate::sched::Config::load(&store.root), Some(&value)));
        let checkout = std::env::current_dir().map_err(|e| e.to_string())?;
        // the command line of the user of this node started it here, in a git folder or not: the job is the owner's
        let owner = crate::landlock::owner_of_job(crate::landlock::Arrival::Local, None, &[]);
        let exec = match &own_at {
            Some(sha) => NativeExec::in_own_place(own_lane::Own::enter(store, &root, sha, options.facts.field("ref").and_then(|full| full.strip_prefix("refs/heads/")), job, &plan, keeper.as_ref().and_then(crate::door_guest::Keeper::address).as_deref(), &loaded.rules, &kept_for)?),
            None => NativeExec::new(checkout).with_emulation(own_lane::emulation_of(&plan, &root)?),
        };
        let mut exec = exec.with_owner(owner).with_jobserver(jobserver).with_logs(store.clone());
        // the door is the only way out of the box
        if own_at.is_some() {
            exec.keeper = keeper.take();
            options.tools.extend(own_lane::folder_of("gh").map(|_| "gh".to_string()));
        }
        options.seed_out = Some(store.root.join("seed-out"));
        let report = run_with_step_cache(store, &asked, &plan, job, &uploads, &mut exec, &mut options, &found, busted);
        if let Some(own) = &exec.own {
            own.finish(report.as_ref().ok());
        }
        report?
    } else {
        let wasmer = runner::announced(store)?;
        if tool_files.is_empty() {
            for (tool, step) in tools_wanted(&workflow, job, &root, &tool_names) {
                crate::say(&added_line(&tool, step));
                tool_names.push(tool);
            }
        } else {
            // the machine that sent the job has found out what its steps need
            tool_names = tool_files.iter().filter(|used| !tool_use::is_base(used) && !crate::guest_ca::is_bundle(used)).map(|used| used.name.clone()).collect();
        }
        options.repository = tool_names.iter().any(|tool| tool == "git").then(|| root.clone());
        options.tools.clone_from(&tool_names);
        // a package of the command line stands for the tool of its name: `--use gh.webc`
        options.tools.extend(like.packages.iter().filter_map(|package| package.tool().map(str::to_string)));
        for (name, step) in packages_wanted(&plan, &like.packages, &tool_names) {
            match FromRegistry::here() {
                FromRegistry::Open => {
                    crate::say(&format!("package {name} added: step {step} runs a program that it has"));
                    like.packages.push(Package::Registry(name.to_string()));
                }
                FromRegistry::Closed => crate::say(&format!("step {step} runs a program of the package {name}, which only the registry of Wasmer has: --tool python brings the one of the tool store")),
            }
        }
        crate::github::add(&mut like.variables, &root);
        like.variables.push((step_plan::IN_A_STEP.to_string(), "1".to_string()));
        // for the supervisor of each step, which does not read the script
        like.memory_mb = plan.memory_mb;
        // the files of GITHUB_ENV and GITHUB_OUTPUT are in the folder of the job, where the steps after a step find them
        like.variables.retain(|(name, _)| name != "GITHUB_ENV" && name != "GITHUB_OUTPUT");
        like.tools = if tool_files.is_empty() {
            tool_use::fetch_for_job(store, &tool_names, &mut secrets::Wanted::default())?
        } else {
            for used in &tool_files {
                if !tool_use::has(store, used) {
                    return Err(format!("the file {} of the tool {} is not on this machine", used.digest, used.name));
                }
                eprintln!("tools: this run uses {}", used.name);
            }
            tool_files
        };
        options.unready = match runner::warm_up(store, &*crate::engine::select_for(like.engine, &like.tools, wasmer)?, &like) {
            Ok(()) => None,
            Err(runner::Unready::Full(full, preparing)) => Some((full, preparing)),
            Err(runner::Unready::Failed(why)) => return Err(why),
        };
        let workspace = Workspace::new(store, &root, &like, &format!("job {}", job.id))?;
        // `ci run` reads the code of the job from here while the job runs
        if let Some(file) = std::env::var_os("AZCI_CI_CODE_FILE") {
            let _ = fs::write(file, workspace.job.code.to_string());
        }
        let engine = crate::engine::select_for(like.engine, &like.tools, runner::announced(store)?)?;
        let join = |keeper: &mut crate::door_guest::Keeper| -> Result<(crate::services::Running, crate::services::Loopback), String> {
            // the programs of a step reach each other on localhost, and the services
            let loopback = crate::services::Loopback::new()?;
            let running = crate::services::start(store, &like, &job.services, job.container, &loopback, &mut |label| keeper.for_a_service(label), &|text| crate::ci_log::line(&workspace.job, text))?;
            let names = if job.container { crate::services::by_name(&job.services, &loopback) } else { Default::default() };
            let sockets = if job.container { Vec::new() } else { crate::services::sockets(&job.services, &loopback) };
            keeper.join(loopback.of_the_job(), sockets, names, !job.services.is_empty());
            // in this order: the servers end, and then their network goes
            Ok((running, loopback))
        };
        let joined = match keeper.as_mut().filter(|_| options.unready.is_none()).filter(|keeper| keeper.has_a_door() && crate::door_guest::engine_has_loopback(&*engine)) {
            Some(keeper) => join(keeper).map(Some),
            None if job.services.is_empty() || options.unready.is_some() => Ok(None),
            None => Err(format!("it has services:, and {}", crate::services::NO_NETWORK)),
        };
        let services = match joined {
            Ok(services) => services,
            Err(why) if job.services.is_empty() => {
                eprintln!("AzCI: the programs of a step do not reach each other on localhost: {why}");
                None
            }
            Err(why) => {
                crate::ci_log::line(&workspace.job, &why);
                workspace.finish(Status::Failed);
                return Err(format!("the job {}: {why}", job.id));
            }
        };
        let mut exec = GuestExec { store, workspace, like, secrets, last: None, measured: Vec::new(), grant: action_js::Grant::default(), keeper, named: std::collections::BTreeSet::new(), said: crate::door::Said::default() };
        options.seed_out = Some(store.root.join("seed-out"));
        let report = run_with_step_cache(store, &asked, &plan, job, &uploads, &mut exec, &mut options, &found, busted);
        let status = match &report {
            Ok(report) => note_end(&exec.workspace.job, report),
            Err(why) => {
                crate::ci_log::line(&exec.workspace.job, why);
                Status::Failed
            }
        };
        exec.workspace.finish(status);
        measured = std::mem::take(&mut exec.measured);
        let report = report?;
        drop(services);
        counting.measured(crate::stats::usage(store, &exec.workspace.job));
        report
    };
    counting.end(&report);
    // the job has run, and what came of it does not depend on its record
    match record_job(store, &root, asked_numbers, hidden, &measured, &used_workarounds(&report, &plan, job, &found)) {
        Ok(recorded) => recorded.iter().flat_map(Recorded::lines).for_each(|line| crate::say(&line)),
        Err(why) => eprintln!("AzCI: the record of the run is missing: {why}"),
    }
    if let Some(file) = &json_to {
        let text = serde_json::to_string_pretty(&json(&report)).map_err(|e| e.to_string())?;
        step_place::write_to(file, &(text + "\n"))?;
    }
    if as_json {
        crate::say(&serde_json::to_string_pretty(&json(&report)).map_err(|e| e.to_string())?);
    } else {
        crate::say(text(&report).trim_end());
    }
    Ok(report.verdict().exit_code())
}

/// Writes the end of a job into its place in the store, the last line of its log and what was left out: `azci wait CODE`, `azci logs CODE` and the
/// window say the same as `azci job`. Its state there.
pub(crate) fn note_end(job: &crate::job::Job, report: &Report) -> Status {
    crate::ci_log::line(job, &line(report));
    let verdict = report.verdict();
    if let Err(why) = job.note_left_out(verdict.left()) {
        eprintln!("AzCI: {why}");
    }
    verdict.status()
}

#[cfg(test)]
#[path = "job_run_test.rs"]
mod tests;
