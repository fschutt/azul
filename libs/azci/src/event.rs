//! The run a workflow is read for: the event that starts it and, for a dispatch, the inputs.
//!
//! The `if:` of a job or a step often reads the event: `github.event_name`, and for `workflow_dispatch` the inputs of the
//! person who started the run (`github.event.inputs.run_mode`). The reader of a workflow does not know them, so such an
//! `if:` is "not known" and the job stays in every report. `azci check` and `azci plan` take `--event <name>` and
//! `--input <name>=<value>` (repeated), and the reader then works the `if:` out: a job whose `if:` is false for the run is
//! left out, with every job that needs it.
//!
//! An input that a dispatch is not given has the default of the file (`on.workflow_dispatch.inputs.<name>.default`), as on
//! GitHub. The reader fills those in (`workflow.rs`), because they are in the file.

use std::collections::BTreeMap;

use crate::expr::{Context, Value};

/// The longest name of an event.
const LONGEST_EVENT: usize = 64;
/// GitHub takes 25 inputs in a dispatch; a few more are read, no more.
pub const MOST_INPUTS: usize = 100;
const LONGEST_INPUT_NAME: usize = 128;
/// GitHub refuses a dispatch with a payload of more characters than this.
const LONGEST_INPUT_VALUE: usize = 65_535;
/// A value longer than this is cut in the line that says what the run is.
const LONGEST_SHOWN: usize = 40;

/// The event of a run, and what a dispatch was given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// `push`, `pull_request`, `workflow_dispatch`, `schedule`, ...
    pub name: String,
    /// The inputs that were given, by name in lower case.
    pub inputs: BTreeMap<String, String>,
}

impl Event {
    /// The event of `--event NAME` and the inputs of `--input name=value`. `None` when neither is given: the reader then knows
    /// nothing about the run. An input alone is the input of a dispatch.
    pub fn from_args(name: Option<&str>, inputs: &[String]) -> Result<Option<Event>, String> {
        if name.is_none() && inputs.is_empty() {
            return Ok(None);
        }
        let name = name.unwrap_or("workflow_dispatch");
        let valid = !name.is_empty()
            && name.len() <= LONGEST_EVENT
            && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !valid {
            return Err(format!("--event {name:?}: an event is named like push, pull_request or workflow_dispatch"));
        }
        if inputs.len() > MOST_INPUTS {
            return Err(format!("{} --input given: at most {MOST_INPUTS} are read", inputs.len()));
        }
        let mut given = BTreeMap::new();
        for text in inputs {
            let Some((key, value)) = text.split_once('=') else {
                return Err(format!("--input {text:?}: use --input name=value"));
            };
            let valid = !key.is_empty()
                && key.len() <= LONGEST_INPUT_NAME
                && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
            if !valid {
                return Err(format!("--input {key:?}: the name of an input has letters, digits, _ and - only"));
            }
            if value.len() > LONGEST_INPUT_VALUE {
                return Err(format!("--input {key}: a value has at most {LONGEST_INPUT_VALUE} characters"));
            }
            if given.insert(key.to_ascii_lowercase(), value.to_string()).is_some() {
                return Err(format!("--input {key} is given twice"));
            }
        }
        if name != "workflow_dispatch" && !given.is_empty() {
            return Err(format!("--input belongs to --event workflow_dispatch: an event {name} has no inputs"));
        }
        Ok(Some(Event { name: name.to_string(), inputs: given }))
    }

    /// What the reader is told: the name of the event and, for a dispatch, the inputs that were given. For any other event the
    /// inputs are null, as they are on GitHub (a called workflow gets its inputs from the job that calls it).
    pub fn facts(&self) -> Context {
        let mut facts = Context::new();
        facts.set("github.event_name", Value::Text(self.name.clone()));
        if self.name == "workflow_dispatch" {
            for (name, value) in &self.inputs {
                facts.set(&format!("github.event.inputs.{name}"), Value::Text(value.clone()));
            }
        } else {
            facts.set_null_under("github.event.inputs");
            if self.name != "workflow_call" {
                facts.set_null_under("inputs");
            }
        }
        facts
    }
}

/// The run that `facts` describe, in a few words: `workflow_dispatch with run_mode=deploy, demos_only=`. `None` when the
/// event is not known.
pub fn describe(facts: &Context) -> Option<String> {
    let Value::Text(name) = facts.get("github.event_name") else { return None };
    if name != "workflow_dispatch" {
        return Some(name);
    }
    let shown = |value: &Value| {
        let text = value.text()?;
        Some(if text.chars().count() > LONGEST_SHOWN {
            format!("{}...", text.chars().take(LONGEST_SHOWN).collect::<String>())
        } else {
            text
        })
    };
    let inputs: Vec<String> = facts.under("github.event.inputs").iter().filter_map(|(key, value)| Some(format!("{key}={}", shown(value)?))).collect();
    if inputs.is_empty() {
        Some(name)
    } else {
        Some(format!("{name} with {}", inputs.join(", ")))
    }
}

#[cfg(test)]
#[path = "event_test.rs"]
mod tests;
