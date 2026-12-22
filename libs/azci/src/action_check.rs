//! What `azci check` says of an action of the marketplace, before anything runs: the same files are read that the run takes
//! (`action_live.rs`), so both say the same.
//!
//! The code of an action is not run and not understood here. Its text is searched for the programs that it starts by name, so that a job
//! gets their tools.

use std::{collections::BTreeSet, time::Duration};

use crate::{
    action_fetch::Shelf,
    action_js::Home,
    action_live::{Actions, Prepared},
    action_meta::Runs,
    workflow::{self, Step},
};

/// How long a check takes a tag for the commit that it named last. A run asks again.
pub static NAMES_HOLD: Duration = Duration::from_secs(24 * 3600);
/// The most of a program of an action that is searched.
const MOST_PROGRAM: u64 = 64 << 20;
/// How far in front of a name the call stands that starts it.
const REACH: usize = 48;
/// The parts of the names of functions that start a program: `exec`, `getExecOutput`, `spawnSync`, `which`.
static CALLS: [&str; 4] = ["exec", "spawn", "which", "output"];

/// An action as the check sees it.
pub enum Seen {
    /// A program for node, and the programs that it starts by name.
    Script { title: String, programs: BTreeSet<String>, before_the_job: bool },
    /// The steps of a composite action, and its inputs with their defaults.
    Steps { title: String, steps: Vec<Step>, inputs: Vec<(String, Option<String>)> },
    Docker { title: String },
}

/// Reads the action. An error says why it cannot be had.
pub fn look(from: &dyn Actions, action: &str, version: &str) -> Result<Seen, String> {
    let prepared = from.take(action, version)?;
    let title = prepared.title.clone();
    Ok(match &prepared.meta.runs {
        Runs::Docker(_) => Seen::Docker { title },
        Runs::Steps(list) => {
            let inputs = prepared.meta.inputs.iter().map(|(name, input)| (name.clone(), input.default.clone())).collect();
            Seen::Steps { title, steps: workflow::steps_of(list), inputs }
        }
        Runs::Script(script) => {
            let programs = [Some(&script.main), script.pre.as_ref(), script.post.as_ref()].into_iter().flatten().filter_map(|file| text_of(&prepared, file)).flat_map(|text| programs_in(&text)).collect();
            Seen::Script { title, programs, before_the_job: script.pre.is_some() }
        }
    })
}

fn text_of(prepared: &Prepared, file: &str) -> Option<String> {
    match &prepared.home {
        Home::Kept(kept) => kept.file_at(file, MOST_PROGRAM).ok().flatten(),
        Home::Local(_) => None,
    }
}

/// The programs that a JavaScript text starts by a name in its text: `exec.exec('git', [...])`, `io.which("tar", true)`.
pub fn programs_in(text: &str) -> BTreeSet<String> {
    let bytes = text.as_bytes();
    let mut found = BTreeSet::new();
    for (at, _) in text.match_indices('(') {
        let Some(quote @ (b'\'' | b'"' | b'`')) = bytes.get(at + 1).copied() else { continue };
        let rest = &bytes[at + 2..];
        let Some(length) = rest.iter().take(REACH).position(|b| *b == quote) else { continue };
        if !matches!(rest.get(length + 1), Some(b',' | b')')) {
            continue;
        }
        let Ok(name) = std::str::from_utf8(&rest[..length]) else { continue };
        let plain = !name.is_empty() && name.starts_with(|c: char| c.is_ascii_lowercase()) && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c));
        if !plain {
            continue;
        }
        // the name of the function in front of the bracket; a bundler writes `(0, exec.getExecOutput)(`
        let start = (at.saturating_sub(REACH)..at).find(|start| text.is_char_boundary(*start)).unwrap_or(at);
        let before = text[start..at].trim_end_matches(')');
        let function: String = before.chars().rev().take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '$').collect::<Vec<_>>().into_iter().rev().collect();
        let function = function.to_ascii_lowercase();
        if CALLS.iter().any(|call| function.contains(call)) {
            found.insert(name.to_string());
        }
    }
    found
}

/// The shelf that a check reads from.
pub fn shelf<'a>(root: std::path::PathBuf, source: &'a dyn crate::action_fetch::Source) -> Shelf<'a> {
    Shelf { root, source, record: None, names_hold: Some(NAMES_HOLD) }
}

#[cfg(test)]
#[path = "action_check_test.rs"]
mod tests;
