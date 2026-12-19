//! Which repositories may run native steps on this node. A native step runs a program of the node's list as the user who owns the
//! node, so only the repositories of the owners of the node run them. The owners are the `[native] owners` list of `ci.toml` in
//! the AzCI folder of the node; a node without that list takes the GitHub login of its user. Every other repository runs in the
//! WASM lane until a locked lane exists on this node.

use std::{fs, path::Path, process::Command};

/// At most this many owners are read from `ci.toml`; the rest are named in the diagnostic and left out.
const MOST_OWNERS: usize = 16;
/// The longest name of a GitHub account.
const LONGEST_OWNER: usize = 39;

/// Whether this node has a locked lane for the native steps of other repositories. No node has one yet.
pub fn locked_lane_here() -> bool {
    false
}

/// An account name as GitHub writes it: letters, digits and single dashes inside.
fn is_account(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= LONGEST_OWNER
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// The owners of the `[native] owners` list in the text of a `ci.toml`: `None` when the list is absent. Names that are no account
/// name, and the names past the cap, come back in the second part as lines for the person.
pub fn owners_in(text: &str) -> (Option<Vec<String>>, Vec<String>) {
    let mut told = Vec::new();
    let Ok(table) = text.parse::<toml::Table>() else {
        return (None, vec!["ci.toml is no TOML file, so [native] owners is not read".to_string()]);
    };
    let Some(list) = table.get("native").and_then(toml::Value::as_table).and_then(|t| t.get("owners")).and_then(toml::Value::as_array) else {
        return (None, told);
    };
    let mut owners = Vec::new();
    for item in list {
        let Some(name) = item.as_str() else {
            told.push("[native] owners holds an entry that is no text; it is left out".to_string());
            continue;
        };
        if !is_account(name) {
            told.push(format!("[native] owners: {name:?} is no account name; it is left out"));
        } else if owners.len() >= MOST_OWNERS {
            told.push(format!("[native] owners: {name:?} is past the {MOST_OWNERS} that are read; it is left out"));
        } else {
            owners.push(name.to_ascii_lowercase());
        }
    }
    (Some(owners), told)
}

/// The owners of this node: the list of `ci.toml` in `root`, else `login` (the GitHub login of the user, when `gh` tells it).
pub fn owners_of(root: &Path, login: &dyn Fn() -> Option<String>) -> Vec<String> {
    if let Ok(text) = fs::read_to_string(root.join("ci.toml")) {
        let (owners, told) = owners_in(&text);
        for line in told {
            eprintln!("AzCI: {line}");
        }
        if let Some(owners) = owners {
            return owners;
        }
    }
    login().filter(|name| is_account(name)).map(|name| vec![name.to_ascii_lowercase()]).unwrap_or_default()
}

/// The GitHub login of the user of this node, from `gh`.
pub fn gh_login() -> Option<String> {
    let out = Command::new("gh").args(["api", "user", "--jq", ".login"]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The repository (`owner/name`) a job comes from, from the variables of its spec.
pub fn repo_of_variables(variables: &[(String, String)]) -> Option<&str> {
    variables.iter().find(|(name, _)| name == "GITHUB_REPOSITORY").map(|(_, value)| value.as_str())
}

/// Whether a native step may run for `repo`: the repository belongs to one of the owners, or this node has a locked lane. The
/// error is the one line that the log of the job gets.
pub fn check(repo: Option<&str>, owners: &[String], locked_lane: bool) -> Result<(), String> {
    if locked_lane {
        return Ok(());
    }
    let owner_of_repo = repo.and_then(|r| r.split_once('/')).map(|(owner, _)| owner.to_ascii_lowercase());
    if let Some(owner) = &owner_of_repo {
        if owners.iter().any(|o| o == owner) {
            return Ok(());
        }
    }
    let who = if owners.is_empty() { "none are set".to_string() } else { owners.join(", ") };
    Err(format!(
        "native steps run for the repositories of the owners of this node ({who}); {} runs in the WASM lane until a locked lane exists. Owners are set in ci.toml [native] owners.",
        repo.unwrap_or("a job of an unknown repository")
    ))
}

/// [`check`] for the node with the AzCI folder `root`.
pub fn check_here(root: &Path, repo: Option<&str>) -> Result<(), String> {
    check(repo, &owners_of(root, &gh_login), locked_lane_here())
}

#[cfg(test)]
#[path = "native_policy_test.rs"]
mod tests;
