//! What an expression of a step can read while the job runs: `github`, `runner`, `job`, `env`, `matrix`, `needs`, `inputs`, `secrets` and
//! what the steps before gave.
//!
//! Only what this machine really knows is in it. A name that has no value here is unknown, never empty: an empty text would turn an `if`
//! to false without a word. The step that reads such a name is not run, and the name is said ([`missing_text`]).

use std::{collections::BTreeMap, path::Path};

use serde_json::Value as Json;

use crate::{
    ci_secrets,
    end::{self, Cause},
    expr::{self, secret_mark, Context, RunStatus, Value},
    fsio,
    github::Facts,
    upload_paths::Seen,
    workflow::Job,
};

/// The name of the secret that GitHub makes for every job, and that nobody makes here.
pub static TOKEN: &str = "GITHUB_TOKEN";
/// The ways an expression asks for it.
pub static TOKEN_NAMES: [&str; 2] = ["github.token", "secrets.GITHUB_TOKEN"];
/// The report of a job that others need is not larger than this.
const LARGEST_REPORT: u64 = 64 << 20;

/// How a step came out, in the words of the `steps` context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Success,
    Failure,
    Cancelled,
    Skipped,
}

impl Outcome {
    pub fn word(self) -> &'static str {
        match self {
            Outcome::Success => "success",
            Outcome::Failure => "failure",
            Outcome::Cancelled => "cancelled",
            Outcome::Skipped => "skipped",
        }
    }
}

/// What a step with an `id` left for the steps after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Past {
    pub outputs: Vec<(String, String)>,
    /// The outputs are all of them: a name that is not there is empty. `false` for a step that azci did in its own way.
    pub complete: bool,
    /// `None`: nobody knows it here, because azci left the step out or could not run it.
    pub outcome: Option<Outcome>,
    /// After `continue-on-error`.
    pub conclusion: Option<Outcome>,
    /// azci left the step out, or a step of the action that it uses: what hangs on it is left out too.
    pub left: Option<Cause>,
}

/// The folders of a job by the names that its steps have for them: a guest and a box do not have the names of this machine.
pub struct Places {
    /// The checkout.
    pub root: String,
    /// The folder that `$RUNNER_TEMP` names.
    pub temp: String,
}

impl Places {
    /// The folders of a job in `work`, with the temporary files where a guest has them.
    pub fn of(seen: &Seen, work: &Path) -> Places {
        let root = match seen {
            Seen::Here => work.display().to_string(),
            Seen::At(name) => name.display().to_string(),
        };
        Places { temp: format!("{root}/.azci-job/temp"), root }
    }

    pub fn below(&self, relative: &str) -> String {
        format!("{}/{relative}", self.root)
    }

    pub fn tool_cache(&self) -> String {
        self.below(".azci-job/tools")
    }

    /// The home folder that lasts from step to step: every step has a guest of its own, and they share this one.
    pub fn home(&self) -> String {
        crate::job::GUEST_HOME.to_string()
    }

    pub fn event(&self) -> String {
        self.below(".azci-job/event.json")
    }
}

/// The context of the job, without what changes from step to step. `secrets` are the names of the secrets that the job was given.
pub fn of_job(job: &Job, facts: &Facts, places: &Places, secrets: &[String]) -> Context {
    let mut context = job.known.0.without("env").without("runner");
    facts.put(&mut context);
    let mut set = |name: &str, text: String| context.set(name, Value::Text(text));
    set("github.workspace", places.root.clone());
    set("github.event_path", places.event());
    set("github.job", job.key.rsplit(" / ").next().unwrap_or(&job.key).to_string());
    set("runner.os", job.platform.runner_os().unwrap_or("Linux").to_string());
    if let Some(arch) = crate::export::runner_arch(job).runner_name() {
        set("runner.arch", arch.to_string());
    }
    set("runner.name", "azci".to_string());
    set("runner.environment", "self-hosted".to_string());
    set("runner.temp", places.temp.clone());
    set("runner.tool_cache", places.tool_cache());
    set("runner.debug", String::new());
    for name in secrets {
        context.set(&format!("secrets.{name}"), Value::Text(secret_mark(name)));
    }
    if secrets.iter().any(|name| name == TOKEN) {
        context.set("github.token", Value::Text(secret_mark(TOKEN)));
    }
    context
}

/// Puts what the jobs before this one came to: their result and their outputs, by the key of the job. A job of a matrix has the outputs of the
/// cell that ended last on GitHub; here a name that the cells do not agree on is not known.
pub fn put_needs(context: &mut Context, needs: &[(String, Option<Json>)]) {
    let mut by_key: BTreeMap<String, Vec<&Option<Json>>> = BTreeMap::new();
    for (id, report) in needs {
        let key = id.split(" (").next().unwrap_or(id);
        by_key.entry(key.to_string()).or_default().push(report);
    }
    for (key, reports) in by_key {
        // a called workflow has its own names for its jobs
        if key.contains(" / ") || key.contains('.') {
            continue;
        }
        let prefix = format!("needs.{key}");
        let known: Vec<&Json> = reports.iter().filter_map(|report| report.as_ref()).collect();
        if known.len() < reports.len() || known.is_empty() {
            continue;
        }
        let results: Vec<Option<Outcome>> = known.iter().map(|report| end::of_report(report).ok().and_then(|verdict| verdict.result())).collect();
        // one cell that failed decides it, and one that nobody knows leaves it open
        let result = [Some(Outcome::Failure), None, Some(Outcome::Cancelled)].into_iter().find(|one| results.contains(one)).unwrap_or(Some(Outcome::Success));
        context.set(&format!("{prefix}.result"), result.map_or_else(Value::unknown, |result| Value::Text(result.word().to_string())));
        let Some(outputs) = known.iter().map(|report| report["outputs"].as_object()).collect::<Option<Vec<_>>>() else { continue };
        let names: std::collections::BTreeSet<&String> = outputs.iter().flat_map(|map| map.keys()).collect();
        for name in names {
            let mut values = outputs.iter().filter_map(|map| map.get(name)).filter_map(Json::as_str).filter(|value| !value.is_empty());
            let first = values.next().unwrap_or("");
            let agreed = values.all(|value| value == first);
            context.set(&format!("{prefix}.outputs.{name}"), if agreed { Value::Text(ci_secrets::foreign(first)) } else { Value::unknown() });
        }
        context.set_null_under(&format!("{prefix}.outputs"));
        // an output that hangs on what azci left out is not empty: nobody knows it
        for name in known.iter().filter_map(|report| report["outputs_open"].as_array()).flatten().filter_map(Json::as_str) {
            context.set(&format!("{prefix}.outputs.{name}"), Value::unknown());
        }
    }
}

/// The report of a job that ran before this one in the same run: `azci run` keeps it as `<run>/<job>.json`, beside `<run>/art/<job>`, the folder
/// of its artifacts.
pub fn report_beside(artifacts: &std::path::Path) -> Option<Json> {
    let name = artifacts.file_name()?.to_str()?;
    let art = artifacts.parent().filter(|folder| folder.file_name().is_some_and(|name| name == "art"))?;
    let text = fsio::read_text_capped(&art.parent()?.join(format!("{name}.json")), LARGEST_REPORT).ok()?;
    Some(crate::ci_ask::report_in(&text)).filter(Json::is_object)
}

/// Puts the steps of one place (a job, a composite action) with their outputs. `ids` are all the ids of that place.
pub fn put_steps(context: &mut Context, ids: &[String], past: &BTreeMap<String, Past>) {
    context.set_null_under("steps");
    for id in ids {
        let Some(step) = past.get(id) else { continue };
        for (name, value) in &step.outputs {
            context.set(&format!("steps.{id}.outputs.{name}"), Value::Text(value.clone()));
        }
        if !step.complete {
            context.set_unknown_under(&format!("steps.{id}.outputs"));
        }
        for (name, known) in [("outcome", step.outcome), ("conclusion", step.conclusion)] {
            context.set(&format!("steps.{id}.{name}"), known.map_or_else(Value::unknown, |outcome| Value::Text(outcome.word().to_string())));
        }
    }
}

/// Puts the variables. One whose value is not known is named, so that it is not taken for empty.
pub fn put_env<'a>(context: &mut Context, env: impl IntoIterator<Item = &'a (String, String)>, unknown: &[(String, Vec<String>)]) {
    context.set_null_under("env");
    for (name, _) in unknown {
        context.set(&format!("env.{name}"), Value::unknown());
    }
    for (name, value) in env {
        context.set(&format!("env.{name}"), Value::Text(value.clone()));
    }
}

pub fn put_status(context: &mut Context, failed: bool) {
    context.set_status(RunStatus { failed, cancelled: false });
    context.set("job.status", Value::Text(if failed { "failure" } else { "success" }.to_string()));
}

/// The text with every `${{ }}` worked out, or the names that have no value here.
pub fn filled(text: &str, context: &Context) -> Result<String, Vec<String>> {
    if !text.contains("${{") {
        return Ok(text.to_string());
    }
    expr::interpolate(text, context).text().ok_or_else(|| expr::unknown_in(text, context))
}

/// Why a step that reads these names is not run, with what could give them.
pub fn missing_text(what: &str, names: &[String]) -> String {
    let secrets: Vec<&str> = names
        .iter()
        .filter_map(|name| if name.eq_ignore_ascii_case("github.token") { Some(TOKEN) } else { name.strip_prefix("secrets.") })
        .collect();
    if !secrets.is_empty() && secrets.len() == names.len() {
        let list = secrets.join(", ");
        return format!("{what} needs the secret {list}, which the job was not given (--secret {})", secrets[0]);
    }
    let (verb, have) = if names.len() == 1 { ("is", "it has") } else { ("are", "they have") };
    format!("{what} reads {}, which {verb} not known here: {have} a value only in a run on GitHub, or in a run that was given it", names.join(", "))
}

/// The word that stands in a script for a secret until its shell puts the text there.
pub fn place_of_secret(name: &str) -> String {
    format!("__azci_secret_{name}__")
}

/// A script in which GitHub would paste a secret. The text of the secret is in no file: the script puts itself together in the memory of its
/// shell, from the variable that holds the secret, and runs there. With the script come those variables. `None` for a script without one.
pub fn pasted(script: &str, interpreter: &str) -> Option<(String, Vec<(String, String)>)> {
    if !expr::holds_secret(script) {
        return None;
    }
    let names = ci_secrets::marked_in(std::iter::once(script));
    let variables = names.iter().map(|name| (name.clone(), expr::secret_mark(name))).collect();
    // a shell has its own use for control characters: the place of a secret is a plain word in the file
    let script = names.iter().fold(script.to_string(), |text, name| text.replace(&expr::secret_mark(name), &place_of_secret(name)));
    if interpreter.starts_with("python") {
        let mut text = format!("import os\nazci_text = {}\n", serde_json::to_string(&script).unwrap_or_default());
        for name in &names {
            text.push_str(&format!("azci_text = azci_text.replace('{}', os.environ['{name}'])\n", place_of_secret(name)));
        }
        text.push_str("exec(compile(azci_text, '<step>', 'exec'))\n");
        return Some((text, variables));
    }
    let mut text = format!("azci_text={}\n", crate::shell::quote(&script));
    for name in &names {
        text.push_str(&format!("azci_text=${{azci_text//{}/\"${{{name}}}\"}}\n", place_of_secret(name)));
    }
    text.push_str("eval \"$azci_text\"\n");
    Some((text, variables))
}

#[cfg(test)]
#[path = "action_context_test.rs"]
mod tests;
