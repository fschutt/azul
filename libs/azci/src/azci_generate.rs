//! `azci config generate`: azci.json out of what the workflows of a repository do.
//!
//! Each job gets the hosts that its own steps need. Each host has its reason, a command and the place where it stands. A registry that the repository
//! names (`.npmrc`, a lock file) counts and not the public one. A secret goes to the hosts of the commands that read it, and to none where the reading does not say it. What was not understood is
//! listed and opens nothing. A host that only looks like a well-known one is named and never written.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use azlin_lookalike::{is_like, Known};
use serde_json::{json, Map, Value};
use serde_yaml::Value as Yaml;

use crate::{
    action_meta::{field, text as plain_text},
    azci_json::{self, fits, Ask, File, Groups, Who},
    catalogue::Catalogue,
    check::{self, Ran},
    door_reach::{self, API},
    shell::{program_base, Command},
    workflow, yaml_read,
};

const LARGEST_FILE: u64 = 64 << 20;
/// Of a program or a Makefile, to see which package managers it names.
const LARGEST_PROGRAM: u64 = 1 << 20;
const MOST_FILES: usize = 300;

/// The domains that a workflow takes programs and packages from: a name that only looks like one of them is somebody else's.
static WELL_KNOWN: [&str; 23] = [
    "npmjs.org", "yarnpkg.com", "crates.io", "pypi.org", "pythonhosted.org", "rubygems.org", "golang.org", "maven.org", "nuget.org", "packagist.org", "github.com",
    "githubusercontent.com", "ghcr.io", "docker.io", "docker.com", "quay.io", "gitlab.com", "debian.org", "ubuntu.com", "alpinelinux.org", "apache.org", "gradle.org", "rust-lang.org",
];

/// One package manager: how it finds its registry, and where it publishes.
struct Manager {
    programs: &'static [&'static str],
    /// The first words that need no registry; every other one does.
    quiet: &'static [&'static str],
    /// The registry when nobody names one.
    public: &'static [&'static str],
    /// Files that name another one: the name of the file, and the words behind which an address stands.
    names: &'static [(&'static str, &'static [&'static str])],
    /// Files that say where each package came from.
    locks: &'static [(&'static str, &'static [&'static str])],
    publishes: &'static [&'static str],
    /// The hosts of a publish; empty: the registry.
    to: &'static [&'static str],
    /// The variables that its login is read from.
    login: &'static [&'static str],
}

static MANAGERS: [Manager; 10] = [
    Manager {
        programs: &["npm", "npx", "pnpm", "pnpx", "bun", "bunx"],
        quiet: &["run", "test", "t", "start", "pack", "version", "config", "set", "build", "root", "bin", "prune", "rebuild"],
        public: &["registry.npmjs.org"],
        names: &[(".npmrc", &["registry="]), (".yarnrc.yml", &["npmRegistryServer:"])],
        locks: &[("package-lock.json", &["\"resolved\":"]), ("npm-shrinkwrap.json", &["\"resolved\":"]), ("pnpm-lock.yaml", &["tarball:"])],
        publishes: &["publish"],
        to: &[],
        login: &["NODE_AUTH_TOKEN", "NPM_TOKEN", "NPM_CONFIG_TOKEN"],
    },
    Manager {
        programs: &["yarn"],
        quiet: &["run", "test", "start", "build", "pack", "version", "config", "set", "lint", "workspace", "workspaces"],
        public: &["registry.yarnpkg.com"],
        names: &[(".yarnrc.yml", &["npmRegistryServer:"]), (".yarnrc", &["registry "]), (".npmrc", &["registry="])],
        locks: &[("yarn.lock", &["resolved "])],
        publishes: &["publish"],
        to: &[],
        login: &["NODE_AUTH_TOKEN", "NPM_TOKEN", "YARN_NPM_AUTH_TOKEN"],
    },
    Manager {
        programs: &["pip", "pip3", "pipx", "uv", "uvx", "poetry", "pdm", "hatch", "twine", "pipenv"],
        quiet: &["check", "version", "config", "list", "show", "freeze", "cache", "env", "shell"],
        public: &["pypi.org", "files.pythonhosted.org"],
        names: &[("requirements.txt", &["index-url", "-i "]), ("pip.conf", &["index-url"])],
        locks: &[("uv.lock", &["registry =", "url ="]), ("poetry.lock", &["url ="])],
        publishes: &["publish", "upload"],
        to: &["upload.pypi.org"],
        login: &["TWINE_PASSWORD", "UV_PUBLISH_TOKEN", "POETRY_PYPI_TOKEN_PYPI", "HATCH_INDEX_AUTH", "PDM_PUBLISH_PASSWORD"],
    },
    Manager {
        programs: &["cargo", "cross"],
        quiet: &["fmt", "clean", "tree", "locate-project", "pkgid", "version", "help"],
        public: &["index.crates.io", "static.crates.io"],
        names: &[],
        locks: &[("Cargo.lock", &["source = \"git+"])],
        publishes: &["publish", "yank", "owner"],
        to: &["crates.io"],
        login: &["CARGO_REGISTRY_TOKEN", "CARGO_REGISTRIES_CRATES_IO_TOKEN"],
    },
    Manager {
        programs: &["go"],
        quiet: &["fmt", "version", "env", "clean", "tool"],
        public: &["proxy.golang.org", "sum.golang.org"],
        names: &[],
        locks: &[("go.sum", &[])],
        publishes: &[],
        to: &[],
        login: &[],
    },
    Manager {
        programs: &["gem", "bundle", "bundler"],
        quiet: &["exec", "build", "list", "env", "check", "config", "contents", "which"],
        public: &["rubygems.org", "index.rubygems.org"],
        names: &[],
        locks: &[("Gemfile.lock", &["remote:"])],
        publishes: &["push"],
        to: &["rubygems.org"],
        login: &["GEM_HOST_API_KEY", "RUBYGEMS_API_KEY"],
    },
    Manager {
        programs: &["composer"],
        quiet: &["dump-autoload", "dumpautoload", "validate", "run", "run-script", "exec", "test", "config", "check-platform-reqs", "show"],
        public: &["repo.packagist.org", "api.github.com", "codeload.github.com"],
        names: &[],
        locks: &[("composer.lock", &[])],
        publishes: &[],
        to: &[],
        login: &[],
    },
    Manager {
        programs: &["rustup"],
        quiet: &["default", "show", "which", "override", "run", "doc", "man", "completions", "set", "self"],
        public: &["static.rust-lang.org"],
        names: &[],
        // rustup fetches the version that is named here, also when cargo is started ([`Reader::toolchain_of`])
        locks: &[("rust-toolchain.toml", &[]), ("rust-toolchain", &[])],
        publishes: &[],
        to: &[],
        login: &[],
    },
    Manager { programs: &["mvn", "mvnw"], quiet: &[], public: &["repo.maven.apache.org"], names: &[], locks: &[], publishes: &[], to: &[], login: &[] },
    Manager {
        programs: &["gradle", "gradlew"],
        quiet: &[],
        public: &["services.gradle.org", "plugins.gradle.org", "plugins-artifacts.gradle.org", "repo.maven.apache.org"],
        names: &[],
        locks: &[],
        publishes: &[],
        to: &[],
        login: &[],
    },
];

/// The lock files that say the address of every package: their hosts count in the place of the registry. The others name what comes beside it.
static WHOLE: [&str; 4] = ["package-lock.json", "npm-shrinkwrap.json", "yarn.lock", "uv.lock"];

/// Where the packages of the images of GitHub's runners come from.
static UBUNTU: [&str; 3] = ["archive.ubuntu.com", "security.ubuntu.com", "ports.ubuntu.com"];
/// Where GitHub sends who asks for a file of a release.
static RELEASES: [&str; 2] = ["release-assets.githubusercontent.com", "objects.githubusercontent.com"];

/// Addresses that send a download on to another host: the host, a part of the path, and where it goes then.
static SENT_ON: [(&str, &str, &[&str]); 5] = [
    ("github.com", "/releases/", &RELEASES),
    ("github.com", "/archive/", &["codeload.github.com"]),
    ("github.com", "/raw/", &["raw.githubusercontent.com"]),
    ("sh.rustup.rs", "", &["static.rust-lang.org"]),
    ("astral.sh", "", &["github.com", "release-assets.githubusercontent.com", "objects.githubusercontent.com"]),
];

/// The kinds of `network.github`, by the first word of a gh command.
static KINDS: [(&str, &str); 7] = [("pr", "pull_requests"), ("issue", "issues"), ("label", "labels"), ("release", "releases"), ("run", "runs"), ("workflow", "runs"), ("api", "default")];

/// Actions that write to GitHub, and what they write.
static ACTION_KINDS: [(&str, &str); 9] = [
    ("softprops/action-gh-release", "releases"), ("ncipollo/release-action", "releases"), ("actions/create-release", "releases"), ("actions/upload-release-asset", "releases"),
    ("actions/labeler", "labels"), ("peter-evans/create-pull-request", "pull_requests"), ("peter-evans/create-or-update-comment", "comments"),
    ("marocchino/sticky-pull-request-comment", "comments"), ("actions/github-script", "default"),
];

/// Inputs of actions that take a secret, and the hosts that get it.
static ACTION_LOGINS: [(&str, &str, &[&str]); 7] = [
    ("actions/checkout", "token", &["github.com"]),
    ("softprops/action-gh-release", "token", &API),
    ("ncipollo/release-action", "token", &API),
    ("peter-evans/create-pull-request", "token", &["api.github.com", "github.com"]),
    ("actions/github-script", "github-token", &API),
    ("pypa/gh-action-pypi-publish", "password", &["upload.pypi.org"]),
    ("codecov/codecov-action", "token", &["codecov.io", "ingest.codecov.io"]),
];

/// Programs that work with a key themselves: no stand-in helps them.
static HOLDERS: [&str; 7] = ["gpg", "gpg2", "openssl", "ssh-add", "minisign", "signify", "age"];

/// The groups that a written file can have: the hosts that a package manager needs together, by its name, and those of apt and of the files of a release.
/// Two jobs with cargo then have the word `cargo` in their lists.
fn known_groups() -> impl Iterator<Item = (&'static str, BTreeSet<&'static str>)> {
    let managers = MANAGERS.iter().map(|manager| (manager.programs[0], manager.public));
    let all = managers.chain([("apt", &UBUNTU[..]), ("releases", &RELEASES[..])]);
    // every job reaches the API of GitHub through azci, so it is in no list
    all.map(|(name, hosts)| (name, hosts.iter().copied().filter(|host| !API.contains(host)).collect::<BTreeSet<_>>())).filter(|(_, hosts)| hosts.len() > 1)
}

/// Why a job needs the machine itself.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NeedsNative {
    /// It names its place there (`env: AZCI_PLACE`), which only a native job has.
    Place { job: String, file: String },
    /// It installs these packages of Ubuntu, which only a native machine runs or links (`apt-packages.toml`, `native`).
    Packages { job: String, file: String, packages: BTreeSet<String> },
}

impl NeedsNative {
    /// `json`: how a reader of the file names it.
    fn told(&self) -> String {
        match self {
            NeedsNative::Place { job, file } => format!("{job} in {file} names its place ({})", crate::own_lane::PLACE_VARIABLE),
            NeedsNative::Packages { job, file, packages } => format!("{job} in {file} installs {}", some(packages)),
        }
    }
}

/// Where a secret goes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Goes {
    pub hosts: BTreeSet<String>,
    /// A program of the job works with the value.
    pub held: bool,
    /// The places that read it.
    pub at: BTreeSet<String>,
}

/// Hosts, each with the commands that need it and where they stand.
pub type Reasons = BTreeMap<String, BTreeSet<String>>;

/// What the workflows need.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    /// The hosts of each job and why.
    pub hosts: BTreeMap<Who, Reasons>,
    /// The workflow files that run only when another one calls them, by their names in azci.json. Their jobs stand there under the file that calls.
    pub called: BTreeSet<String>,
    pub kinds: BTreeMap<String, BTreeSet<String>>,
    pub secrets: BTreeMap<String, Goes>,
    /// The jobs that need the machine itself.
    pub native: BTreeSet<NeedsNative>,
    /// Names that only look like a well-known host, a sentence for each.
    pub fakes: BTreeSet<String>,
    /// What the reading does not say.
    pub open: BTreeSet<String>,
    /// The workflow files that cannot be read, and why.
    pub unread: BTreeSet<String>,
    /// Hosts that are open and may be look-alikes, a sentence for each.
    pub alike: BTreeSet<String>,
    /// The secrets that the workflow files name at any place.
    pub uses: Uses,
}

/// The secrets that a workflow can take.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Uses {
    /// These, in capitals: GitHub reads the name of a secret in any letters.
    Names(BTreeSet<String>),
    /// Every one: a name is worked out in the run, or a workflow of another repository gets all of them.
    Every,
}

impl Default for Uses {
    fn default() -> Uses {
        Uses::Names(BTreeSet::new())
    }
}

impl Uses {
    /// Reads every place of a workflow file that can name a secret. The value of an `if` is an expression with and without its marks.
    fn read(&mut self, yaml: &Yaml, is_condition: bool) {
        match yaml {
            Yaml::String(text) if is_condition => self.expression(text),
            Yaml::String(text) => text.split("${{").skip(1).for_each(|part| self.expression(part.split("}}").next().unwrap_or(""))),
            Yaml::Sequence(items) => items.iter().for_each(|item| self.read(item, false)),
            Yaml::Mapping(map) => {
                for (name, value) in map {
                    self.read(name, false);
                    self.read(value, name.as_str() == Some("if"));
                }
            }
            Yaml::Tagged(tagged) => self.read(&tagged.value, is_condition),
            Yaml::Null | Yaml::Bool(_) | Yaml::Number(_) => {}
        }
    }

    fn expression(&mut self, text: &str) {
        let text = text.to_ascii_uppercase();
        let in_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-');
        for (at, mark) in text.match_indices("SECRETS") {
            let after = &text[at + mark.len()..];
            // `needs.build.outputs.secrets` and `my_secrets` are something else
            if text[..at].ends_with(|c: char| in_name(c) || c == '.') || after.starts_with(in_name) {
                continue;
            }
            let after = after.trim_start();
            let named = after.strip_prefix('.').or_else(|| after.strip_prefix('[')?.trim_start().strip_prefix(['\'', '"'])).unwrap_or("");
            let name: String = named.trim_start().chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            match self {
                Uses::Names(names) if !name.is_empty() => {
                    names.insert(name);
                }
                Uses::Names(_) | Uses::Every => *self = Uses::Every,
            }
        }
    }
}

/// Hosts, each with the file that names it; an empty text where the command or nobody does.
type Named = Vec<(String, String)>;

/// What the files of the repository say about the registry of one of [`MANAGERS`].
#[derive(Default)]
struct Registry {
    names: Named,
    /// Only packages of some scopes come from there (`@acme:registry=`), the rest from the public one.
    beside: bool,
    locks: Named,
    /// The first lock file of the repository for this package manager, for example `Cargo.lock`.
    locked_by: Option<String>,
}

/// Where a command stands.
#[derive(Clone, Copy)]
struct Site<'a> {
    /// The workflow or the script, by its name, and its text.
    file: &'a str,
    text: &'a str,
    /// The script that the command is a line of: that of the step, or the file itself.
    script: &'a str,
    /// The folder of the repository that its step begins in; empty for the top.
    folder: &'a str,
    /// The shell scripts of the repository that the steps start. azci reads the commands in them one by one.
    read: &'a BTreeSet<&'a str>,
}

struct Reader<'a> {
    root: &'a Path,
    /// The files of the repository, without those of `node_modules` and `vendor`.
    files: BTreeSet<String>,
    known: Known,
    registries: Vec<Registry>,
    /// The variables that `.npmrc` takes a login from, and the host of each.
    npm_logins: Vec<(String, String)>,
    /// `github.com/owner/name`
    origin: Option<&'a str>,
    /// The job whose steps are read now: a host is added for this one.
    now: Who,
    found: Found,
}

/// Where the first https address of a text leads.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Address {
    None,
    Host(String),
    /// Its host is a variable or has a port, or programs do not agree on it ([`door_reach::host_of_authority`]).
    NotClear,
}

fn address_of(text: &str) -> Address {
    let Some((_, rest)) = text.split_once("https://") else { return Address::None };
    let end = rest.find(|c: char| c.is_whitespace() || matches!(c, '/' | '"' | '\'' | '?' | '#' | ',')).unwrap_or(rest.len());
    door_reach::host_of_authority(&rest[..end]).map_or(Address::NotClear, Address::Host)
}

/// The names of the secrets in the expressions of a text, without the token that each run has.
fn secrets_in(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for part in text.split("${{").skip(1) {
        let inner = part.split("}}").next().unwrap_or("");
        for (at, mark) in inner.match_indices("secrets") {
            let rest = inner[at + mark.len()..].trim_start_matches(['.', '[', '\'', '"', ' ']);
            let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            if !name.is_empty() && name != crate::action_context::TOKEN {
                found.insert(name);
            }
        }
    }
    found
}

/// The variables of an `env:` or the inputs of a `with:` that hold a secret.
fn holding(map: Option<&Yaml>) -> Vec<(String, BTreeSet<String>)> {
    let pairs = map.and_then(Yaml::as_mapping).into_iter().flatten();
    pairs.filter_map(|(name, value)| Some((plain_text(name)?, secrets_in(&plain_text(value)?)))).filter(|(_, secrets)| !secrets.is_empty()).collect()
}

/// Whether a word is or holds `secrets.NAME`, and not only the beginning of a longer name.
fn names_secret(word: &str, name: &str) -> bool {
    let mark = format!("secrets.{name}");
    secrets_in(word).contains(name) || word.match_indices(&mark).any(|(at, mark)| !word[at + mark.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_'))
}

/// A curl or a wget without what it sends: an address in a header or in a body is not where the request goes.
fn addressed(command: &Command) -> Command {
    let mut out = command.clone();
    if !matches!(program_base(&command.program), "curl" | "wget") {
        return out;
    }
    let long = ["--data", "--data-raw", "--data-binary", "--data-urlencode", "--data-ascii", "--json", "--header", "--form", "--form-string", "--referer", "--user-agent", "--post-data", "--body-data", "--user", "--cookie", "--write-out"];
    let short = ["-d", "-H", "-F", "-e", "-A", "-u", "-b", "-w"];
    let is_curl = program_base(&command.program) == "curl";
    let (mut kept, mut skip) = (Vec::new(), false);
    for word in &command.args {
        if std::mem::take(&mut skip) {
            continue;
        }
        let name = word.split('=').next().unwrap_or("");
        if long.contains(&name) {
            skip = !word.contains('=');
        } else if is_curl && short.contains(&word.as_str()) {
            skip = true;
        } else if !(is_curl && short.iter().any(|flag| word.starts_with(flag))) {
            kept.push(word.clone());
        }
    }
    // where it goes is the same without TLS
    out.args = kept.into_iter().map(|word| if word.contains("://localhost") { word } else { word.replacen("http://", "https://", 1) }).collect();
    out
}

fn reads(command: &Command, variable: &str) -> bool {
    let forms = [format!("${variable}"), format!("${{{variable}}}"), format!("${{{variable}:")];
    command.args.iter().chain(&command.env).any(|word| {
        forms.iter().any(|form| word.match_indices(form.as_str()).any(|(at, form)| form.ends_with(['}', ':']) || !word[at + form.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')))
    })
}

/// The line of a command in the text it stands in.
fn line_in(text: &str, command: &Command) -> Option<usize> {
    let words: Vec<&str> = std::iter::once(command.program.as_str()).chain(command.args.iter().map(String::as_str)).take(3).collect();
    text.lines().position(|line| words.iter().all(|word| line.contains(word))).map(|at| at + 1)
}

/// The path of a file below the top, from a folder of the repository: `../build.py` from `tools/web` is `tools/build.py`. `None`: it leaves the repository.
fn joined(folder: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for part in folder.split('/').chain(path.split('/')) {
        match part {
            "" | "." => {}
            ".." => _ = parts.pop()?,
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// What kind of file starts other programs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Starter {
    /// A Makefile or a justfile: its indented lines are commands.
    Rules,
    /// A `package.json`: `"build": "cargo build"`.
    Package,
    /// Any other program, in Python for example.
    Program,
}

impl Starter {
    fn of(path: &str) -> Starter {
        match program_base(path) {
            "Makefile" | "makefile" | "GNUmakefile" | "justfile" | "Justfile" => Starter::Rules,
            "package.json" => Starter::Package,
            _ => Starter::Program,
        }
    }

    /// Whether a file of this kind starts `program`, as far as its text says: `["cargo", "build"]` in Python, or an indented line `cargo build` in a Makefile.
    /// The name has to stand where a command begins, so the words "let it go on" do not name the program `go`.
    fn starts(self, text: &str, program: &str) -> bool {
        text.match_indices(program).any(|(at, _)| {
            let (before, after) = (&text[..at], &text[at + program.len()..]);
            let of_line = before.rsplit('\n').next().unwrap_or("");
            let (is_quoted, is_next) = (before.ends_with(['"', '\'', '`']), of_line.ends_with("&& ") || of_line.ends_with("; "));
            let is_line = !of_line.is_empty() && of_line.trim_matches([' ', '\t', '@', '-']).is_empty();
            let (is_word, is_name) = (after.chars().next().is_none_or(char::is_whitespace), after.starts_with(['"', '\'', '`']));
            match self {
                Starter::Rules => (is_line || is_next || is_quoted) && (is_word || is_name),
                // `"yarn": "1.22"` names a package and starts no program
                Starter::Package => (is_quoted || is_next) && is_word,
                Starter::Program => is_quoted && (is_word || is_name),
            }
        })
    }
}

impl Reader<'_> {
    fn text_of(&self, path: &str) -> String {
        self.text_within(path, LARGEST_FILE)
    }

    fn text_within(&self, path: &str, most: u64) -> String {
        if !crate::job_run::plain_relative(path) {
            return String::new();
        }
        let file = self.root.join(path);
        let is_file = std::fs::symlink_metadata(&file).is_ok_and(|meta| meta.is_file());
        if is_file { crate::fsio::read_text_capped(&file, most).unwrap_or_default() } else { String::new() }
    }

    /// Reads what the files of the repository say about registries.
    fn registries(&mut self) -> Result<(), String> {
        let repository = crate::git::Repository::at(self.root)?;
        let list = repository.out(&["ls-files", "-z", "--cached", "--others", "--exclude-standard"])?;
        let files: Vec<String> = list.split(|b| *b == 0).map(|name| String::from_utf8_lossy(name).into_owned()).filter(|name| !name.is_empty() && !name.split('/').any(|part| part == "node_modules" || part == "vendor")).collect();
        let known: std::collections::HashSet<&String> = files.iter().collect();
        let tracked: Vec<String> = repository.out(&["ls-files", "-z"])?.split(|b| *b == 0).map(|name| String::from_utf8_lossy(name).into_owned()).filter(|name| known.contains(name)).collect();
        // a folder that was just written has nothing tracked
        let tracked = if tracked.is_empty() { &files } else { &tracked };
        for manager in &MANAGERS {
            let scoped = std::cell::Cell::new(true);
            let not_clear = std::cell::RefCell::new(BTreeSet::new());
            let read = |rows: &[(&str, &[&str])]| -> Named {
                let mut out = Named::new();
                for (name, marks) in rows {
                    for file in files.iter().filter(|file| file.rsplit('/').next() == Some(name)).take(MOST_FILES) {
                        let text = self.text_of(file);
                        let lines = text.lines().map(str::trim_start).filter(|line| !line.starts_with(['#', ';']) && marks.iter().any(|mark| line.contains(mark)));
                        // an index beside the public one, or one for the packages of a scope
                        let hosts: BTreeSet<String> = lines.inspect(|line| scoped.set(scoped.get() && (line.starts_with('@') || line.contains("extra-index-url"))))
                            .filter_map(|line| match address_of(line) {
                                Address::None => None,
                                Address::Host(host) => Some(host),
                                Address::NotClear => {
                                    not_clear.borrow_mut().insert(format!("an address in {file}: where it leads"));
                                    None
                                }
                            })
                            .collect();
                        out.extend(hosts.into_iter().map(|host| (host, file.clone())));
                    }
                }
                out
            };
            let names = read(manager.names);
            let of_scopes = scoped.get();
            // a registry that is named and not understood is not the public one
            let is_named = !names.is_empty() || !not_clear.borrow().is_empty();
            let locks = read(manager.locks);
            let beside = !is_named || of_scopes;
            self.found.open.extend(not_clear.into_inner());
            for (host, file) in names.iter().chain(&locks) {
                if let Some(like) = is_like(host, &self.known).filter(|like| like.sure) {
                    self.found.fakes.insert(format!("{host} only looks like {}: {file}", like.imitates));
                }
            }
            let is_lock = |file: &&String| manager.locks.iter().any(|(name, _)| file.rsplit('/').next() == Some(name));
            let locked_by = tracked.iter().find(is_lock).cloned();
            self.registries.push(Registry { names, beside, locks, locked_by });
        }
        for file in files.iter().filter(|file| file.rsplit('/').next() == Some(".npmrc")).take(MOST_FILES) {
            // `//registry.npmjs.org/:_authToken=${NPM_TOKEN}`
            for line in self.text_of(file).lines().filter_map(|line| line.trim().strip_prefix("//")) {
                let (Some(host), Some(variable)) = (line.split('/').next(), line.split_once("${").and_then(|(_, rest)| rest.split_once('}'))) else { continue };
                let host = host.to_ascii_lowercase();
                if azci_json::is_host(&host) {
                    self.npm_logins.push((variable.0.to_string(), host));
                }
            }
        }
        self.files = files.into_iter().collect();
        Ok(())
    }

    /// Adds a host with its reason for the job that is read, or says that it only looks like a real one.
    fn host(&mut self, host: &str, why: &str) {
        if let Some(like) = is_like(host, &self.known).filter(|like| like.sure) {
            self.found.fakes.insert(format!("{host} only looks like {}: {why}", like.imitates));
            return;
        }
        if !API.contains(&host) {
            let like = is_like(host, &self.known).map(|like| format!(", and its name is like {}", like.imitates)).unwrap_or_default();
            if !like.is_empty() {
                self.found.alike.insert(format!("{host}: {why}{like}"));
            }
            self.found.hosts.entry(self.now.clone()).or_default().entry(host.to_string()).or_default().insert(format!("{why}{like}"));
        }
    }

    /// The hosts that a command reaches with a login or without one, each with the file that names it. `None`: it does not say.
    fn reached(&self, command: &Command) -> Option<Named> {
        let command = &addressed(command);
        let program = program_base(&command.program);
        let words: Vec<&str> = command.args.iter().map(|word| word.trim_matches(['"', '\''])).collect();
        let plain = |hosts: &[&str]| hosts.iter().map(|host| ((*host).to_string(), String::new())).collect::<Named>();
        let named = door_reach::hosts_of(command);
        if matches!(program, "gh") {
            return Some(plain(&API));
        }
        let (program, words) = match (program, words.iter().position(|word| *word == "-m")) {
            (python, Some(at)) if python.starts_with("python") => (*words.get(at + 1)?, words[(at + 2).min(words.len())..].to_vec()),
            _ => (program, words),
        };
        let Some(at) = MANAGERS.iter().position(|manager| manager.programs.contains(&program)) else {
            let says_none = program == "git" && !command.args.iter().any(|word| word.contains("://"));
            return if matches!(program, "curl" | "wget" | "git" | "aria2c") { self.fetched(command, if says_none { Vec::new() } else { named? }) } else { None };
        };
        let manager = &MANAGERS[at];
        let first = words.iter().find(|word| !word.starts_with(['-', '+'])).copied().unwrap_or("");
        let is_version = first.is_empty() && words.iter().any(|word| matches!(*word, "--version" | "-v" | "-V" | "--help" | "-h"));
        if manager.quiet.contains(&first) || is_version {
            return Some(Named::new());
        }
        // an address in the command itself: of the registry (`--registry https://...`), or of one package
        let mut said = Named::new();
        if command.args.iter().any(|word| word.contains("://")) {
            said = named?.into_iter().map(|host| (host, String::new())).collect();
            if words.iter().any(|word| ["--registry", "--index-url", "-i", "--default-index", "--source"].contains(&word.split('=').next().unwrap_or(""))) {
                return Some(said);
            }
        }
        let registry = self.registry(at);
        if manager.publishes.contains(&first) {
            let to = if manager.to.is_empty() { registry } else { plain(manager.to) };
            // cargo builds what it publishes first
            said.extend(to);
            if manager.programs.contains(&"cargo") {
                said.extend(plain(manager.public));
            }
            return Some(said);
        }
        said.extend(self.packages(at));
        if words.iter().any(|word| word.starts_with('+')) {
            said.extend(plain(&["static.rust-lang.org"]));
        }
        Some(said)
    }

    /// Where the packages of one of [`MANAGERS`] come from. A lock file has their addresses; those of git come beside the registry.
    fn packages(&self, at: usize) -> Named {
        let (manager, registry, locks) = (&MANAGERS[at], self.registry(at), &self.registries[at].locks);
        let mut said = Named::new();
        let of_git = |(host, _): &&(String, String)| host == "github.com" || host == "gitlab.com";
        let is_whole = |(_, file): &&(String, String)| WHOLE.contains(&file.rsplit('/').next().unwrap_or(""));
        let (locked, beside): (Vec<&(String, String)>, Vec<&(String, String)>) = locks.iter().filter(|one| !of_git(one)).partition(|one| is_whole(one));
        said.extend(beside.into_iter().cloned());
        let locked: Named = locked.into_iter().cloned().collect();
        said.extend(if locked.is_empty() { registry } else { locked.into_iter().chain(self.registries[at].names.iter().cloned()).collect() });
        for one in locks.iter().filter(of_git) {
            said.push(one.clone());
            if one.0 == "github.com" && !manager.programs.contains(&"cargo") {
                said.push(("codeload.github.com".to_string(), one.1.clone()));
            }
        }
        said
    }

    /// The registry of one of [`MANAGERS`]: the one that the repository names, else the public one.
    fn registry(&self, at: usize) -> Named {
        let own = &self.registries[at];
        let public = MANAGERS[at].public.iter().filter(|_| own.beside).map(|host| ((*host).to_string(), String::new()));
        own.names.iter().cloned().chain(public).collect()
    }

    /// The hosts that take a login from a command: those that it names itself, or the registry that it works with.
    fn takes_login(&self, command: &Command) -> BTreeSet<String> {
        let command = &addressed(command);
        let program = program_base(&command.program);
        if program == "gh" {
            return API.iter().map(|host| (*host).to_string()).collect();
        }
        let has = |words: &[&str]| command.args.iter().any(|arg| words.contains(&arg.as_str()));
        let at = MANAGERS.iter().position(|manager| manager.programs.contains(&program) || (program.starts_with("python") && has(manager.programs)));
        if at.is_none() || command.args.iter().any(|word| word.contains("://")) {
            // two hosts, or one that is known when it runs: which of them gets it is not said
            let named: BTreeSet<String> = door_reach::hosts_of(command).unwrap_or_default().into_iter().collect();
            return if named.len() == 1 { named } else { BTreeSet::new() };
        }
        match at {
            Some(at) if has(MANAGERS[at].publishes) && !MANAGERS[at].to.is_empty() => MANAGERS[at].to.iter().map(|host| (*host).to_string()).collect(),
            // the login of these is one for a publish
            Some(at) if !MANAGERS[at].to.is_empty() => BTreeSet::new(),
            Some(at) => self.registry(at).into_iter().map(|(host, _)| host).collect(),
            None => BTreeSet::new(),
        }
    }

    /// The hosts of an address that a command names, and those that it is sent on to.
    fn fetched(&self, command: &Command, hosts: Vec<String>) -> Option<Named> {
        if program_base(&command.program) == "git" && hosts.is_empty() {
            // without an address it goes to the origin
            let origin = self.origin.and_then(|origin| origin.split('/').next()).filter(|_| crate::ready::network_of(command).is_some());
            return Some(origin.map(|host| (host.to_string(), String::new())).into_iter().collect());
        }
        let on = SENT_ON.iter().filter(|(host, part, _)| command.args.iter().any(|word| word.contains(&format!("https://{host}/")) && word.contains(part)));
        let on: Vec<String> = on.flat_map(|(_, _, to)| to.iter().map(|host| (*host).to_string())).collect();
        (!hosts.is_empty()).then(|| hosts.into_iter().chain(on).map(|host| (host, String::new())).collect())
    }

    /// The files of the repository that a command starts and that azci does not read as a script: `build.py` of `python3 build.py`, the Makefile of `make`,
    /// the `package.json` of `npm run build`.
    fn started(&self, command: &Command, site: &Site<'_>) -> BTreeSet<String> {
        let program = program_base(&command.program);
        let mut folders = vec![site.folder.to_string(), String::new()];
        if self.files.contains(site.file) {
            folders.extend(site.file.rsplit_once('/').map(|(folder, _)| folder.to_string()));
        }
        // `npm run build` starts a line of package.json, and `npm ci` does not
        let first = command.args.first().map_or("", String::as_str);
        let named: &[&str] = match program {
            "make" => &["Makefile", "makefile", "GNUmakefile"],
            "just" => &["justfile", "Justfile"],
            "npm" | "yarn" | "pnpm" | "bun" if matches!(first, "run" | "test" | "t" | "start" | "build") => &["package.json"],
            _ => &[],
        };
        // make -C DIR
        let other = command.args.iter().position(|word| word == "-C").and_then(|at| command.args.get(at + 1));
        folders.extend(other.and_then(|to| joined(site.folder, crate::shell::unquote(to))));
        let top = |word: &str| -> String { ["$GITHUB_WORKSPACE/", "${GITHUB_WORKSPACE}/"].iter().find_map(|begin| word.strip_prefix(begin)).unwrap_or(word).to_string() };
        let words = std::iter::once(&command.program).chain(&command.args).map(|word| crate::shell::unquote(word)).filter(|word| !word.starts_with('-')).map(top);
        let all: Vec<String> = words.chain(named.iter().map(|name| (*name).to_string())).collect();
        folders.iter().flat_map(|folder| all.iter().filter_map(move |word| joined(folder, word))).filter(|path| self.files.contains(path) && !site.read.contains(path.as_str())).collect()
    }

    /// Opens the registry of a package manager that a started file names, when the repository has a lock file for it. Example: `python3 build.py`, and build.py
    /// has the line `run(["cargo", "build"])`. The job then gets the hosts of cargo, with this reason, and those of npm stay closed.
    fn started_by_files(&mut self, command: &Command, site: &Site<'_>, shown: &str, place: &str) {
        for path in self.started(command, site) {
            let text = self.text_within(&path, LARGEST_PROGRAM);
            for (at, manager) in MANAGERS.iter().enumerate() {
                let Some(lock) = self.registries[at].locked_by.clone() else { continue };
                let Some(named) = manager.programs.iter().find(|program| Starter::of(&path).starts(&text, program)) else { continue };
                for (host, by) in self.packages(at) {
                    self.host(&host, &format!("{shown} in {place}: {path} names {named} ({})", if by.is_empty() { &lock } else { &by }));
                }
            }
        }
    }

    /// The file that makes rustup fetch another toolchain when cargo starts: `rust-toolchain.toml` in the folder of the command or in one above it.
    fn toolchain_of(&self, site: &Site<'_>) -> Option<&String> {
        self.files.iter().filter(|file| matches!(program_base(file), "rust-toolchain.toml" | "rust-toolchain")).find(|file| {
            let folder = file.rsplit_once('/').map_or("", |(folder, _)| folder);
            let is_above = folder.is_empty() || site.folder == folder || site.folder.strip_prefix(folder).is_some_and(|rest| rest.starts_with('/'));
            // the script goes there first
            let goes = |line: &str| line.split("cd ").skip(1).any(|to| joined(site.folder, crate::shell::unquote(to.split([' ', ';', '&', ')']).next().unwrap_or(""))).as_deref() == Some(folder));
            is_above || site.script.lines().any(goes)
        })
    }

    /// Reads one command of a step.
    fn command(&mut self, command: &Command, site: &Site<'_>) {
        let program = program_base(&command.program);
        let place = line_in(site.text, command).map_or(site.file.to_string(), |line| format!("{}:{line}", site.file));
        let shown = crate::textfmt::cut(&command.text().replace(char::is_control, " "), 60);
        self.started_by_files(command, site, &shown, &place);
        if matches!(program, "cargo" | "cross" | "rustc" | "rustdoc") {
            if let Some(file) = self.toolchain_of(site).cloned() {
                self.host("static.rust-lang.org", &format!("{shown} in {place} ({file})"));
            }
        }
        let here = |word: &String| ["://localhost", "://127.0.0.1", "://[::1]", "://0.0.0.0"].iter().any(|own| word.contains(own));
        let mut also = |hosts: &[&str]| hosts.iter().for_each(|host| self.host(host, &format!("{shown} in {place}")));
        if matches!(program, "apt-get" | "apt") && crate::ready::network_of(command).is_some() {
            also(&UBUNTU);
        }
        if program == "gh" {
            // the files of the repository itself are here
            if command.args.first().is_some_and(|word| word == "release") && command.args.iter().any(|word| word == "-R" || word.starts_with("--repo")) {
                also(&RELEASES);
            }
            let first = command.args.iter().find(|word| !word.starts_with('-')).map(String::as_str).unwrap_or("");
            let second = command.args.iter().filter(|word| !word.starts_with('-')).nth(1).map(String::as_str);
            if let Some((_, kind)) = KINDS.iter().find(|(word, _)| *word == first) {
                let kind = if matches!((first, second), ("pr" | "issue", Some("comment"))) { "comments" } else { kind };
                self.found.kinds.entry(kind.to_string()).or_default().insert(place);
            }
            return;
        }
        match self.reached(command) {
            Some(hosts) => {
                if matches!(program, "npm" | "yarn" | "pnpm" | "bun") && command.args.first().is_some_and(|word| word == "run") {
                    self.found.open.insert(format!("{shown} in {place}: what it starts"));
                }
                for (host, by) in hosts {
                    let by = if by.is_empty() { String::new() } else { format!(" ({by})") };
                    self.host(&host, &format!("{shown} in {place}{by}"));
                }
            }
            None if command.args.iter().any(here) => {}
            // azci fetches the packages of a distribution itself, and the images
            None if matches!(program, "apt-get" | "apt" | "docker" | "podman") => {}
            // what these start stands in a file that is not read
            None if matches!(program, "make" | "just" | "task" | "rake" | "tox" | "nox") => {
                self.found.open.insert(format!("{shown} in {place}: what it starts"));
            }
            None if crate::ready::network_of(command).is_some() => {
                self.found.open.insert(format!("{shown} in {place}: where it goes"));
            }
            None => {}
        }
    }

    /// Where the secrets of a step go. `variables`: those of the workflow, the job and the step.
    fn secrets(&mut self, step: &Yaml, variables: &[(String, BTreeSet<String>)], commands: &[&Command], logins: &[(String, String)], place: &str) {
        let action = field(step, "uses").and_then(Yaml::as_str).map(|uses| uses.split('@').next().unwrap_or("").to_string());
        let mut told: BTreeMap<String, Goes> = BTreeMap::new();
        for (input, names) in holding(field(step, "with")) {
            let hosts = ACTION_LOGINS.iter().find(|(name, at, _)| Some(*name) == action.as_deref() && *at == input).map(|(_, _, hosts)| *hosts).unwrap_or(&[]);
            for name in names {
                told.entry(name).or_default().hosts.extend(hosts.iter().map(|host| (*host).to_string()));
            }
        }
        let script = field(step, "run").and_then(Yaml::as_str).unwrap_or("");
        let direct = secrets_in(script);
        let named = variables.iter().flat_map(|(variable, names)| names.iter().map(move |name| (Some(variable.as_str()), name.clone())));
        for (variable, secret) in named.chain(direct.into_iter().map(|name| (None, name))) {
            let mut goes = Goes::default();
            for command in commands {
                let program = program_base(&command.program);
                let manager = MANAGERS.iter().find(|manager| manager.programs.contains(&program) || (program.starts_with("python") && command.args.iter().any(|word| manager.programs.contains(&word.as_str()))));
                let login = variable.is_some_and(|variable| match program {
                    "gh" => matches!(variable, "GH_TOKEN" | "GITHUB_TOKEN"),
                    _ => manager.is_some_and(|manager| manager.login.contains(&variable)),
                });
                let npm = variable.and_then(|variable| logins.iter().chain(&self.npm_logins).find(|(name, _)| name == variable)).filter(|_| manager.is_some_and(|manager| manager.programs.contains(&"npm") || manager.programs.contains(&"yarn")));
                if let Some((_, host)) = npm {
                    goes.hosts.extend(Some(host.clone()).filter(|host| !host.is_empty()));
                    continue;
                }
                let used = variable.map_or_else(|| command.args.iter().chain(&command.env).any(|word| names_secret(word, &secret)), |variable| reads(command, variable));
                if used && HOLDERS.contains(&program) {
                    goes.held = true;
                }
                if login || used {
                    goes.hosts.extend(self.takes_login(command));
                }
            }
            let own = told.entry(secret).or_default();
            own.hosts.extend(goes.hosts);
            own.held |= goes.held;
        }
        for (name, goes) in told {
            let hosts: BTreeSet<String> = goes.hosts.into_iter().filter(|host| is_like(host, &self.known).is_none()).collect();
            let all = self.found.secrets.entry(name).or_default();
            all.held |= goes.held;
            all.at.insert(place.to_string());
            all.hosts.extend(hosts);
        }
    }

    fn workflow(&mut self, path: &Path, shown: &str) -> Result<(), String> {
        let name = azci_json::name_of_workflow(self.root, path);
        self.steps(&crate::fsio::read_text_capped(path, 4 << 20)?, shown, &|job| Who::Job { file: name.clone(), job: job.to_string() })
    }

    /// The jobs of the file that need the machine itself.
    fn native(&mut self, read: &workflow::Workflow, report: &check::Report, shown: &str) {
        let table = crate::apt::Table::builtin();
        let is_native = |package: &str| table.lookup(package).0 == crate::apt::Class::Native;
        // a job with services or a container has no native run
        for job in read.jobs.iter().filter(|job| job.platform.os == workflow::Os::Linux && crate::own_lane::unmet(job).is_none()) {
            let (key, file) = (job.key.clone(), shown.to_string());
            if job.env.iter().any(|(name, _)| name == crate::own_lane::PLACE_VARIABLE) {
                self.found.native.insert(NeedsNative::Place { job: key.clone(), file: file.clone() });
            }
            let packages: BTreeSet<String> = report.packages.iter().filter(|one| one.cell == job.id && !one.dynamic && is_native(&one.package)).map(|one| one.package.clone()).collect();
            if !packages.is_empty() {
                self.found.native.insert(NeedsNative::Packages { job: key, file, packages });
            }
        }
    }

    /// Reads the text of a workflow file. `who`: for whom a job of it is in azci.json, by its key; the key of a job of a called file has the job that
    /// calls in front, `publish / upload`.
    fn steps(&mut self, text: &str, shown: &str, who: &dyn Fn(&str) -> Who) -> Result<(), String> {
        let options = workflow::Options { root: Some(self.root.to_path_buf()), ..workflow::Options::default() };
        let mut read = workflow::read(text, shown, &options)?;
        // the jobs of the files that this one calls are jobs of the run
        read.include_called(&options);
        if let (["workflow_call"], Who::Job { file, .. }) = (read.events.iter().map(String::as_str).collect::<Vec<_>>().as_slice(), who("")) {
            self.found.called.insert(file);
        }
        let report = check::check(&read, &Catalogue::default(), Some(self.root));
        if report.is_cut {
            self.found.open.insert(format!("{shown}: it is too large, so not every command of it was read"));
        }
        let scripts: BTreeSet<&str> = report.commands.iter().filter_map(|ran| ran.via.as_deref()).collect();
        let mut texts: BTreeMap<&str, String> = BTreeMap::new();
        for Ran { job, step, via, command } in &report.commands {
            self.now = who(job);
            let step = read.jobs.iter().find(|one| one.key == *job).and_then(|one| one.steps.get((*step)?));
            let folder = step.and_then(|step| joined("", step.working_directory.as_deref()?)).unwrap_or_default();
            match via.as_deref() {
                None => {
                    let script = step.map_or("", |step| if let workflow::What::Run { script, .. } = &step.what { script.as_str() } else { "" });
                    self.command(command, &Site { file: shown, text, script, folder: &folder, read: &scripts });
                }
                Some(script) => {
                    let inner = texts.entry(script).or_insert_with(|| self.text_of(script)).clone();
                    self.command(command, &Site { file: script, text: &inner, script: &inner, folder: &folder, read: &scripts });
                }
            }
        }
        // actions/setup-node writes the registry down for the steps after it
        for job in &read.jobs {
            self.now = who(&job.key);
            for address in job.steps.iter().filter_map(|step| if let workflow::What::Uses { with, .. } = &step.what { with.get("registry-url") } else { None }) {
                match address_of(address) {
                    Address::None => {}
                    Address::Host(host) => self.host(&host, &format!("registry-url in {shown}")),
                    Address::NotClear => _ = self.found.open.insert(format!("registry-url in {shown}: where it leads")),
                }
            }
        }
        self.native(&read, &report, shown);
        let yaml = yaml_read::read(text)?;
        self.found.uses.read(&yaml, false);
        let of_all = holding(field(&yaml, "env"));
        for (key, job) in field(&yaml, "jobs").and_then(Yaml::as_mapping).into_iter().flatten().filter_map(|(key, job)| Some((plain_text(key)?, job))) {
            let of_job = holding(field(job, "env"));
            // a workflow of this repository is read by itself
            let is_elsewhere = field(job, "uses").and_then(Yaml::as_str).is_some_and(|uses| !uses.starts_with("./"));
            if is_elsewhere && field(job, "secrets").and_then(Yaml::as_str) == Some("inherit") {
                self.found.uses = Uses::Every;
            }
            if field(job, "uses").is_some() && field(job, "secrets").is_some() {
                self.found.open.insert(format!("the job {key} in {shown} gives secrets to: a workflow of another file"));
            }
            let mut logins = Vec::new();
            for (at, step) in field(job, "steps").and_then(Yaml::as_sequence).into_iter().flatten().enumerate() {
                // with the variable of its login
                if let Some(address) = field(step, "with").and_then(|with| field(with, "registry-url")).and_then(Yaml::as_str) {
                    let host = match address_of(address) {
                        Address::Host(host) if !is_like(&host, &self.known).is_some_and(|like| like.sure) => host,
                        Address::Host(_) | Address::None | Address::NotClear => String::new(),
                    };
                    logins = vec![("NODE_AUTH_TOKEN".to_string(), host)];
                }
                if let Some(action) = field(step, "uses").and_then(Yaml::as_str) {
                    let name = action.split('@').next().unwrap_or("");
                    if let Some((_, kind)) = ACTION_KINDS.iter().find(|(known, _)| *known == name) {
                        self.found.kinds.entry((*kind).to_string()).or_default().insert(shown.to_string());
                    } else if !name.starts_with("./") && !check::knows_action(name) && !ACTION_LOGINS.iter().any(|(known, ..)| *known == name) {
                        self.found.open.insert(format!("{name} in {shown}: what this action reaches"));
                    }
                }
                let commands: Vec<&Command> = report.commands.iter().filter(|ran| ran.job == key && ran.step == Some(at)).map(|ran| &ran.command).collect();
                let variables: Vec<(String, BTreeSet<String>)> = of_all.iter().chain(&of_job).cloned().chain(holding(field(step, "env"))).collect();
                let place = field(step, "name").and_then(Yaml::as_str).map_or_else(|| format!("{shown}, {key}, step {}", at + 1), |name| format!("{shown}, {key}, {}", crate::textfmt::cut(name, 40)));
                self.secrets(step, &variables, &commands, &logins, &place);
            }
        }
        Ok(())
    }
}

/// Whether a file of this name says where packages come from.
pub fn names_packages(name: &str) -> bool {
    MANAGERS.iter().any(|manager| manager.names.iter().chain(manager.locks).any(|(known, _)| *known == name))
}

/// Whether a file of this name is a list of commands that a program of its own reads: a `Makefile` for make, a `package.json` for `npm run`.
pub fn lists_commands(name: &str) -> bool {
    match Starter::of(name) {
        Starter::Rules | Starter::Package => true,
        Starter::Program => false,
    }
}

fn reader<'a>(root: &'a Path, origin: Option<&'a str>) -> Result<Reader<'a>, String> {
    let mut reader = Reader { root, files: BTreeSet::new(), known: Known::from_domains(WELL_KNOWN), registries: Vec::new(), npm_logins: Vec::new(), origin, now: Who::Command, found: Found::default() };
    reader.registries()?;
    Ok(reader)
}

/// Reads the workflows of a checkout.
pub fn read(root: &Path) -> Result<Found, String> {
    read_files(root, &workflow::find(root), crate::github::origin(root).as_deref())
}

/// Reads one command, as the only step of a job.
pub fn read_command(root: &Path, command: &str, origin: Option<&str>) -> Result<Found, String> {
    let mut reader = reader(root, origin)?;
    reader.steps(&format!("on: push\njobs:\n  command:\n    runs-on: ubuntu-latest\n    steps:\n      - run: {}\n", json!(command)), "the command", &|_| Who::Command)?;
    Ok(reader.found)
}

/// Reads these workflow files of a checkout. `origin`: `github.com/owner/name`.
pub fn read_files(root: &Path, files: &[PathBuf], origin: Option<&str>) -> Result<Found, String> {
    let mut reader = reader(root, origin)?;
    for (at, path) in files.iter().enumerate() {
        let shown = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let is_file = std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file());
        let read = if at >= MOST_FILES { Err(format!("only {MOST_FILES} are")) } else if !is_file { Err("it is no file".to_string()) } else { reader.workflow(path, &shown) };
        if let Err(why) = read {
            reader.found.unread.insert(format!("{shown} is not read: {why}"));
        }
    }
    Ok(reader.found)
}

impl Found {
    /// The jobs that azci.json has a line for, with their hosts.
    fn jobs(&self) -> impl Iterator<Item = (&str, &str, &Reasons)> {
        self.hosts.iter().filter_map(move |(who, hosts)| match who {
            Who::Job { file, job } if !self.called.contains(file) => Some((file.as_str(), job.as_str(), hosts)),
            Who::Job { .. } | Who::Command => None,
        })
    }

    /// The groups that two jobs or more have as a whole.
    fn groups(&self) -> BTreeMap<&'static str, BTreeSet<&'static str>> {
        known_groups().filter(|(_, group)| self.jobs().filter(|(.., hosts)| group.iter().all(|host| hosts.contains_key(*host))).count() > 1).collect()
    }

    /// The hosts of every job as lines of azci.json, for the text that a person reads.
    fn told(&self) -> azci_json::Told {
        let of_job = |(file, job, hosts): (&str, &str, &Reasons)| {
            let who = Who::Job { file: file.to_string(), job: job.to_string() };
            hosts.keys().map(|host| Ask::Allow { who: who.clone(), host: host.clone(), classical: false }).collect::<Vec<_>>()
        };
        let groups: Groups = self.groups().into_iter().map(|(name, hosts)| (name.to_string(), hosts.into_iter().map(|host| (host.to_string(), false)).collect())).collect();
        azci_json::told(&self.jobs().flat_map(of_job).collect(), &groups)
    }

    /// The file, as text: two spaces for each level, one entry a line, the parts in the order of the pages about it and the names in the one of the alphabet.
    pub fn json(&self) -> String {
        let groups = self.groups();
        let mut jobs: BTreeMap<&str, BTreeMap<&str, Vec<&str>>> = BTreeMap::new();
        for (file, job, hosts) in self.jobs() {
            let whole: Vec<&str> = groups.iter().filter(|(_, group)| group.iter().all(|host| hosts.contains_key(*host))).map(|(name, _)| *name).collect();
            let single = hosts.keys().map(String::as_str).filter(|host| !whole.iter().any(|name| groups[name].contains(host)));
            jobs.entry(file).or_default().insert(job, whole.iter().copied().chain(single).collect());
        }
        let mut network = json!({"jobs": jobs});
        if !groups.is_empty() {
            network["groups"] = json!(groups);
        }
        if !self.kinds.is_empty() {
            network["github"] = self.kinds.keys().map(|kind| (kind.clone(), json!("local"))).collect::<Map<_, _>>().into();
        }
        let mut parts = vec![("$schema", json!("https://azul.rs/schemas/azci-1.json")), ("version", json!(1)), ("network", network)];
        let mut secrets = Map::new();
        let goes: Map<String, Value> = self.secrets.iter().filter(|(_, goes)| !goes.is_held()).map(|(name, goes)| (name.clone(), json!(goes.hosts))).collect();
        if !goes.is_empty() {
            secrets.insert("may_go_to".to_string(), goes.into());
        }
        let held: Vec<&String> = self.secrets.iter().filter(|(_, goes)| goes.is_held()).map(|(name, _)| name).collect();
        if !held.is_empty() {
            secrets.insert("in_job".to_string(), json!(held));
        }
        if !secrets.is_empty() {
            parts.push(("secrets", secrets.into()));
        }
        if !self.native.is_empty() {
            let small = crate::own_limits::Limits::small();
            parts.push(("native", json!({"cpus": small.cpus, "memory": small.memory >> 10, "disk": small.disk >> 10, "minutes": small.minutes})));
        }
        // each part is one level deeper in the file than alone; the build with the window would keep the names in the order in which they came
        let text_of = |(name, mut part): (&str, Value)| {
            part.sort_all_objects();
            format!("  {}: {}", json!(name), format!("{part:#}").replace('\n', "\n  "))
        };
        let parts: Vec<String> = parts.into_iter().map(text_of).collect();
        format!("{{\n{}\n}}\n", parts.join(",\n"))
    }

    /// What a file does not have that the workflows need, a line for each.
    pub fn lacking(&self, file: &File) -> Vec<String> {
        let mut out: Vec<String> = self.unread.iter().chain(&self.fakes).cloned().collect();
        for (of, job, hosts) in self.jobs() {
            let who = Who::Job { file: of.to_string(), job: job.to_string() };
            let opens = |host: &str| {
                file.asks.iter().any(|ask| match ask {
                    Ask::Open { who: of } => *of == who,
                    Ask::Allow { who: of, host: pattern, .. } => *of == who && fits(pattern, host),
                    Ask::Redirect { .. } | Ask::Github(_) | Ask::MayGo { .. } | Ask::From { .. } | Ask::InJob(_) | Ask::Deploy(_) | Ask::Branch(_) | Ask::Native(_) | Ask::CommitStatus | Ask::Environment(_) | Ask::Without { .. } => false,
                })
            };
            out.extend(hosts.iter().filter(|(host, _)| !opens(host)).map(|(host, why)| format!("{} lacks {}: {}", who.entry(), json!(host), some(why))));
        }
        // a job with such packages may run elsewhere; one that names its place there runs natively or with cold build folders
        if !file.asks.iter().any(|ask| matches!(ask, Ask::Native(_))) {
            out.extend(self.native.iter().filter(|needs| matches!(needs, NeedsNative::Place { .. })).map(|needs| format!("native is missing: {}", needs.told())));
        }
        for (name, goes) in &self.secrets {
            let held = file.asks.contains(&Ask::InJob(name.clone()));
            let said = held || file.stand_ins.contains(name);
            let lacks: Vec<&String> = goes.hosts.iter().filter(|host| !held && !goes.is_held() && !file.asks.iter().any(|ask| matches!(ask, Ask::MayGo { secret, host: pattern } if secret == name && fits(pattern, host)))).collect();
            if !said && goes.is_held() {
                out.push(format!("secrets.in_job lacks {}: {}", json!(name), some(&goes.at)));
            } else if !said || !lacks.is_empty() {
                out.push(format!("secrets.may_go_to lacks {}: [{}]: {}", json!(name), list(lacks.into_iter()), some(&goes.at)));
            }
        }
        out
    }

    /// The secrets that the file names and the workflows leave alone. The key of `pages.deploy` is for azci itself. Where a workflow is not read, or can
    /// take every secret, all of them count as used.
    pub fn unused(&self, file: &File) -> Vec<String> {
        let used = match &self.uses {
            Uses::Names(names) if self.unread.is_empty() => names,
            Uses::Names(_) | Uses::Every => return Vec::new(),
        };
        let (mut named, mut own) = (file.stand_ins.clone(), BTreeSet::from([crate::action_context::TOKEN.to_string()]));
        for ask in &file.asks {
            match ask {
                Ask::MayGo { secret, .. } | Ask::From { secret, .. } | Ask::InJob(secret) => {
                    named.insert(secret.clone());
                }
                Ask::Deploy(to) => {
                    own.insert(to.secret.clone());
                }
                Ask::Open { .. } | Ask::Allow { .. } | Ask::Redirect { .. } | Ask::Github(_) | Ask::Branch(_) | Ask::Native(_) | Ask::CommitStatus | Ask::Environment(_) | Ask::Without { .. } => {}
            }
        }
        named.into_iter().filter(|name| !own.contains(name) && !used.contains(&name.to_ascii_uppercase())).collect()
    }

    /// What a person reads before the file is written.
    pub fn sheet(&self) -> String {
        let mut out = Vec::new();
        let mut part = |title: &str, lines: Vec<String>| {
            if !lines.is_empty() {
                out.push(title.to_string());
                out.extend(lines.into_iter().map(|line| format!("  {line}")));
            }
        };
        let told = self.told();
        part("jobs:", told.lines);
        part("groups:", told.groups);
        let mut why: Reasons = BTreeMap::new();
        for (.., hosts) in self.jobs() {
            hosts.iter().for_each(|(host, reasons)| why.entry(host.clone()).or_default().extend(reasons.iter().cloned()));
        }
        part("hosts:", why.iter().map(|(host, why)| format!("{host}: {}", some(why))).collect());
        let place = |goes: &Goes| if goes.is_held() { "stays in the job, without a network".to_string() } else if goes.hosts.is_empty() { "nowhere".to_string() } else { goes.hosts.iter().cloned().collect::<Vec<_>>().join(", ") };
        part("secrets:", self.secrets.iter().map(|(name, goes)| format!("{name}: {} ({})", place(goes), some(&goes.at))).collect());
        part("on the machine itself:", self.native.iter().map(NeedsNative::told).collect());
        part("GitHub, answered by azci:", self.kinds.iter().map(|(kind, at)| format!("{kind}: {}", some(at))).collect());
        part("not read:", self.unread.iter().chain(&self.open).cloned().collect());
        part("not written:", self.fakes.iter().cloned().collect());
        if out.is_empty() { "the workflows work offline".to_string() } else { out.join("\n") }
    }
}

impl Goes {
    /// A secret that a program works with and that goes to a host too is no key of the job: the host counts.
    fn is_held(&self) -> bool {
        self.held && self.hosts.is_empty()
    }
}

fn list<'a>(names: impl Iterator<Item = &'a String>) -> String {
    names.map(|name| json!(name).to_string()).collect::<Vec<_>>().join(", ")
}

/// The first reasons, and how many more there are.
fn some(why: &BTreeSet<String>) -> String {
    let first: Vec<&str> = why.iter().take(2).map(String::as_str).collect();
    if why.len() > first.len() { format!("{}, and {} more", first.join(", "), why.len() - first.len()) } else { first.join(", ") }
}

/// `azci config generate [--check | --yes]`
pub fn command(root: &Path, words: &[&str], confirm: &mut dyn FnMut(&str) -> Option<bool>) -> Result<u8, String> {
    let (check, yes) = match words {
        [] => (false, false),
        ["--check"] => (true, false),
        ["--yes"] => (false, true),
        _ => return Err("usage: azci config generate [--check | --yes]".to_string()),
    };
    let found = read(root)?;
    let file = match azci_json::of(root) {
        Ok(file) => file,
        // the file that is there says it in a way that is not read: the person sees how it is said, and changes the file
        Err(why) if !check => {
            crate::say(&format!("{}\n\n{}", found.sheet(), found.json()));
            return Err(why);
        }
        Err(why) => return Err(why),
    };
    if check || file.is_some() {
        let file = file.unwrap_or_default();
        let (lacking, unused) = (found.lacking(&file), found.unused(&file));
        lacking.iter().for_each(|line| crate::say(line));
        found.open.iter().for_each(|line| crate::say(&format!("not read: {line}")));
        if !unused.is_empty() {
            crate::say(&format!("unused secrets, consider removing: {}", unused.join(", ")));
        }
        if lacking.is_empty() {
            crate::say("azci.json has what the workflows need");
        }
        return Ok(u8::from(!lacking.is_empty()));
    }
    let text = found.json();
    // what is written is what azci reads
    azci_json::read(&text)?;
    if !yes {
        match confirm(&format!("{}\n\n{text}\nWrite azci.json? Type yes:", found.sheet())) {
            Some(true) => {}
            Some(false) => return Err("stopped before azci.json was written".to_string()),
            None => {
                crate::say(&format!("{}\n\n{text}", found.sheet()));
                return Err("to write azci.json, say yes at a terminal or add --yes".to_string());
            }
        }
    } else {
        crate::say(&found.sheet());
    }
    crate::step_place::write_first(&root.join(azci_json::NAME), &text)?;
    crate::say("azci.json is written; it counts once it is on the main branch and approved (azci config approve)");
    Ok(u8::from(!found.fakes.is_empty() || !found.unread.is_empty()))
}

#[cfg(test)]
#[path = "azci_generate_test.rs"]
mod tests;
