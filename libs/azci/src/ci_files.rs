//! The CI files of a checkout that an event starts: `ci:push`, `ci:pr` and the other events a workflow names.
//!
//! Every file of `.github/workflows` is read for its `on:`. A file is started by the event when it lists it, and for a push when
//! the branch passes `branches` / `branches-ignore` (a push that names only `tags` is not started by a branch). The filters that
//! need the changed files (`paths`, `paths-ignore`) are not known without a diff: the file is kept and the answer says so. A
//! file with a bad `on:` is an error that names it, not a file that is left out.

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde_yaml::Value as Yaml;

use crate::ready::glob;

/// The event of no argument: what a push starts.
pub const DEFAULT_WORD: &str = "ci:push";
/// A file larger than this is not read.
const LARGEST_FILE: u64 = 4 << 20;
/// More workflow files than this in a checkout are not read.
const MOST_FILES: usize = 500;
/// The longest name of an event, as `event.rs` takes.
const LONGEST_EVENT: usize = 64;

/// What the files and the event of one `ci:` word came to.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// The event as GitHub names it: `push`, `pull_request`, ...
    pub event: String,
    /// The files it starts, in the order of their names.
    pub files: Vec<PathBuf>,
    /// One line for each file it does not start, and one for each filter that was not evaluated.
    pub notes: Vec<String>,
}

/// `ci:pr` is `pull_request`, `ci:dispatch` is `workflow_dispatch`; any other name is the name of the event.
pub fn event_of(word: &str) -> Result<String, String> {
    let name = word.strip_prefix("ci:").ok_or_else(|| format!("{word:?} is not a ci:<event> word"))?;
    let event = match name {
        "pr" | "pull-request" | "pull_request" => "pull_request",
        "dispatch" | "manual" => "workflow_dispatch",
        other => other,
    };
    let valid = !event.is_empty() && event.len() <= LONGEST_EVENT && event.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if valid {
        Ok(event.to_string())
    } else {
        Err(format!("{word}: an event is named like ci:push, ci:pr, ci:schedule or ci:dispatch"))
    }
}

/// The branch the checkout is on, read from `.git/HEAD` (no program is started). `None` for a detached head.
pub fn current_branch(root: &Path) -> Option<String> {
    let head = fs::read_to_string(root.join(".git/HEAD")).ok()?;
    head.trim().strip_prefix("ref: refs/heads/").map(str::to_string)
}

/// The files of `root` that `event` starts, for a push to `branch` (`None`: not known, so the branch filter is not applied).
pub fn select(root: &Path, event: &str, branch: Option<&str>) -> Result<Selection, String> {
    let mut found = crate::workflow::find(root);
    if found.len() > MOST_FILES {
        return Err(format!("{} workflow files: at most {MOST_FILES} are read", found.len()));
    }
    found.sort();
    let mut selection = Selection { event: event.to_string(), ..Selection::default() };
    for file in found {
        let shown = file.strip_prefix(root).unwrap_or(&file).display().to_string();
        let size = fs::metadata(&file).map_err(|e| format!("{shown}: {e}"))?.len();
        if size > LARGEST_FILE {
            return Err(format!("{shown}: larger than {} MiB", LARGEST_FILE >> 20));
        }
        let text = fs::read_to_string(&file).map_err(|e| format!("{shown}: {e}"))?;
        let yaml: Yaml = crate::yaml_read::read(&text).map_err(|e| format!("{shown}: {e}"))?;
        match starts(&yaml, event, branch) {
            Start::No(why) => selection.notes.push(format!("{shown}: not started by {event} ({why})")),
            Start::Yes(notes) => {
                selection.notes.extend(notes.into_iter().map(|note| format!("{shown}: {note}")));
                selection.files.push(file);
            }
        }
    }
    Ok(selection)
}

#[derive(Debug, PartialEq, Eq)]
enum Start {
    Yes(Vec<String>),
    No(String),
}

fn texts(yaml: Option<&Yaml>) -> Vec<String> {
    match yaml {
        Some(Yaml::String(one)) => vec![one.clone()],
        Some(Yaml::Sequence(many)) => many.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
        _ => Vec::new(),
    }
}

fn names(on: &Yaml) -> Vec<String> {
    match on {
        Yaml::Mapping(map) => map.keys().filter_map(|k| k.as_str().map(str::to_string)).collect(),
        other => texts(Some(other)),
    }
}

/// Whether `branch` passes the patterns of a push: a `*` does not cross a `/`, a `**` does.
fn branch_matches(pattern: &str, branch: &str) -> bool {
    if pattern.contains("**") {
        return glob(&pattern.replace("**", "*"), branch);
    }
    glob(pattern, branch) && pattern.matches('/').count() == branch.matches('/').count()
}

fn starts(yaml: &Yaml, event: &str, branch: Option<&str>) -> Start {
    let Some(on) = yaml.get("on") else {
        return Start::No("no on:".to_string());
    };
    let listed = names(on);
    if !listed.iter().any(|name| name == event) {
        let all = if listed.is_empty() { "no event".to_string() } else { listed.join(", ") };
        return Start::No(format!("on: {all}"));
    }
    let Some(detail) = on.get(event).filter(|v| v.is_mapping()) else {
        return Start::Yes(Vec::new());
    };
    let mut notes = Vec::new();
    if event == "push" {
        let (branches, ignored, tags) = (texts(detail.get("branches")), texts(detail.get("branches-ignore")), texts(detail.get("tags")));
        if branches.is_empty() && !tags.is_empty() && ignored.is_empty() {
            return Start::No(format!("on.push names only tags: {}", tags.join(", ")));
        }
        match branch {
            Some(branch) => {
                if !branches.is_empty() && !branches.iter().any(|p| branch_matches(p, branch)) {
                    return Start::No(format!("the branch {branch} is not in on.push.branches: {}", branches.join(", ")));
                }
                if ignored.iter().any(|p| branch_matches(p, branch)) {
                    return Start::No(format!("the branch {branch} is in on.push.branches-ignore: {}", ignored.join(", ")));
                }
            }
            None if !branches.is_empty() || !ignored.is_empty() => {
                notes.push("the branch is not known (a detached head), so the branch filter was not applied".to_string());
            }
            None => {}
        }
    }
    for filter in ["paths", "paths-ignore"] {
        let patterns = texts(detail.get(filter));
        if !patterns.is_empty() {
            notes.push(format!("on.{event}.{filter} ({}) needs the changed files: assumed to match", patterns.join(", ")));
        }
    }
    Start::Yes(notes)
}

#[cfg(test)]
#[path = "ci_files_test.rs"]
mod tests;
