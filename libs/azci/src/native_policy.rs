//! Which repositories may run native steps on this node. A native step runs a program of the node's list as the user who owns the
//! node, so only the repositories of the owners of the node run them. The owners are the `[native] owners` list of `ci.toml` in
//! the AzCI folder of the node; a node without that list takes the GitHub login of its user. Every other repository runs in the
//! WASM lane, or in a lane whose box holds what `lock_cases.rs` lists.

use std::{fs, path::Path, time::Duration};

use azlin_run_program::{Env, Program, Run, Time};

use crate::{
    landlock::JobOwner,
    lock_cases::{start, Case, Lane, Stands, Start},
};

/// At most this many owners are read from `ci.toml`; the rest are named in the diagnostic and left out.
const MOST_OWNERS: usize = 16;
/// The longest name of a GitHub account.
const LONGEST_OWNER: usize = 39;

/// The refusal names so many of the cases and counts the others.
const MOST_NAMED: usize = 3;

/// The lane for native steps that run outside of a box, on this system.
pub fn lane_without_a_box() -> Lane {
    if cfg!(windows) {
        Lane::WindowsProgram
    } else if cfg!(target_os = "macos") {
        Lane::MacStep
    } else {
        Lane::LinuxListed
    }
}

/// Whether `lane` may run native jobs of other people. It may when its box stops each case of `lock_cases.rs` that is up to a box. There is no
/// setting for it.
///
/// This asks only what the lane promises. Whether its locks work on this machine is asked when the box starts, for jobs of the owner too
/// (`own_box::Sealed::start`).
///
/// # Errors
///
/// One line that says what such a job could do. The log of the job shows it, and `azci check` shows it for `[jobs] third_party` of the `ci.toml`.
pub fn takes_others(lane: Lane) -> Result<(), String> {
    match start(lane, &|_| None) {
        Start::Runs { .. } => Ok(()),
        Start::Refused { faults } => Err(refused(&faults)),
    }
}

fn refused(faults: &[(Case, Stands)]) -> String {
    let named: Vec<&str> = faults.iter().take(MOST_NAMED).map(|(case, _)| case.words()).collect();
    let more = match faults.len() - named.len() {
        0 => String::new(),
        more => format!(", and {more} more"),
    };
    format!("native jobs of a third party are refused, because they could {}{more}. WASM jobs run as before", named.join(", "))
}

/// Whether a job of `owner` may start a native step in `lane`.
pub fn may_start_natively(owner: JobOwner, lane: Lane) -> Result<(), String> {
    match owner {
        JobOwner::Own => Ok(()),
        JobOwner::ThirdParty => takes_others(lane).map_err(|why| format!("AzCI: {why}")),
    }
}

/// What azci says about `[jobs] third_party = true` in the file `name`. The setting is about steps outside of a box. In a box, a job of anybody
/// runs once the person has approved the azci.json of its repository.
pub fn third_party_option_line(name: &str) -> String {
    let why = takes_others(lane_without_a_box()).err().unwrap_or_else(|| "native jobs of a third party run here".to_string());
    format!("{name}: [jobs] third_party = true has no effect: {why}")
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
    match crate::mesh::settings::text_in(root) {
        Ok(None) => {}
        Ok(Some(text)) => {
            let (owners, told) = owners_in(&text);
            for line in told {
                eprintln!("AzCI: {line}");
            }
            if let Some(owners) = owners {
                return owners;
            }
        }
        // the list may name somebody else, or nobody
        Err(why) => {
            eprintln!("AzCI: {why}: this node has no owner until this file can be read");
            return Vec::new();
        }
    }
    login().filter(|name| is_account(name)).map(|name| vec![name.to_ascii_lowercase()]).unwrap_or_default()
}

/// The GitHub login of the user of this node, from `gh`.
pub fn gh_login() -> Option<String> {
    // not in the folder that azci was started in: gh asks git there, and that one obeys the settings of the repository
    let env = Env::WholeOfThePerson { because: "gh takes the login and the server from GH_TOKEN, GH_HOST and GH_CONFIG_DIR" };
    let run = Run::new(Program::on_path("gh"), ["api", "user", "--jq", ".login"], env, Time::AtMost(Duration::from_secs(60)));
    let ran = run.folder(std::env::temp_dir()).run().ok()?;
    ran.went_well().then(|| ran.out.text().trim().to_string())
}

/// The file of a job folder that holds its repository. Only code of this node writes it, from the checkout the node started the
/// job in ([`repo_of_remote`]); a job that arrives from another machine has none.
pub static REPO_FILE: &str = "repo";

/// The repository (`owner/name`) that the `origin` remote of a checkout names. The variables of a job and the environment are not read.
pub fn repo_of_remote(checkout: &Path) -> Option<String> {
    crate::github::repository(&crate::git::Repository::at(checkout).and_then(|repository| repository.address("origin")).ok()?)
}

/// The repository that this node noted for the job in `dir`, if it did.
pub fn repo_of_job(dir: &Path) -> Option<String> {
    let text = fs::read_to_string(dir.join(REPO_FILE)).ok()?;
    let repo = text.trim();
    (!repo.is_empty() && repo.len() <= 140).then(|| repo.to_string())
}

/// Whether `repo` may run a native step in `lane`. It may when it belongs to one of the owners, or when the lane takes jobs of other people. The
/// error is the line for the log of the job.
pub fn check(repo: Option<&str>, owners: &[String], lane: Lane) -> Result<(), String> {
    if takes_others(lane).is_ok() {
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

/// [`check`] for the node with the AzCI folder `root` and a program of its own list.
pub fn check_here(root: &Path, repo: Option<&str>) -> Result<(), String> {
    check(repo, &owners_of(root, &gh_login), Lane::LinuxListed)
}

#[cfg(test)]
#[path = "native_policy_test.rs"]
mod tests;
