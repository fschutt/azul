//! The CI files of a checkout that an event starts: `ci:push`, `ci:pr` and the other events a workflow names.
//!
//! Every file of `.github/workflows` is read for its `on:`. A file is started by the event when it lists it and the ref of the run passes
//! its filters: a push to a branch `branches` / `branches-ignore`, a push of a tag `tags` / `tags-ignore`, and a pull request `branches` for the
//! branch it goes into. When the branch is not known, nobody knows whether a file that filters by it is started: it is not, and the run says that
//! it left it out. The filters that
//! need the changed files (`paths`, `paths-ignore`) are not known without a diff: the file is kept and the answer says so. A
//! file with a bad `on:` is an error that names it, not a file that is left out.

use std::path::{Path, PathBuf};

use serde_yaml::Value as Yaml;

use crate::{
    ci_ref::{passes, Kind, RunRef, ACTIONS},
    git::{InCommit, Repository},
};

/// The event of no argument: what a push starts.
pub const DEFAULT_WORD: &str = "ci:push";
/// A file larger than this is not read.
const LARGEST_FILE: u64 = 4 << 20;
/// The most bytes of all of them together.
const LARGEST_OF_ALL: u64 = 16 << 20;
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
    /// The files that name the event and that a filter keeps out, with the line that says why.
    pub kept_out: Vec<(PathBuf, String)>,
    /// The files that name the event, and nobody knows here whether their filter keeps them out, and why.
    pub open: Vec<(PathBuf, String)>,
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

/// The files of a commit that can be workflows. Their sizes are looked at before a byte of them is written: git keeps a file once that a commit names
/// five hundred times.
pub fn in_commit(repository: &Repository, sha: &str) -> Result<Vec<InCommit>, String> {
    let is_one = |path: &str| crate::workflow::FOLDERS.iter().filter_map(|place| path.strip_prefix(place)?.strip_prefix('/')).any(|name| !name.is_empty() && !name.contains(['/', '\\']) && !name.starts_with('.'));
    let mut files = repository.files_of(sha, &crate::workflow::FOLDERS)?;
    files.retain(|file| is_one(&file.path));
    if files.len() > MOST_FILES {
        return Err(format!("{} workflow files: at most {MOST_FILES} are read", files.len()));
    }
    let mut all = 0u64;
    for file in &files {
        let bytes = file.bytes.ok_or_else(|| format!("{}: git does not have this file", file.path))?;
        all = all.saturating_add(bytes);
        if bytes > LARGEST_FILE || all > LARGEST_OF_ALL {
            let (is, most) = if bytes > LARGEST_FILE { (format!("it is {}", crate::textfmt::size(bytes)), LARGEST_FILE) } else { ("the workflow files up to this one are too much".to_string(), LARGEST_OF_ALL) };
            return Err(format!("{}: {is}, at most {} are read", file.path, crate::textfmt::size(most)));
        }
    }
    Ok(files)
}

/// The files of `root` that `event` starts for the ref `at` (`None`: not known, so a file that filters by it is not started).
pub fn select(root: &Path, event: &str, at: Option<&RunRef>) -> Result<Selection, String> {
    let mut found = crate::workflow::find(root);
    if found.len() > MOST_FILES {
        return Err(format!("{} workflow files: at most {MOST_FILES} are read", found.len()));
    }
    found.sort();
    let mut selection = Selection { event: event.to_string(), ..Selection::default() };
    for file in found {
        let shown = file.strip_prefix(root).unwrap_or(&file).display().to_string();
        let text = crate::fsio::read_text_capped_as(&file, &shown, LARGEST_FILE)?;
        let yaml: Yaml = crate::yaml_read::read(&text).map_err(|e| format!("{shown}: {e}"))?;
        match starts(&yaml, event, at) {
            Start::No(why) => selection.notes.push(format!("{shown}: not started by {event} ({why})")),
            Start::Out(why) => {
                let line = format!("{shown}: not started by {event} ({why})");
                selection.notes.push(line.clone());
                selection.kept_out.push((file, line));
            }
            Start::Unknown(why) => {
                selection.notes.push(format!("{shown}: whether {event} starts it is not known ({why})"));
                selection.open.push((file, why));
            }
            Start::Yes(notes) => {
                selection.notes.extend(notes.into_iter().map(|note| format!("{shown}: {note}")));
                selection.files.push(file);
            }
        }
    }
    Ok(selection)
}

/// The `name:` of a workflow file, in one line.
pub fn name_of(file: &Path) -> Option<String> {
    let yaml: Yaml = crate::yaml_read::read(&crate::fsio::read_text_capped(file, LARGEST_FILE).ok()?).ok()?;
    let name = crate::textfmt::one_line(yaml.get("name")?.as_str()?, 80);
    (!name.is_empty()).then_some(name)
}

#[derive(Debug, PartialEq, Eq)]
enum Start {
    Yes(Vec<String>),
    /// The file does not name the event.
    No(String),
    /// It names the event, and a filter keeps it out.
    Out(String),
    /// It names the event, and whether a filter keeps it out is not known.
    Unknown(String),
}

/// Why a filter does not let a ref pass.
#[derive(Debug, PartialEq, Eq)]
enum Shut {
    Out(String),
    /// What it asks for is not known, or it cannot be read.
    Unknown(String),
}

/// A name in a list may look like a number (`branches: [2024]`).
fn text(yaml: &Yaml) -> Option<String> {
    match yaml {
        Yaml::String(one) => Some(one.clone()),
        Yaml::Number(one) => Some(one.to_string()),
        Yaml::Bool(one) => Some(one.to_string()),
        _ => None,
    }
}

fn texts(yaml: Option<&Yaml>) -> Vec<String> {
    match yaml {
        Some(Yaml::Sequence(many)) => many.iter().filter_map(text).collect(),
        Some(one) => text(one).into_iter().collect(),
        None => Vec::new(),
    }
}

/// The patterns of a filter that is written. One that holds something else than names is an error: read as no filter it would start the file
/// for every ref.
fn patterns(detail: &Yaml, event: &str, filter: &str) -> Result<Option<Vec<String>>, String> {
    let Some(yaml) = detail.get(filter) else { return Ok(None) };
    let found = texts(Some(yaml));
    let written = yaml.as_sequence().map_or(1, Vec::len);
    if found.is_empty() || found.len() != written {
        return Err(format!("on.{event}.{filter} is not a list of names"));
    }
    Ok(Some(found))
}

fn names(on: &Yaml) -> Vec<String> {
    match on {
        Yaml::Mapping(map) => map.keys().filter_map(|k| k.as_str().map(str::to_string)).collect(),
        other => texts(Some(other)),
    }
}

/// Whether `name` passes a filter and its `-ignore`; the reason when it does not. A file has one of the two.
fn filtered(detail: &Yaml, event: &str, filter: &str, what: &str, name: Option<&str>, says: &str) -> Result<(), Shut> {
    let read = |filter: &str| patterns(detail, event, filter).map_err(Shut::Unknown);
    let (wanted, ignored) = (read(filter)?, read(&format!("{filter}-ignore"))?);
    if wanted.is_none() && ignored.is_none() {
        return Ok(());
    }
    let (wanted, ignored) = (wanted.unwrap_or_default(), ignored.unwrap_or_default());
    let Some(name) = name else {
        return Err(Shut::Unknown(format!("on.{event} filters by {filter}, and {what} is not known here ({says} says it)")));
    };
    if !wanted.is_empty() && !passes(&wanted, name) {
        return Err(Shut::Out(format!("{what} {name} is not in on.{event}.{filter}: {}", wanted.join(", "))));
    }
    if passes(&ignored, name) {
        return Err(Shut::Out(format!("{what} {name} is in on.{event}.{filter}-ignore: {}", ignored.join(", "))));
    }
    Ok(())
}

fn starts(yaml: &Yaml, event: &str, at: Option<&RunRef>) -> Start {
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
    let (as_branch, as_pull) = ("azci run --as refs/heads/NAME", "azci run --as refs/pull/NUMBER/merge --base BRANCH");
    let named = |filter: &str| detail.get(filter).is_some() || detail.get(format!("{filter}-ignore")).is_some();
    let judged = match (event, at.map(RunRef::what)) {
        // a file that filters branches only is not started by a tag, and the other way round
        ("push", Some(Kind::Tag(_))) if named("branches") && !named("tags") => Err(Shut::Out("on.push names only branches, and this is a tag".to_string())),
        ("push", Some(Kind::Tag(tag))) => filtered(detail, event, "tags", "the tag", Some(tag), as_branch),
        ("push", Some(Kind::Branch(_))) if named("tags") && !named("branches") => Err(Shut::Out(format!("on.push names only tags: {}", texts(detail.get("tags")).join(", ")))),
        ("push", Some(Kind::Branch(branch))) => filtered(detail, event, "branches", "the branch", Some(branch), as_branch),
        ("push", _) if named("tags") && !named("branches") => Err(Shut::Unknown("on.push names only tags, and what this commit is pushed as is not known here".to_string())),
        ("push", _) => filtered(detail, event, "branches", "the branch", None, as_branch),
        ("pull_request" | "pull_request_target", _) => {
            let types = texts(detail.get("types"));
            let action = at.and_then(RunRef::action);
            let fits = |kind: &String| action.map_or(ACTIONS.contains(&kind.as_str()), |word| word == kind);
            if types.is_empty() || types.iter().any(fits) {
                filtered(detail, event, "branches", "the branch of the pull request's base", at.and_then(RunRef::base), as_pull)
            } else {
                Err(Shut::Out(format!("on.{event}.types names only {}, and this is {}", types.join(", "), action.unwrap_or("a new commit"))))
            }
        }
        ("workflow_run" | "merge_group", at) => {
            let branch = at.and_then(|at| match at {
                Kind::Branch(name) => Some(name),
                _ => None,
            });
            filtered(detail, event, "branches", "the branch", branch, as_branch)
        }
        _ => Ok(()),
    };
    match judged {
        Ok(()) => {}
        Err(Shut::Out(why)) => return Start::Out(why),
        Err(Shut::Unknown(why)) => return Start::Unknown(why),
    }
    // a push of a tag has no changed files: GitHub does not look at the paths for it
    let tag = matches!(at.map(RunRef::what), Some(Kind::Tag(_)));
    for filter in ["paths", "paths-ignore"] {
        let patterns = texts(detail.get(filter));
        if !patterns.is_empty() && !tag {
            notes.push(format!("on.{event}.{filter} ({}) needs the changed files: assumed to match", patterns.join(", ")));
        }
    }
    Start::Yes(notes)
}

#[cfg(test)]
#[path = "ci_files_test.rs"]
mod tests;
