//! The variables a script finds on GitHub, so that it behaves the same here.

use std::{path::Path, process::Command};

/// Where `$GITHUB_ENV` and `$GITHUB_OUTPUT` point: in the job's sandbox, outside its
/// files, so that what a script writes there is not taken for an output.
const ENV_FILE: &str = "/tmp/github_env";
const OUTPUT_FILE: &str = "/tmp/github_output";

/// Creates those two files: on GitHub they are there before a step starts.
pub const CREATE_FILES: &str = ": >>\"$GITHUB_ENV\" >>\"$GITHUB_OUTPUT\"";

/// Adds the variables of this checkout. A name that is there already stays.
pub fn add(variables: &mut Vec<(String, String)>, checkout: &Path) {
    let git = |args: &[&str]| -> Option<String> {
        let out = Command::new("git")
            .arg("-C")
            .arg(checkout)
            .args(args)
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    // inside GitHub Actions the runner knows better than the checkout
    let given = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let found = [
        ("CI", Some("true".to_string())),
        (
            "GITHUB_REPOSITORY",
            given("GITHUB_REPOSITORY")
                .or_else(|| repository(&git(&["remote", "get-url", "origin"])?)),
        ),
        (
            "GITHUB_SHA",
            given("GITHUB_SHA").or_else(|| git(&["rev-parse", "--verify", "-q", "HEAD"])),
        ),
        (
            "GITHUB_REF",
            given("GITHUB_REF").or_else(|| git(&["symbolic-ref", "-q", "HEAD"])),
        ),
        ("GITHUB_EVENT_NAME", given("GITHUB_EVENT_NAME")),
        ("GITHUB_REF_TYPE", given("GITHUB_REF_TYPE")),
        ("GITHUB_BASE_REF", given("GITHUB_BASE_REF")),
        ("GITHUB_HEAD_REF", given("GITHUB_HEAD_REF")),
        (
            "GITHUB_REF_NAME",
            given("GITHUB_REF_NAME")
                .or_else(|| given("GITHUB_REF").or_else(|| git(&["symbolic-ref", "-q", "HEAD"])).map(|reference| ref_name(&reference))),
        ),
        ("GITHUB_ENV", Some(ENV_FILE.to_string())),
        ("GITHUB_OUTPUT", Some(OUTPUT_FILE.to_string())),
    ];
    for (name, value) in found {
        let Some(value) = value.filter(|v| !v.is_empty() && !v.contains(char::is_control)) else {
            continue;
        };
        if !variables.iter().any(|(there, _)| there == name) {
            variables.push((name.to_string(), value));
        }
    }
}

/// Set by `azci run` for the jobs that it starts: the `GITHUB_*` variables are those of its run. Without it they can be those of a runner of
/// GitHub that carries this one job (`azci job --forge`), whose event and branch are not those of the workflow file.
pub static OF_A_RUN: &str = "AZCI_CI_FACTS";

/// What the run that this process belongs to says of itself (`azci run` starts its jobs with it), as the names of the `github` context: the
/// `if` of a step reads it.
pub fn put_given(facts: &mut crate::expr::Context, variable: &dyn Fn(&str) -> Option<String>) {
    if variable(OF_A_RUN).is_none() {
        return;
    }
    if let Some(at) = crate::ci_ref::given(variable) {
        at.put(facts);
    }
    if let Some(event) = variable("GITHUB_EVENT_NAME").filter(|name| !name.is_empty()) {
        facts.set("github.event_name", crate::expr::Value::Text(event));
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

/// `owner/name` from the address of a repository on GitHub. A name or a token in front of
/// the host is dropped.
pub fn repository(url: &str) -> Option<String> {
    let address = url.split_once("://").map_or(url, |(_, rest)| rest);
    let address = address.split_once('@').map_or(address, |(_, rest)| rest);
    let path = address
        .strip_prefix("github.com/")
        .or_else(|| address.strip_prefix("github.com:"))?;
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, name) = path.split_once('/')?;
    let whole = !owner.is_empty() && !name.is_empty() && !name.contains('/');
    whole.then(|| path.to_string())
}

#[cfg(test)]
#[path = "github_test.rs"]
mod tests;
