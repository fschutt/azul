//! A JavaScript action in a guest of its own.
//!
//! The action is started by `action_start.js` on the node of the tool store. node is the first program of the guest and not a child of a
//! shell: the engine gives its interface to the first program only. The guest has the folder of the job and, read-only, the certificate
//! authorities of a guest ([`guest_ca`]), and nothing else of this machine. It has no
//! network; an action that was handed the token of the job reaches the API of the repository's server and no other host.
//!
//! The values of the action are in a file of the folder of the job, a secret by its name only. The text of a secret goes to the guest over the
//! standard input, and only of the secrets that the step names.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use azlin_secrets::Zeroizing;
use serde_json::json;

use crate::{
    action_fetch::Kept,
    action_files as files, ci_secrets, guest_ca,
    file_worker::Worker,
    job::Spec,
    end::StepEnd,
    job_run::{reason_of_failure, Exec, Place, StepReport},
    package::Package,
    runner::{self, Base},
    said::Heard,
    secrets,
    step_place::{self, Whose},
};

/// The first word of the command of a guest that runs a JavaScript action; the file with its values follows.
static WORD: &str = "@js ";
/// The program that starts the action.
static STARTER: &str = include_str!("action_start.js");
/// What the engine is asked for when the job has no node: it says that there is no such package.
static NO_NODE: &str = "node-of-the-tool-store-is-missing";
static STARTER_FILE: &str = ".azci-job/start.js";
/// Where the files of an action are while it runs.
static FOLDER: &str = ".azci-job/actions";
/// The folder of the job in the guest.
pub static GUEST_ROOT: &str = "/work";

/// Where the files of an action are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Home {
    /// At a commit, kept on this machine: unpacked for the time of the step.
    Kept(Kept),
    /// In the folder of the job.
    Local(String),
}

/// One start of a JavaScript action: before the job, as the step itself, or after the job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Call {
    /// `actions/labeler@v5 at 8558fd74291d`
    pub title: String,
    pub home: Home,
    /// The program, from the top of the repository of the action (of the job, for a local one).
    pub main: String,
    /// The whole environment. A value holds a secret by its name.
    pub env: Vec<(String, String)>,
    /// What a reader of the report has to know: an input that is empty here.
    pub notes: Vec<String>,
    /// The hosts it may reach, `api.github.com:443`.
    pub hosts: Vec<String>,
}

/// What a guest gets besides the folder of the job and the secrets that the step names, for one step.
#[derive(Clone, Default)]
pub struct Grant {
    /// Values that a step before asked to blank and that this one names, by the name they have here.
    pub values: Vec<(String, Zeroizing<String>)>,
    /// The other ones: they are blanked in the log of this step, and its guest does not get them.
    pub blank: Vec<Zeroizing<String>>,
    pub hosts: Vec<String>,
    /// The number and the name of the step, and whether it is an action: the door of the job knows it by them.
    pub step: Option<(usize, String, bool)>,
}

/// Puts the files of a kept action into the folder of the job. A step before cannot have changed them: they come from the store each time.
pub fn unpack(worker: &Result<Worker, String>, work: &Path, home: &Home, number: usize) -> Result<String, String> {
    files::folder_is_ours(work)?;
    match home {
        Home::Local(path) => Ok(path.clone()),
        Home::Kept(kept) => {
            let relative = format!("{FOLDER}/{number}");
            if let Some(link) = step_place::link_on_the_way(work, &relative) {
                return Err(format!("{} is a link", link.display()));
            }
            crate::step_read::remove_below(work, &relative)?;
            step_place::make_below(work, &relative, Whose::Azci)?;
            kept.unpack(worker.clone()?, &work.join(&relative))?;
            Ok(relative)
        }
    }
}

/// Takes the files of a kept action away again: the steps after it do not carry them along.
pub fn pack_away(work: &Path, home: &Home, number: usize) {
    let relative = format!("{FOLDER}/{number}");
    if matches!(home, Home::Kept(_)) {
        // drop: the next action that needs the place says why it cannot have it
        let _ = crate::step_read::remove_below(work, &relative);
    }
}

/// The folders that last from step to step, made before the first action runs.
pub fn make_folders(work: &Path) -> Result<(), String> {
    files::folder_is_ours(work)?;
    for name in ["temp", "tools", "home"] {
        let relative = format!(".azci-job/{name}");
        if let Some(link) = step_place::link_on_the_way(work, &relative) {
            return Err(format!("{} is a link", link.display()));
        }
        step_place::make_below(work, &relative, Whose::Azci)?;
    }
    Ok(())
}

/// The names of the secrets in the environment of the action.
fn secrets_of(call: &Call) -> BTreeSet<String> {
    ci_secrets::marked_in(call.env.iter().map(|(_, value)| value.as_str()))
}

/// Runs the action and fills the report of its step.
pub fn run(exec: &mut dyn Exec, call: &Call, number: usize, report: &mut StepReport, limit_s: u64) {
    let work = exec.work();
    let refused = |report: &mut StepReport, why: String| {
        report.end = StepEnd::CouldNotRun;
        report.reason = why;
    };
    if exec.place() == Place::Native {
        return refused(report, format!("{}: an action is foreign code and runs in a guest only, not on this machine itself", call.title));
    }
    let written = make_folders(&work).and_then(|()| unpack(&exec.worker(), &work, &call.home, number)).and_then(|folder| {
        let main = if folder.is_empty() || matches!(call.home, Home::Local(_)) { call.main.clone() } else { format!("{folder}/{}", call.main) };
        if !work.join(&main).is_file() {
            return Err(format!("{}: its program {} is not there", call.title, call.main));
        }
        // the files that an action writes to are there before it starts, as on GitHub: its toolkit refuses to write to a missing one
        for file in [files::OUTPUT, files::ENV, files::PATH, files::STATE, files::SUMMARY] {
            if work.join(file).symlink_metadata().is_err() {
                step_place::stream_below(&work, file, &mut std::io::empty(), 0o600)?;
            }
        }
        let secret = !secrets_of(call).is_empty();
        let env: serde_json::Map<String, serde_json::Value> = call.env.iter().map(|(name, value)| (name.clone(), json!(value))).collect();
        let arch = call.env.iter().find(|(name, _)| name == "RUNNER_ARCH").map_or("x64".to_string(), |(_, arch)| arch.to_ascii_lowercase());
        let values = json!({"main": format!("{GUEST_ROOT}/{main}"), "env": env, "secrets": secret, "platform": "linux", "arch": arch});
        let file = format!(".azci-job/call.{number}.json");
        for (name, text) in [(STARTER_FILE, STARTER.to_string()), (file.as_str(), values.to_string())] {
            step_place::stream_below(&work, name, &mut text.as_bytes(), 0o600)?;
        }
        Ok(file)
    });
    let file = match written {
        Ok(file) => file,
        Err(why) => {
            pack_away(&work, &call.home, number);
            return refused(report, why);
        }
    };
    let ran = exec.give(&secrets_of(call)).and_then(|()| exec.run(&format!("{WORD}{file}"), limit_s));
    pack_away(&work, &call.home, number);
    // the values of the action are for this action: the steps after it do not find them
    let _ = files::take(&work, &file);
    let missing = files::take(&work, files::MISSING).unwrap_or_default();
    let missing = missing.lines().map(str::trim).find(|line| !line.is_empty()).map(|line| crate::textfmt::cut(line, 80));
    let (missing, unread) = match ran.as_ref().map(|ran| &ran.said) {
        Ok(Heard::Whole(said)) => (missing.or_else(|| said.missing.clone()), None),
        Ok(Heard::Unread(why)) => (missing, Some(why.clone())),
        Err(_) => (missing, None),
    };
    match ran {
        Ok(mut ran) => {
            report.ms = ran.ms;
            report.tail = std::mem::take(&mut ran.tail);
            // what an action makes of a program that is not in the guest is no result, whatever its step lets pass
            let says_nothing = missing.is_some() || report.tail.iter().any(|line| line.contains(NO_NODE));
            if let (Some(0), Some(program)) = (ran.exit, &missing) {
                report.end = StepEnd::NoResult;
                report.reason = format!("the program {program} is not in the guest, and the action ended with exit 0 without it: that is no result");
            } else if let (Some(0), Some(why)) = (ran.exit, unread) {
                report.end = StepEnd::NoResult;
                report.reason = format!("exit 0, but {why}: whether it says that something failed is not known, and that is no result");
            } else if ran.exit == Some(0) && !says_nothing {
                report.end = StepEnd::Passed;
                report.reason = call.title.clone();
            } else {
                report.end = ran.end_of_failure(says_nothing);
                report.reason = ran.why(|| what_it_said(&report.tail));
                if let Some(program) = missing.filter(|program| !report.reason.contains(program.as_str())) {
                    report.reason.push_str(&format!("; the program {program} is not in the guest"));
                }
                if let Some(code) = ran.log {
                    report.reason.push_str(&format!("; the whole log: azci logs {code}"));
                }
            }
        }
        Err(why) => {
            report.end = StepEnd::CouldNotRun;
            report.reason = format!("the action could not be started: {why}");
        }
    }
    for note in &call.notes {
        report.reason.push_str(&format!("; {note}"));
    }
}

/// The error that an action reported itself (`::error::...`), else what the end of its log says.
fn what_it_said(tail: &[String]) -> String {
    let error = tail.iter().rev().find_map(|line| {
        let rest = line.trim_start().strip_prefix("::error")?;
        let text = rest.split_once("::")?.1.replace("%0A", " ").replace("%25", "%");
        (!text.trim().is_empty()).then(|| crate::textfmt::cut(text.trim(), 200))
    });
    error.unwrap_or_else(|| reason_of_failure(tail, Place::Guest))
}

/// Whether a package on the command line of the engine is the node of the tool store, and whether it needs the interface for native modules.
fn node_package(package: &Package) -> Option<bool> {
    let Package::File(path) = package else { return None };
    let name = Path::new(path).file_name()?.to_str()?;
    if name.starts_with("node-quickjs-") {
        Some(false)
    } else {
        name.starts_with("node-").then_some(true)
    }
}

/// The arguments of the engine for a command that starts a JavaScript action; `None` for any other command. The caller has put the packages of
/// the tools into `spec.packages`. `variables` is the file of [`runner::wasmer_line`].
pub fn engine_args(work: Option<&Path>, spec: &Spec, base: Option<&Base>, variables: &Path) -> Option<Result<Vec<String>, String>> {
    let line = spec.command.strip_prefix(secrets::READ_FROM_STDIN).map_or(spec.command.as_str(), str::trim_start);
    let file = line.strip_prefix(WORD)?.trim();
    let mut args = vec!["run".to_string(), spec.engine.wasmer_flag().to_string()];
    let node = spec.packages.iter().find(|package| node_package(package).is_some());
    match node {
        Some(node) => {
            if node_package(node) == Some(true) {
                args.push("--experimental-napi".to_string());
            }
            let hosts = work.map(hosts_of).unwrap_or_default();
            if !hosts.is_empty() {
                // what is not named stays closed
                args.push(format!("--net={}", hosts.iter().map(|host| format!("dns:allow={host}")).collect::<Vec<_>>().join(",")));
            }
            args.push(node.to_string());
        }
        // the engine says that there is no such package, and the step fails
        None => args.push(NO_NODE.to_string()),
    }
    if let Some(base) = base {
        args.extend(["--include-webc".to_string(), base.folder.display().to_string(), "--use".to_string(), "wasmer/bash".to_string()]);
        if !spec.packages.iter().any(|package| package.is_of_the_registry()) {
            args.push("--offline".to_string());
        }
    }
    for package in spec.packages.iter().filter(|package| Some(*package) != node) {
        args.extend(["--use".to_string(), package.to_string()]);
    }
    if let Some(trust) = &spec.trust {
        // the environment of the action comes in CALL.json; the starter keeps these beside it
        args.extend(guest_ca::volumes(trust, spec));
        match azlin_service_parent::guest::words(&guest_ca::variables(trust, spec), &[], variables) {
            Ok(words) => args.extend(words),
            Err(why) => return Some(Err(why.to_string())),
        }
    }
    if let Some(shared) = &spec.shared {
        args.extend(runner::shared_volumes(shared));
    }
    if let Some(work) = work {
        args.extend(["--volume".to_string(), format!("{}:{GUEST_ROOT}", work.display()), "--cwd".to_string(), GUEST_ROOT.to_string()]);
    }
    args.extend(["--".to_string(), format!("{GUEST_ROOT}/{STARTER_FILE}"), format!("{GUEST_ROOT}/{file}")]);
    Some(Ok(args))
}

/// The file that names the hosts a guest may reach. It is beside the folder of the job, not in it: the guest does not see it, and a job that comes
/// from another machine has none, whatever its command says.
static HOSTS_FILE: &str = "hosts";
const MOST_HOSTS: usize = 16;

/// Notes the hosts for the job whose folder is `work`, before it starts: one in each line, so a text that is more than a name and a port is an error.
pub fn note_hosts(work: &Path, hosts: &[String]) -> Result<(), String> {
    if let Some(odd) = hosts.iter().find(|host| !host_fits(host)) {
        return Err(format!("{odd:?} is not a host with a port, such as api.github.com:443"));
    }
    let Some(folder) = work.parent().filter(|_| !hosts.is_empty()) else { return Ok(()) };
    let file = folder.join(HOSTS_FILE);
    crate::private::write(&file, hosts.join("\n")).map_err(|e| crate::fsio::io_error(&file, &e))
}

pub fn hosts_of(work: &Path) -> Vec<String> {
    let Some(folder) = work.parent() else { return Vec::new() };
    let text = crate::fsio::read_text_capped(&folder.join(HOSTS_FILE), 4096).unwrap_or_default();
    text.lines().filter(|host| host_fits(host)).take(MOST_HOSTS).map(str::to_string).collect()
}

/// `api.github.com:443`: a name and a port, and nothing that means more to the engine.
fn host_fits(host: &str) -> bool {
    let Some((name, port)) = host.split_once(':') else { return false };
    let label = |part: &str| !part.is_empty() && !part.starts_with('-') && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    name.contains('.') && name.split('.').all(label) && port.parse::<u16>().is_ok_and(|port| port > 0)
}

/// Whether a command starts a JavaScript action.
pub fn is_call(command: &str) -> bool {
    command.strip_prefix(secrets::READ_FROM_STDIN).map_or(command, str::trim_start).starts_with(WORD)
}


/// The host that serves the API of a repository, with its port, and the one that takes files.
pub fn api_hosts(api_url: Option<&str>) -> Vec<String> {
    let Some(host) = api_url.and_then(|url| url.strip_prefix("https://")).map(|rest| rest.split('/').next().unwrap_or(rest)) else { return Vec::new() };
    let with_port = if host.contains(':') { host.to_string() } else { format!("{host}:443") };
    if !host_fits(&with_port) {
        return Vec::new();
    }
    let mut out = vec![with_port];
    if host == "api.github.com" {
        out.push("uploads.github.com:443".to_string());
    }
    out
}

/// A folder of the store that holds the actions of this machine.
pub fn shelf_root(store: &Path) -> PathBuf {
    store.join("actions")
}

#[cfg(test)]
#[path = "action_js_test.rs"]
mod tests;
