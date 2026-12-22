//! What a command of a workflow reaches, read from its words before it runs (`door.rs`).
//!
//! The check says with it which job stays closed for want of a host in `azci.json`, and the plan tells a step that writes to GitHub and nothing
//! else from one that publishes: the first runs here, because azci answers it.

use crate::{
    azci_json::{self, Ask, Rules},
    shell::{program_base, Command},
};

/// How the name of a program ends that reaches a host which azci.json could open: `curl (a.example is closed)`.
pub static NOT_OPEN: &str = " is closed)";
/// The hosts of the API of GitHub: azci answers there for the repository of the job.
static API: [&str; 2] = ["api.github.com", "uploads.github.com"];

/// The hosts that a package manager reaches when nobody told it another one.
static REGISTRIES: [(&[&str], &[&str]); 7] = [
    (&["npm", "npx", "pnpm", "pnpx", "bun", "bunx"], &["registry.npmjs.org"]),
    (&["yarn"], &["registry.yarnpkg.com"]),
    (&["pip", "pip3", "pipx", "uv", "poetry"], &["pypi.org", "files.pythonhosted.org"]),
    (&["cargo"], &["index.crates.io", "static.crates.io"]),
    (&["go"], &["proxy.golang.org", "sum.golang.org"]),
    (&["gem", "bundle"], &["rubygems.org", "index.rubygems.org"]),
    (&["composer"], &["repo.packagist.org", "api.github.com"]),
];

/// The host in a word like `https://host/path` or `-Ourl=...`; `None` for a word without an address, `Some("")` for one whose host is not known
/// before it runs.
fn host_in(word: &str) -> Option<String> {
    let word = word.trim_matches(['"', '\'']);
    for variable in ["$GITHUB_API_URL", "${GITHUB_API_URL}"] {
        if word.contains(variable) {
            return Some("api.github.com".to_string());
        }
    }
    // the files of the releases of the repository itself
    for repository in ["$GITHUB_REPOSITORY/", "${GITHUB_REPOSITORY}/"] {
        if word.contains(&format!("https://github.com/{repository}")) {
            return Some("api.github.com".to_string());
        }
    }
    let at = word.find("://")?;
    let rest = &word[at + 3..];
    let end = rest.find(['/', '?', '#', '"', '\'']).unwrap_or(rest.len());
    let host = rest[..end].rsplit('@').next().unwrap_or("").trim_end_matches(":443").to_ascii_lowercase();
    // `http://` leaves nowhere, and a variable is not known
    Some(if word[..at].ends_with("https") && azci_json::is_host(&host) { host } else { String::new() })
}

/// Whether the host of an https address in a word is a variable of the shell.
fn is_variable(word: &str) -> bool {
    word.split_once("https://").is_some_and(|(_, rest)| rest.starts_with('$'))
}

/// The hosts that the words of a command name, or those of its registry; `None` when they do not say it.
pub fn hosts_of(command: &Command) -> Option<Vec<String>> {
    let named: Vec<String> = command.args.iter().filter_map(|word| host_in(word)).collect();
    if named.iter().any(String::is_empty) {
        return None;
    }
    if !named.is_empty() {
        return Some(named);
    }
    let program = program_base(&command.program);
    REGISTRIES.iter().find(|(names, _)| names.contains(&program)).map(|(_, hosts)| hosts.iter().map(|host| (*host).to_string()).collect())
}

/// Whether a command that writes does no more than call the API of GitHub, with a program that a guest has. `gh` is none yet: a step that writes
/// with it is left out as before.
pub fn is_answered(command: &Command) -> bool {
    program_base(&command.program) != "gh" && is_github_call(command)
}

/// Whether a command does no more than call the API of GitHub.
pub fn is_github_call(command: &Command) -> bool {
    match program_base(&command.program) {
        "gh" => true,
        "curl" | "wget" => hosts_of(command).is_some_and(|hosts| !hosts.is_empty() && hosts.iter().all(|host| API.contains(&host.as_str()))),
        _ => false,
    }
}

/// What the jobs of a checkout reach.
#[derive(Clone, Debug, Default)]
pub struct Reach {
    rules: Rules,
    /// The jobs have no door.
    shut: bool,
}

impl Reach {
    /// What azci.json opens, as far as the owner of this machine approved it.
    pub fn new(rules: Rules) -> Reach {
        Reach { rules, shut: false }
    }

    /// Of a machine whose jobs have no door: every command that goes out is one too many.
    pub fn none() -> Reach {
        Reach { rules: Rules::default(), shut: true }
    }

    /// Whether the jobs have a door: then they have a token for GitHub too.
    pub fn has_a_door(&self) -> bool {
        !self.shut
    }

    fn opens(&self, host: &str) -> bool {
        API.contains(&host)
            || self.rules.asks.iter().any(|ask| match ask {
                // the door closes it again for a job that holds a secret, and the report says so
                Ask::Open => true,
                Ask::Allow { host: pattern, .. } | Ask::MayGo { host: pattern, .. } => azci_json::fits(pattern, host),
                Ask::Redirect { from, .. } => from == host,
                _ => false,
            })
    }

    /// Whether everything that the command reaches is open. An address that is a variable is known when the step runs: the door decides then, and the
    /// report names what it refused.
    pub fn serves(&self, command: &Command) -> bool {
        if !self.shut && matches!(program_base(&command.program), "curl" | "wget") {
            return command.args.iter().all(|word| host_in(word).is_none_or(|host| if host.is_empty() { is_variable(word) } else { self.opens(&host) }));
        }
        !self.shut && (is_github_call(command) || hosts_of(command).is_some_and(|hosts| hosts.iter().all(|host| self.opens(host))))
    }

    /// The hosts of a command that are not open, for the line that says what to add.
    pub fn closed(&self, command: &Command) -> Vec<String> {
        if self.shut {
            // no line in azci.json would help
            return Vec::new();
        }
        hosts_of(command).unwrap_or_default().into_iter().filter(|host| !self.opens(host)).collect()
    }
}

#[cfg(test)]
#[path = "door_reach_test.rs"]
mod tests;
