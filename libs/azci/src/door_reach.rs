//! What a command of a workflow reaches, read from its words before it runs (`door.rs`).
//!
//! The check says with it which job stays closed for want of a host in `azci.json`, and the plan tells a step that writes to GitHub and nothing
//! else from one that publishes: the first runs here, because azci answers it.

use crate::{
    azci_json::{self, Ask, Rules, Who},
    shell::{program_base, Command},
};

/// How the name of a program ends that reaches a host which azci.json could open: `curl (a.example is closed)`.
pub static NOT_OPEN: &str = " is closed)";
/// The hosts of the API of GitHub: azci answers there for the repository of the job.
pub static API: [&str; 2] = ["api.github.com", "uploads.github.com"];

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

/// The host in what stands between `https://` and the next slash: `user@registry.npmjs.org:443`. `None`: it is no name of a host, or programs do not
/// agree on it. A backslash is a slash for npm and a letter for others, so `evil.example\@registry.npmjs.org` is one host or the other.
pub fn host_of_authority(authority: &str) -> Option<String> {
    let host = authority.rsplit('@').next().unwrap_or("").trim_end_matches(":443").to_ascii_lowercase();
    (!authority.contains('\\') && azci_json::is_host(&host)).then_some(host)
}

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
    // `http://` leaves nowhere, and a variable is not known
    Some(host_of_authority(&rest[..end]).filter(|_| word[..at].ends_with("https")).unwrap_or_default())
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

/// Whether a command is a `git push` to the repository of the job: to its origin, or to its address on github.com. Where a remote of another name
/// leads, and a push over ssh, nobody can answer here.
fn is_own_push(command: &Command, own: &dyn Fn() -> Option<String>) -> bool {
    let mut words = command.args.iter().map(|word| word.trim_matches(['"', '\'']));
    let mut before = None;
    while let Some(word) = words.next() {
        if matches!(word, "-C" | "-c") {
            words.next();
        } else if !word.starts_with('-') {
            before = Some(word);
            break;
        }
    }
    if before != Some("push") {
        return false;
    }
    let mut to = None;
    while let Some(word) = words.next() {
        if ["--repo", "--receive-pack", "--exec", "--mirror", "--no-verify"].iter().any(|flag| word.split('=').next() == Some(flag)) {
            return false;
        }
        if matches!(word, "-o" | "--push-option") {
            words.next();
        } else if !word.starts_with('-') {
            to = Some(word);
            break;
        }
    }
    let Some(to) = to.filter(|to| *to != "origin") else { return true };
    // `https://x-access-token:$TOKEN@github.com/$GITHUB_REPOSITORY.git`
    let address = to.strip_prefix("https://").map(|rest| rest.split_once('@').map_or(rest, |(_, rest)| rest)).and_then(|rest| rest.strip_prefix("github.com/"));
    address.map(|name| name.trim_end_matches('/').trim_end_matches(".git")).is_some_and(|name| ["$GITHUB_REPOSITORY", "${GITHUB_REPOSITORY}", "${{github.repository}}"].contains(&name.replace(' ', "").as_str()) || own().is_some_and(|own| own.eq_ignore_ascii_case(name)))
}

/// Whether a command does no more than ask GitHub: its API, or a push to the repository of the job, whose name `own` says.
pub fn is_github_call(command: &Command, own: &dyn Fn() -> Option<String>) -> bool {
    match program_base(&command.program) {
        "gh" => true,
        "git" => is_own_push(command, own),
        "curl" | "wget" => hosts_of(command).is_some_and(|hosts| !hosts.is_empty() && hosts.iter().all(|host| API.contains(&host.as_str()))),
        _ => false,
    }
}

/// What the jobs of one workflow file reach, each by its own lines of azci.json.
#[derive(Clone, Debug, Default)]
pub struct Reach {
    rules: Rules,
    /// The name of the file in azci.json.
    file: String,
    /// The jobs have no door.
    shut: bool,
    /// The run brings its pages somewhere itself (`ci_pages.rs`).
    pages: bool,
    /// The engine has a network inside of a job (`services.rs`).
    services: bool,
}

impl Reach {
    /// What azci.json opens, as far as the owner of this machine approved it. `file`: the workflow, by the name that azci.json has for it
    /// ([`azci_json::name_of_workflow`]).
    pub fn new(rules: Rules, file: String) -> Reach {
        Reach { rules, file, shut: false, pages: false, services: false }
    }

    /// Of a machine whose jobs have no door: every command that goes out is one too many.
    pub fn none() -> Reach {
        Reach { rules: Rules::default(), file: String::new(), shut: true, pages: false, services: false }
    }

    pub fn with_pages(mut self, pages: bool) -> Reach {
        self.pages = pages;
        self
    }

    pub fn with_services(mut self, services: bool) -> Reach {
        self.services = services;
        self
    }

    pub fn has_services(&self) -> bool {
        self.services
    }

    /// Whether the run deploys pages itself: then nothing of `actions/deploy-pages` runs.
    pub fn has_pages(&self) -> bool {
        self.pages
    }

    /// Whether the jobs have a door: then they have a token for GitHub too.
    pub fn has_a_door(&self) -> bool {
        !self.shut
    }

    /// Whether the job `job` of the file reaches this host.
    fn opens(&self, job: &str, host: &str) -> bool {
        let is_it = |who: &Who| matches!(who, Who::Job { file, job: own } if *file == self.file && own == job);
        API.contains(&host)
            || self.rules.derived.iter().any(|(who, named)| named == host && is_it(who))
            || self.rules.asks.iter().any(|ask| match ask {
                // the door closes it again for a job that holds a secret, and the report says so
                Ask::Open { who } => is_it(who),
                Ask::Allow { who, host: pattern, .. } => azci_json::fits(pattern, host) && is_it(who),
                // of a job that has the secret: the door knows which one that is
                Ask::MayGo { host: pattern, .. } => azci_json::fits(pattern, host),
                Ask::Redirect { .. } | Ask::Github(_) | Ask::From { .. } | Ask::InJob(_) | Ask::Deploy(_) | Ask::Branch(_) | Ask::Native(_) | Ask::CommitStatus | Ask::Environment(_) | Ask::Without { .. } => false,
            })
    }

    /// Whether everything that the command reaches is open for the job `job`. An address that is a variable is known when the step runs: the door decides
    /// then, and the report names what it refused.
    pub fn serves(&self, job: &str, command: &Command) -> bool {
        if !self.shut && matches!(program_base(&command.program), "curl" | "wget") {
            return command.args.iter().all(|word| host_in(word).is_none_or(|host| if host.is_empty() { is_variable(word) } else { self.opens(job, &host) }));
        }
        !self.shut && (is_github_call(command, &|| None) || hosts_of(command).is_some_and(|hosts| hosts.iter().all(|host| self.opens(job, host))))
    }

    /// The hosts of a command that are not open for the job `job`, for the line that says what to add.
    pub fn closed(&self, job: &str, command: &Command) -> Vec<String> {
        if self.shut {
            // no line in azci.json would help
            return Vec::new();
        }
        hosts_of(command).unwrap_or_default().into_iter().filter(|host| !self.opens(job, host)).collect()
    }
}

#[cfg(test)]
#[path = "door_reach_test.rs"]
mod tests;
