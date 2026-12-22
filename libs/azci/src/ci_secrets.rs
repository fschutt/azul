//! The secrets of a workflow run (`azci run ci:push --secret NAME`). A job gets the ones that its workflow reads and nothing else.
//!
//! The values are read from the keyring by the process that starts the run and stay in memory: they go to `azci job` over its standard
//! input, to another machine sealed (`mesh/net/seal.rs`), and into a step over the standard input of its shell. No file, no argument and
//! no variable of a process of this machine holds one. The workspace of a job holds the name only: `TOKEN: ${{ secrets.TOKEN }}` becomes
//! `export TOKEN="$TOKEN"`, which the shell of the step fills.
//!
//! A secret is taken in the `env:` of a job or of a step. In a script or in the `with:` of an action GitHub pastes the value into the
//! text, which would write it into a file here, so such a job is left out as it is without `--secret`.

use std::{collections::BTreeSet, rc::Rc};

use azlin_secrets::Zeroizing;

use crate::{
    ci_run::Entry,
    expr,
    secrets::{self, Values},
    shell::quote,
    workflow::{Job, What, Workflow},
};

/// The secrets a run holds for the jobs on one machine: a secret may have another value for each runner.
#[derive(Clone, Default)]
pub struct Held(Rc<Values>, Option<Rc<str>>);

impl Held {
    pub fn new(values: Values) -> Held {
        Held(Rc::new(values), None)
    }

    /// What was asked for is not there for this machine, and why.
    pub fn refused(why: &str) -> Held {
        Held(Rc::new(Values::new()), Some(why.into()))
    }

    /// Whether the job can have its secrets on this machine.
    pub fn serves(&self, entry: &Entry) -> Result<(), String> {
        match &self.1 {
            Some(why) if !entry.secrets.is_empty() => Err(why.to_string()),
            _ => Ok(()),
        }
    }

    /// The names that this job reads and the run holds.
    pub fn names_for(&self, entry: &Entry) -> Vec<String> {
        entry.secrets.iter().filter(|name| self.0.contains_key(*name)).cloned().collect()
    }

    /// Those with their values, packed; empty when the job reads none.
    pub fn pack_for(&self, entry: &Entry) -> Zeroizing<Vec<u8>> {
        let names = self.names_for(entry);
        let some: Values = self.0.iter().filter(|(name, _)| names.contains(name)).map(|(name, value)| (name.clone(), value.clone())).collect();
        Zeroizing::new(secrets::pack(&some))
    }

    /// The texts that no log may show.
    pub fn hidden(&self) -> Vec<String> {
        secrets::hidden(&self.0)
    }
}

/// The name in `${{ secrets.NAME }}`, when the expression is that and nothing more.
fn name_in(part: &str) -> Option<&str> {
    let name = part.trim().strip_prefix("secrets.")?;
    (!name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).then_some(name)
}

/// The secrets of a text: the ones that stand alone in their expression, and whether others are named in another way.
fn read_in(text: &str, names: &mut BTreeSet<String>) -> bool {
    let mut other = false;
    for part in expr::parts(text) {
        match name_in(&part) {
            Some(name) => {
                names.insert(name.to_string());
            }
            None => other |= expr::references(&part).iter().any(|reference| reference.starts_with("secrets.")),
        }
    }
    other
}

/// The secrets a job reads in its `env:` and in those of its steps. A name that it also reads elsewhere is not among them: that use
/// cannot be served here.
pub fn read_by(job: &Job) -> BTreeSet<String> {
    let (mut names, mut elsewhere) = (BTreeSet::new(), BTreeSet::new());
    let mut open = false;
    for text in job.env_open.values() {
        open |= read_in(text, &mut names);
    }
    for step in &job.steps {
        for text in step.env_open.values() {
            open |= read_in(text, &mut names);
        }
        match &step.what {
            What::Run { script, .. } => open |= read_in(script, &mut elsewhere),
            What::Uses { with, .. } => with.values().for_each(|text| open |= read_in(text, &mut elsewhere)),
            What::Nothing => {}
        }
    }
    if open {
        return BTreeSet::new();
    }
    names.difference(&elsewhere).cloned().collect()
}

/// The marks around a name in a value of `env:`. No YAML text holds these control characters.
const OPEN: char = '\u{1}';
const CLOSE: char = '\u{2}';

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
            names.insert(name.to_string());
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
        out.push_str(&format!("\"${{{name}}}\""));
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
