//! The variables a script finds on GitHub, so that it behaves the same here.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::{
    expr::{Context, Value as Expr},
    forge_source::place_of,
    git::Repository,
    git_read::Head,
};

/// Where `$GITHUB_ENV`, `$GITHUB_OUTPUT` and `$GITHUB_STEP_SUMMARY` point: in the job's sandbox, outside its
/// files, so that what a script writes there is not taken for an output.
const ENV_FILE: &str = "/tmp/github_env";
const OUTPUT_FILE: &str = "/tmp/github_output";
const SUMMARY_FILE: &str = "/tmp/github_summary";

/// Creates the first two: on GitHub they are there before a step starts.
pub const CREATE_FILES: &str = ": >>\"$GITHUB_ENV\" >>\"$GITHUB_OUTPUT\"";

/// The names of the `github` context that a run of azci can fill, by what the checkout and the run are. `ready.rs` reads them: any other
/// name is a value that only a run on GitHub has.
pub static KNOWN: [&str; 21] = [
    "repository", "repository_owner", "sha", "ref", "ref_name", "ref_type", "event_name", "head_ref", "base_ref", "server_url", "api_url", "graphql_url", "workspace", "workflow",
    "job", "run_id", "run_attempt", "action", "action_path", "action_ref", "action_repository",
];
/// The variables that a step of a workflow job finds: those of [`KNOWN`] as `GITHUB_*`, and the files and folders of the runner.
pub static KNOWN_VARIABLES: [&str; 14] = [
    "GITHUB_ACTIONS", "GITHUB_ENV", "GITHUB_OUTPUT", "GITHUB_PATH", "GITHUB_STATE", "GITHUB_STEP_SUMMARY", "GITHUB_EVENT_PATH", "RUNNER_OS", "RUNNER_ARCH", "RUNNER_NAME",
    "RUNNER_TEMP", "RUNNER_TOOL_CACHE", "RUNNER_ENVIRONMENT", "RUNNER_WORKSPACE",
];
/// The parts of the payload that an event other than the named ones never has: they are null, not unknown.
static PARTS_OF_EVENTS: [(&str, &[&str]); 14] = [
    ("pull_request", &["pull_request", "pull_request_target", "pull_request_review", "pull_request_review_comment"]),
    ("number", &["pull_request", "pull_request_target"]),
    ("action", &["pull_request", "pull_request_target", "issues", "issue_comment", "release", "pull_request_review", "pull_request_review_comment", "repository_dispatch", "workflow_run", "label"]),
    ("label", &["pull_request", "pull_request_target", "issues", "label"]),
    ("issue", &["issues", "issue_comment"]),
    ("comment", &["issue_comment", "commit_comment", "pull_request_review_comment"]),
    ("review", &["pull_request_review"]),
    ("release", &["release"]),
    ("inputs", &["workflow_dispatch"]),
    ("schedule", &["schedule"]),
    ("client_payload", &["repository_dispatch"]),
    ("workflow_run", &["workflow_run"]),
    ("deployment", &["deployment", "deployment_status"]),
    ("discussion", &["discussion", "discussion_comment"]),
];
/// The events whose parts the table knows.
static WELL_KNOWN: [&str; 14] = [
    "push", "workflow_dispatch", "schedule", "pull_request", "pull_request_target", "pull_request_review", "pull_request_review_comment", "issues", "issue_comment", "release",
    "create", "delete", "repository_dispatch", "workflow_run",
];
/// The file with the payload of the event, which the watcher gives to a run.
pub static EVENT_FILE: &str = "AZCI_EVENT_FILE";
const LARGEST_EVENT: u64 = 8 << 20;

/// What is known of a run: the fields of the `github` context, and the payload of the event when the run was given one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    fields: BTreeMap<String, String>,
    /// The whole payload.
    pub event: Option<Value>,
    /// The message of the commit.
    message: Option<String>,
    /// The host of the origin of the checkout.
    host: Option<String>,
}

/// What the git of a checkout says about it. A part that it does not say is not there: a folder without git has none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Checkout {
    /// The address of the remote `origin`.
    pub origin: Option<String>,
    pub commit: Option<String>,
    /// The whole name of the branch: `refs/heads/main`.
    pub branch: Option<String>,
    /// The message of the commit.
    pub message: Option<String>,
}

impl Checkout {
    pub fn of(folder: &Path) -> Checkout {
        let Ok(repository) = Repository::at(folder) else { return Checkout::default() };
        let origin = repository.address("origin").ok();
        let Ok(reader) = repository.reader() else { return Checkout { origin, ..Checkout::default() } };
        let (branch, commit) = match reader.head() {
            Ok(Head::Branch { name, commit }) => (Some(name), Some(commit)),
            Ok(Head::Commit(commit)) => (None, Some(commit)),
            Ok(Head::Unborn(name)) => (Some(name), None),
            Err(_) => (None, None),
        };
        Checkout { origin, commit: commit.map(|id| id.to_string()), branch, message: commit.and_then(|id| reader.message(id).ok()) }
    }
}

impl Facts {
    /// Reads the checkout and the variables of this process. Inside a run on GitHub its variables know better than the checkout.
    pub fn of(checkout: &Path) -> Facts {
        Facts::read(Checkout::of(checkout), &|name| std::env::var(name).ok())
    }

    /// [`Facts::of`] for a job of a workflow: the event and the ref are those that `azci run` says. A runner of GitHub that carries this one job
    /// (`azci job --forge`) has an event and a branch of its own, which say nothing of the file.
    pub fn of_job(checkout: &Path) -> Facts {
        Facts::read(Checkout::of(checkout), &|name| of_a_run(name, &|name| std::env::var(name).ok()))
    }

    pub fn read(checkout: Checkout, variable: &dyn Fn(&str) -> Option<String>) -> Facts {
        let mut facts = Facts::default();
        let given = |name: &str| variable(name).filter(|value| !value.is_empty() && !value.contains(char::is_control));
        for name in ["repository", "sha", "ref", "ref_name", "event_name", "head_ref", "base_ref", "actor", "triggering_actor", "server_url", "api_url", "graphql_url", "run_id", "run_number", "run_attempt"] {
            if let Some(value) = given(&format!("GITHUB_{}", name.to_ascii_uppercase())) {
                facts.set(name, value);
            }
        }
        let origin = checkout.origin.as_deref().and_then(place_of);
        if let Some((host, path)) = &origin {
            facts.host = Some(host.clone());
            facts.fill("repository", || Some(path.clone()));
            facts.fill("server_url", || Some(format!("https://{host}")));
            if host == "github.com" {
                facts.fill("api_url", || Some("https://api.github.com".to_string()));
                facts.fill("graphql_url", || Some("https://api.github.com/graphql".to_string()));
            }
        }
        facts.fill("sha", || checkout.commit);
        facts.fill("ref", || checkout.branch);
        let reference = facts.field("ref").map(str::to_string);
        facts.fill("ref_name", || reference.as_deref().map(ref_name));
        facts.fill("ref_type", || {
            let reference = reference.as_deref()?;
            Some(if reference.starts_with("refs/tags/") { "tag" } else { "branch" }.to_string())
        });
        let repository = facts.field("repository").map(str::to_string);
        facts.fill("repository_owner", || repository.as_deref().and_then(|name| name.rsplit_once('/')).map(|(owner, _)| owner.to_string()));
        // a run is known by its code, which has a number; `azci run` names a file in its folder
        facts.fill("run_id", || {
            let folder = PathBuf::from(given("AZCI_CI_CODE_FILE")?).parent()?.file_name()?.to_str()?.to_string();
            crate::job::Code::parse(&folder).map(|code| code.value().to_string())
        });
        facts.fill("run_attempt", || Some("1".to_string()));
        facts.message = checkout.message.map(|text| text.trim().to_string()).filter(|text| !text.is_empty()).map(|text| crate::ci_secrets::foreign(&text));
        facts.event = given(EVENT_FILE).and_then(|file| crate::fsio::read_text_capped(Path::new(&file), LARGEST_EVENT).ok()).and_then(|text| serde_json::from_str(&text).ok()).filter(Value::is_object);
        if let Some(event) = facts.event.clone() {
            let pull = &event["pull_request"];
            for (name, value) in [("head_ref", &pull["head"]["ref"]), ("base_ref", &pull["base"]["ref"]), ("actor", &event["sender"]["login"])] {
                facts.fill(name, || value.as_str().filter(|text| !text.is_empty() && !text.contains(char::is_control)).map(str::to_string));
            }
        }
        facts
    }

    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields.get(name).map(String::as_str)
    }

    pub fn set(&mut self, name: &str, value: String) {
        self.fields.insert(name.to_string(), value);
    }

    fn fill(&mut self, name: &str, value: impl FnOnce() -> Option<String>) {
        if !self.fields.contains_key(name) {
            if let Some(value) = value().filter(|value| !value.is_empty() && !value.contains(char::is_control)) {
                self.set(name, value);
            }
        }
    }

    /// The event of the run: a run that was given none is taken for a push, as `azci check` says.
    pub fn event_name(&self) -> &str {
        self.field("event_name").unwrap_or("push")
    }

    /// `GITHUB_*`, for each field that is known.
    pub fn variables(&self) -> Vec<(String, String)> {
        self.fields.iter().filter(|(name, _)| !name.starts_with("action")).map(|(name, value)| (format!("GITHUB_{}", name.to_ascii_uppercase()), value.clone())).collect()
    }

    /// Puts the fields into the names that an expression reads, and the payload of the event as far as it is known. What is not known stays
    /// unknown: an expression that reads it has no value here.
    pub fn put(&self, context: &mut Context) {
        for (name, value) in &self.fields {
            context.set(&format!("github.{name}"), Expr::Text(value.clone()));
        }
        let event = self.event_name();
        context.set("github.event_name", Expr::Text(event.to_string()));
        if !event.starts_with("pull_request") {
            for name in ["head_ref", "base_ref"] {
                if self.field(name).is_none() {
                    context.set(&format!("github.{name}"), Expr::Text(String::new()));
                }
            }
        }
        if let Some(payload) = &self.event {
            context.set("github.event", Expr::from_json(payload));
            return;
        }
        // of an event that is not in the table nothing is said to be missing: an `if` that asks for it is named
        for (part, events) in PARTS_OF_EVENTS.iter().filter(|_| WELL_KNOWN.contains(&event)) {
            if !events.contains(&event) {
                context.set(&format!("github.event.{part}"), Expr::Null);
                context.set_null_under(&format!("github.event.{part}"));
            }
        }
        for (path, value) in self.known_parts() {
            let known = if value.is_string() { Expr::Text(value.as_str().unwrap_or("").to_string()) } else { Expr::from_json(&value) };
            context.set(&format!("github.event.{}", path.join(".")), known);
        }
    }

    /// The parts of a payload that follow from the checkout, by their path.
    fn known_parts(&self) -> Vec<(Vec<&'static str>, Value)> {
        let mut parts = Vec::new();
        let mut add = |path: &[&'static str], value: Option<String>| {
            if let Some(value) = value {
                parts.push((path.to_vec(), Value::String(value)));
            }
        };
        let field = |name: &str| self.field(name).map(str::to_string);
        add(&["repository", "full_name"], field("repository"));
        add(&["repository", "name"], self.field("repository").and_then(|name| name.rsplit_once('/')).map(|(_, name)| name.to_string()));
        add(&["repository", "owner", "login"], field("repository_owner"));
        add(&["repository", "html_url"], self.field("server_url").zip(self.field("repository")).map(|(server, name)| format!("{server}/{name}")));
        if self.event_name() == "push" {
            add(&["ref"], field("ref"));
            add(&["after"], field("sha"));
            add(&["head_commit", "id"], field("sha"));
            add(&["head_commit", "message"], self.message.clone());
        }
        parts
    }

    /// Whether the payload of the event is whole. For a push the parts that are missing are about the pusher and the commits before.
    pub fn lacks_payload(&self) -> bool {
        self.event.is_none() && !matches!(self.event_name(), "push" | "workflow_dispatch" | "schedule" | "merge_group")
    }

    /// The payload as the file that `GITHUB_EVENT_PATH` names: whole when the run was given one, else the parts that are known.
    pub fn payload(&self, inputs: &[(String, String)]) -> Value {
        if let Some(event) = &self.event {
            return event.clone();
        }
        let mut out = Value::Object(serde_json::Map::new());
        for (path, value) in self.known_parts() {
            let mut at = &mut out;
            for part in path {
                at = &mut at[part];
            }
            *at = value;
        }
        if self.event_name() == "workflow_dispatch" {
            out["inputs"] = Value::Object(inputs.iter().map(|(name, value)| (name.clone(), Value::String(value.clone()))).collect());
        }
        out
    }
}

/// Adds the variables of this checkout. A name that is there already stays.
pub fn add(variables: &mut Vec<(String, String)>, checkout: &Path) {
    let mut found = vec![("CI".to_string(), "true".to_string())];
    let facts = Facts::of(checkout);
    // `owner/name` alone names a repository of GitHub: the step cache keeps the entries of a repository under it
    let elsewhere = facts.host.as_deref().is_some_and(|host| host != "github.com") && std::env::var_os("GITHUB_REPOSITORY").is_none();
    found.extend(facts.variables().into_iter().filter(|(name, _)| !(elsewhere && name.starts_with("GITHUB_REPOSITORY"))));
    found.extend([("GITHUB_ENV", ENV_FILE), ("GITHUB_OUTPUT", OUTPUT_FILE), ("GITHUB_STEP_SUMMARY", SUMMARY_FILE)].map(|(name, file)| (name.to_string(), file.to_string())));
    for (name, value) in found {
        if !variables.iter().any(|(there, _)| *there == name) {
            variables.push((name, value));
        }
    }
}

/// Set by `azci run` for the jobs of a dispatch: the file with its inputs, a list of `name=value`.
pub static INPUTS_FILE: &str = "AZCI_CI_INPUTS_FILE";

/// Set by `azci run` for the jobs that it starts: the `GITHUB_*` variables are those of its run. Without it they can be those of a runner of
/// GitHub that carries this one job (`azci job --forge`), whose event and branch are not those of the workflow file.
pub static OF_A_RUN: &str = "AZCI_CI_FACTS";

/// A variable, without those that say an event or a ref when no run of azci set them.
fn of_a_run(name: &str, variable: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let of_the_run = matches!(name, "GITHUB_EVENT_NAME") || name == EVENT_FILE || crate::ci_ref::VARIABLES.contains(&name);
    variable(name).filter(|_| !of_the_run || variable(OF_A_RUN).is_some())
}

/// What the run that this process belongs to says of itself (`azci run` starts its jobs with it), as the names of the `github` context: the
/// `if` of a step reads it.
pub fn put_given(facts: &mut Context, variable: &dyn Fn(&str) -> Option<String>) {
    if variable(OF_A_RUN).is_none() {
        return;
    }
    if let Some(at) = crate::ci_ref::given(variable) {
        at.put(facts);
    }
    if let Some(event) = variable("GITHUB_EVENT_NAME").filter(|name| !name.is_empty()) {
        facts.set("github.event_name", Expr::Text(event.clone()));
        // the run has written the inputs of its dispatch into a file; the reader of the workflow adds the defaults
        if event == "workflow_dispatch" {
            let given = variable(INPUTS_FILE).and_then(|file| crate::fsio::read_text_capped(Path::new(&file), LARGEST_EVENT).ok()).and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok()).unwrap_or_default();
            for (name, value) in given.iter().filter_map(|text| text.split_once('=')) {
                facts.set(&format!("github.event.inputs.{}", name.to_ascii_lowercase()), Expr::Text(crate::ci_secrets::foreign(value)));
            }
        }
    }
}

/// The short name of a ref, as `GITHUB_REF_NAME` says it: `master` for `refs/heads/master`, `v1` for `refs/tags/v1`, `7/merge` for
/// `refs/pull/7/merge`. Any other text stays as it is.
pub fn ref_name(reference: &str) -> String {
    for kind in ["refs/heads/", "refs/tags/", "refs/pull/"] {
        if let Some(rest) = reference.strip_prefix(kind) {
            return rest.to_string();
        }
    }
    reference.to_string()
}

/// The host and the path of the `origin` remote of a checkout, `github.com/owner/name`.
pub fn origin(checkout: &Path) -> Option<String> {
    if matches!(crate::ci_ref::git_folder(checkout), crate::ci_ref::GitFolder::NotFollowed) {
        return None;
    }
    let (host, path) = place_of(&Repository::at(checkout).and_then(|repository| repository.address("origin")).ok()?)?;
    Some(format!("{host}/{path}").to_ascii_lowercase())
}

/// [`origin`] with the letters of the address: another server than GitHub may have a `Shop` beside a `shop`.
pub fn origin_as_written(checkout: &Path) -> Option<String> {
    if matches!(crate::ci_ref::git_folder(checkout), crate::ci_ref::GitFolder::NotFollowed) {
        return None;
    }
    written_name(&Repository::at(checkout).and_then(|repository| repository.address("origin")).ok()?)
}

/// What the repository at the address `url` is called here, with its letters where they matter: `github.com/owner/name`.
pub fn written_name(url: &str) -> Option<String> {
    let (host, path) = place_of(url)?;
    let host = host.to_ascii_lowercase();
    Some(if host == "github.com" { format!("{host}/{path}").to_ascii_lowercase() } else { format!("{host}/{path}") })
}

/// `owner/name` from the address of a repository on GitHub. A name or a token in front of
/// the host is dropped.
pub fn repository(url: &str) -> Option<String> {
    place_of(url).filter(|(host, path)| host == "github.com" && path.matches('/').count() == 1).map(|(_, path)| path)
}

#[cfg(test)]
#[path = "github_test.rs"]
mod tests;
