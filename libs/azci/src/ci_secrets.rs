//! The secrets of a workflow run (`azci run ci:push --secret NAME`). A job gets the ones that its workflow reads and nothing else.
//!
//! The values are read from the keyring by the process that starts the run and stay in memory: they go to `azci job` over its standard
//! input, to another machine sealed (`mesh/net/seal.rs`), and into a step over the standard input of its shell. No file, no argument and
//! no variable of a process of this machine holds one. The workspace of a job holds the name only: `TOKEN: ${{ secrets.TOKEN }}` becomes
//! `export TOKEN="$TOKEN"`, which the shell of the step fills.
//!
//! In a script or in the `with:` of an action GitHub pastes the value into the text, which would write it into a file here: the script puts
//! itself together in its shell, and an action gets the value from the program that starts it (`action_context.rs`, `action_js.rs`).

use std::{collections::BTreeSet, rc::Rc};

use azlin_secrets::Zeroizing;

use crate::{
    ci_run::{Entry, NotHere},
    expr,
    refusal::Refusal,
    secrets::{self, Got, Values},
    shell::quote,
    workflow::{Job, What, Workflow},
};

/// The secrets a run holds for the jobs on one machine: a secret may have another value for each runner.
#[derive(Clone, Default)]
pub struct Held {
    got: Rc<Got>,
    /// Why the machine gets none at all.
    refused: Option<Rc<str>>,
}

impl Held {
    /// What was asked for is not there for this machine, and why.
    pub fn refused(why: &str) -> Held {
        Held { got: Rc::default(), refused: Some(why.into()) }
    }

    pub fn of(got: Result<Got, String>) -> Held {
        got.map_or_else(|why| Held::refused(&why), |got| Held { got: Rc::new(got), refused: None })
    }

    /// Whether the job can have its secrets on this machine.
    pub fn serves(&self, entry: &Entry) -> Result<(), NotHere> {
        entry.secrets.iter().find_map(|name| self.why_not(name)).map_or(Ok(()), Err)
    }

    fn why_not(&self, name: &str) -> Option<NotHere> {
        let refused = self.refused.as_deref().map(|why| NotHere::NoSecrets(why.to_string()));
        refused.or_else(|| self.got.denied.get(name).cloned().map(NotHere::Refused))
    }

    /// The names that the settings of the machine keep from its jobs.
    pub fn denied(&self) -> impl Iterator<Item = (&String, &Refusal)> {
        self.got.denied.iter()
    }

    /// The value of one, for azci itself, or why it is not there.
    pub fn value(&self, name: &str) -> Result<Zeroizing<String>, String> {
        match (self.got.values.get(name), self.why_not(name)) {
            (Some(value), _) => Ok(value.clone()),
            (None, Some(why)) => Err(format!("the run has no {name}: {why}")),
            (None, None) => Err(format!("the run has no {name}: \"from\" in azci.json names its store, and --secret {name} takes it from yours")),
        }
    }

    /// The names that this job reads and the run holds.
    pub fn names_for(&self, entry: &Entry) -> Vec<String> {
        entry.secrets.iter().filter(|name| self.got.values.contains_key(*name)).cloned().collect()
    }

    /// Those with their values, packed; empty when the job reads none.
    pub fn pack_for(&self, entry: &Entry) -> Zeroizing<Vec<u8>> {
        let names = self.names_for(entry);
        let some: Values = self.got.values.iter().filter(|(name, _)| names.contains(name)).map(|(name, value)| (name.clone(), value.clone())).collect();
        Zeroizing::new(secrets::pack(&some))
    }

    /// The texts that no log may show.
    pub fn hidden(&self) -> Vec<String> {
        secrets::hidden(&self.got.values)
    }
}

/// The name in `${{ secrets.NAME }}`, when the expression is that and nothing more.
fn name_in(part: &str) -> Option<&str> {
    let name = part.trim().strip_prefix("secrets.")?;
    (!name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).then_some(name)
}

/// The secrets a job reads: in its `env:`, in the scripts and the inputs of its steps, in its outputs. A step gets a secret by its name, whatever
/// the expression around it is (`action_context.rs`). `github.token` is the secret `GITHUB_TOKEN`, and an action asks for it by itself.
pub fn read_by(job: &Job) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut read = |text: &str| {
        for reference in expr::references_in(text) {
            if reference.eq_ignore_ascii_case("github.token") {
                names.insert(crate::action_context::TOKEN.to_string());
            } else if let Some(name) = name_in(&reference) {
                names.insert(name.to_string());
            }
        }
    };
    job.env_open.values().for_each(|text| read(text));
    job.outputs.iter().for_each(|(_, text)| read(text));
    job.image.iter().flat_map(|image| image.flags.iter().chain([&image.name])).for_each(|text| read(text));
    let mut foreign = false;
    for step in &job.steps {
        step.env_open.values().for_each(|text| read(text));
        match &step.what {
            What::Run { script, .. } => read(script),
            What::Uses { action, with, .. } => {
                with.values().for_each(|text| read(text));
                foreign |= action.starts_with("./") || crate::job_run::is_marketplace(action);
            }
            What::Nothing => {}
        }
    }
    if foreign {
        names.insert(crate::action_context::TOKEN.to_string());
    }
    names
}

/// The marks around a name in a value of `env:`. A text that comes from outside never holds them: the reader of the YAML files refuses them, and
/// [`foreign`] takes them out of everything else (what a step wrote, the message of a commit, the payload of an event, the outputs of a job).
const OPEN: char = '\u{1}';
const CLOSE: char = '\u{2}';

/// Whether a text holds one of the two marks.
pub fn holds_mark(text: &str) -> bool {
    text.contains([OPEN, CLOSE])
}

/// A text from outside: whoever could write a mark could name any secret of the job, and gets it.
pub fn foreign(text: &str) -> String {
    if holds_mark(text) {
        text.replace([OPEN, CLOSE], "\u{fffd}")
    } else {
        text.to_string()
    }
}

/// Whether a word between two marks is the name of a variable: it goes into the text of a shell as it is.
fn is_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn marked(text: &str, names: &[String]) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("${{") {
        let Some(end) = rest[at..].find("}}") else { break };
        out.push_str(&rest[..at]);
        match name_in(&rest[at + 3..at + end]).filter(|name| names.iter().any(|n| n == name)) {
            Some(name) => out.extend([OPEN.to_string(), name.to_string(), CLOSE.to_string()]),
            None => out.push_str(&rest[at..at + end + 2]),
        }
        rest = &rest[at + end + 2..];
    }
    out.push_str(rest);
    out
}

/// Marks the secrets the job is given in every `env:` of the workflow, so that a value which holds one counts as known.
pub fn mark(workflow: &mut Workflow, names: &[String]) {
    if names.is_empty() {
        return;
    }
    for job in &mut workflow.jobs {
        job.env_open.values_mut().for_each(|text| *text = marked(text, names));
        for step in &mut job.steps {
            step.env_open.values_mut().for_each(|text| *text = marked(text, names));
        }
    }
}

/// The names of the marked secrets in the values of an `env:`.
pub fn marked_in<'a>(values: impl Iterator<Item = &'a str>) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for value in values {
        let mut rest = value;
        while let Some((name, behind)) = rest.split_once(OPEN).and_then(|(_, after)| after.split_once(CLOSE)) {
            if is_name(name) {
                names.insert(name.to_string());
            }
            rest = behind;
        }
    }
    names
}

/// The secrets of `pack` that `names` lists, packed again.
pub fn only(pack: &[u8], names: &BTreeSet<String>) -> Result<Zeroizing<Vec<u8>>, String> {
    if names.is_empty() {
        return Ok(Zeroizing::new(Vec::new()));
    }
    let some: Values = secrets::unpack(pack)?.into_iter().filter(|(name, _)| names.contains(name)).collect();
    Ok(Zeroizing::new(secrets::pack(&some)))
}

/// A value of `env:` as a word of the shell: quoted, and a marked secret as the variable that holds it.
pub fn shell_value(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some((before, after)) = rest.split_once(OPEN) {
        let Some((name, behind)) = after.split_once(CLOSE) else { break };
        if !before.is_empty() {
            out.push_str(&quote(before));
        }
        match is_name(name) {
            true => out.push_str(&format!("\"${{{name}}}\"")),
            false => out.push_str(&quote(name)),
        }
        rest = behind;
    }
    if !rest.is_empty() || out.is_empty() {
        out.push_str(&quote(rest));
    }
    out
}

#[cfg(test)]
#[path = "ci_secrets_test.rs"]
mod tests;
