//! What the token of a job may do, as the `permissions:` of its workflow say it (`github_api.rs`).
//!
//! GitHub refuses a call that the workflow did not ask the right for, and so does azci. Otherwise a job could pass here for weeks and fail at
//! GitHub on the day of a release. For a workflow without `permissions:` GitHub asks the settings of the repository, which azci cannot see. Such a workflow
//! may read here, as in a new repository at GitHub, and a refused write names the line that is missing, for example `contents: write`.

use serde_yaml::Value as Yaml;

use crate::{action_meta::field, yaml_read};

/// The rights that a workflow names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Rights {
    /// It names none.
    #[default]
    Unsaid,
    All,
    /// The scopes that may be written to.
    Writes(Vec<String>),
}

fn read(value: &Yaml) -> Rights {
    match value {
        Yaml::String(word) if word == "write-all" => Rights::All,
        Yaml::Mapping(scopes) => Rights::Writes(scopes.iter().filter(|(_, level)| level.as_str() == Some("write")).filter_map(|(scope, _)| scope.as_str().map(str::to_string)).collect()),
        // `read-all`, `{}` and what is not known
        _ => Rights::Writes(Vec::new()),
    }
}

impl Rights {
    /// Those of a job: its own, else those of the file.
    pub fn of(file: &str, job: &str) -> Rights {
        let text = crate::fsio::read_text_capped(std::path::Path::new(file), 4 << 20).unwrap_or_default();
        let Ok(yaml) = yaml_read::read(&text) else { return Rights::Unsaid };
        let own = field(&yaml, "jobs").and_then(|jobs| field(jobs, job)).and_then(|job| field(job, "permissions"));
        own.or_else(|| field(&yaml, "permissions")).map_or(Rights::Unsaid, read)
    }

    /// Whether the token may write to one of the scopes.
    pub fn may_write(&self, scopes: &[&str]) -> May {
        match self {
            Rights::Unsaid => May::Unsaid,
            Rights::All => May::Yes,
            Rights::Writes(list) if list.iter().any(|scope| scopes.contains(&scope.as_str())) => May::Yes,
            Rights::Writes(_) => May::No,
        }
    }
}

/// What a token may do with a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum May {
    Yes,
    No,
    /// The workflow lacks `permissions:`. The call is refused here; at GitHub the settings of the repository would decide.
    Unsaid,
    /// It is the token of a person: only GitHub knows what that one may.
    OfAPerson,
}

/// What the report says of a write that is refused because the workflow asks for no right.
pub static UNSAID: &str = "the workflow has no permissions: line, so its token only reads here";

/// Whether the checkouts of a job keep no login for the pushes after them (`persist-credentials: false`).
pub fn keeps_no_login(file: &str, job: &str) -> bool {
    let text = crate::fsio::read_text_capped(std::path::Path::new(file), 4 << 20).unwrap_or_default();
    let Ok(yaml) = yaml_read::read(&text) else { return false };
    let steps = field(&yaml, "jobs").and_then(|jobs| field(jobs, job)).and_then(|job| field(job, "steps")).and_then(Yaml::as_sequence);
    let checkouts = steps.into_iter().flatten().filter(|step| field(step, "uses").and_then(Yaml::as_str).is_some_and(|uses| uses.starts_with("actions/checkout@")));
    let without: Vec<bool> = checkouts.map(|step| field(step, "with").and_then(|with| field(with, "persist-credentials")).is_some_and(|value| value.as_bool() == Some(false) || value.as_str() == Some("false"))).collect();
    !without.is_empty() && without.iter().all(|one| *one)
}

/// The scopes that let a call write, by what follows `repos/OWNER/NAME`.
pub fn scopes(rest: &[&str]) -> &'static [&'static str] {
    match rest {
        ["releases" | "git" | "contents", ..] => &["contents"],
        // a comment on a pull request counts as one on its issue
        ["issues" | "labels", ..] => &["issues", "pull-requests"],
        ["pulls", ..] => &["pull-requests"],
        ["actions", ..] => &["actions"],
        ["statuses", ..] => &["statuses"],
        ["check-runs" | "check-suites", ..] => &["checks"],
        ["deployments", ..] => &["deployments"],
        ["pages", ..] => &["pages"],
        _ => &[],
    }
}

#[cfg(test)]
#[path = "github_rights_test.rs"]
mod tests;
