//! `azci secret ...`, and the secrets of a job. Stores, keys, scopes and encryption are in
//! the azlin-secrets library, which AzWorkspace uses too; this is its command line.
//!
//! A job gets only the secrets it names with `--secret`, as environment variables. They go
//! to it over stdin, never on a command line, and their values are replaced by `***` in
//! its log. A node gets them from this machine over ssh, so it needs no key.
//!
//! Where azci reaches no keyring and there is no AzWorkspace, it keeps nothing. A run takes a secret that it names from the environment then
//! ([`Given`]), for itself only.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, BufRead, BufReader, IsTerminal, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, PoisonError, RwLock,
    },
    thread,
};

use azlin_local_account::signs::written_out;
use azlin_secrets::{
    check_name, Access, JobScope, Keyring, Scope, Secrets, SecretsError, StoreEntry, StoreKind,
    Zeroizing, DEFAULT_KEY_ID, LOCAL_STORE, SECRETS_PER_JOB,
};

use crate::{
    azci_approve::Files,
    branches::Stands,
    keychain::{self, Dialogs},
    refusal::Refusal,
    rights::Standing,
    shell::quote,
};

/// What a job runs first: read `NAME='value'` lines from stdin and export them.
pub const READ_FROM_STDIN: &str = "set -a\neval \"$(cat)\"\nset +a";
/// More than the secrets of one job can ever be.
pub const LARGEST_PACK: usize = 8 * 1024 * 1024;

pub const USAGE: &str = "\
  azci secret set NAME [SCOPE]       store a secret, its value read from stdin
  azci secret get NAME [SCOPE]       show it, after checking that you are here
  azci secret ls [SCOPE]             names, never values
  azci secret rotate NAME [SCOPE]    a new random value, which is not shown
  azci secret exchange NAME [SCOPE]  the new value from stdin, the old one to stdout
  azci secret delete NAME [SCOPE] [--yes]
  azci secret store                  the stores; * is the active one
  azci secret store use NAME
  azci secret store delete NAME      forget a store and its token; its secrets stay
  azci secret set --store libsql <url> - [--name N]
  azci secret set --store vault <addr> - [--name N]
  azci secret set --store azlin [<keyring-id> [<file>]] [--name N]
                                     connect a store and make it the active one;
                                     `-` reads the token from stdin, and a token
                                     on the command line shows in the process list
SCOPE is --repo R, --env E or --runner R; without one, the organization.";

/// The secrets of a job, by name.
pub type Values = BTreeMap<String, Zeroizing<String>>;
/// The same as one piece of bytes ([`pack`]).
pub type Packed = Zeroizing<Vec<u8>>;

fn say_usage() -> String {
    format!("usage:\n{USAGE}")
}

fn home() -> Result<PathBuf, String> {
    crate::nodehome::home_folder().ok_or_else(|| "HOME is not set".to_string())
}

/// The node folder.
fn root() -> Result<PathBuf, String> {
    root_in(&|name| std::env::var(name).ok())
}

pub(crate) fn root_in(get: &dyn Fn(&str) -> Option<String>) -> Result<PathBuf, String> {
    crate::nodehome::node_dir_in(get)
}

fn open(dialogs: Dialogs) -> Result<Secrets, String> {
    open_in(&root()?, keychain::keyring(dialogs))
}

fn open_in(root: &Path, keyring: Box<dyn Keyring>) -> Result<Secrets, String> {
    #[cfg(all(feature = "gui", feature = "test-hooks"))]
    keychain::read_test_switches();
    Secrets::open(root, keyring).map_err(words)
}

/// An error of the library, in words.
fn words(error: SecretsError) -> String {
    let text = match error {
        SecretsError::NotFound => "there is no secret or store of this name",
        SecretsError::Exists => "that name is taken (names that differ only in case are the same)",
        SecretsError::NoKeyring if cfg!(feature = "gui") => {
            "there is no system keyring here, and AzCI keeps no keys in files"
        }
        SecretsError::NoKeyring => {
            "azci reaches no keyring on this computer, so it keeps no secret. AzWorkspace does \
             (Runners, Stores), and without it a run takes the secrets that it names from the \
             environment"
        }
        SecretsError::KeyringDenied => {
            "the keyring did not hand over the key. A new build of AzCI has to be allowed once: \
             run `azci secret get NAME` in a terminal and choose Always Allow"
        }
        SecretsError::AccountToken => {
            "this is a Turso account token. It can manage all your databases, and a database \
             refuses it. Make a token for the database instead:\n  turso db tokens create \
             <database>\n(add --read-only for a runner)"
        }
        SecretsError::TokenRejected => "the server refused the token",
        SecretsError::Unreachable => "the server does not answer",
        SecretsError::ReadOnly => "the token of this store may only read",
        SecretsError::Conflict { current } => {
            return format!(
                "someone else changed the secret meanwhile (it is at version {current}): \
                 nothing was written"
            )
        }
        SecretsError::Older { known, shown } => {
            return format!(
                "the store shows version {shown} of the secret, and version {known} was seen on \
                 this machine: the old value is not used. `azci secret set NAME` saves the \
                 current value again"
            )
        }
        SecretsError::Gone { known } => {
            return format!(
                "the store shows no such secret, and version {known} of it was seen on this \
                 machine. If somebody deleted it on another machine, `azci secret delete NAME` \
                 says so here; `azci secret set NAME` saves it again"
            )
        }
        SecretsError::OldLetters => {
            "this value was saved for the repository in capital letters, and no job gets it: \
             nothing was changed. With the same --repo, `azci secret set NAME` saves the value \
             that jobs get, and `azci secret delete NAME` deletes this one"
        }
        SecretsError::ActiveStore => {
            "that store is the active one: switch first, with `azci secret store use local`"
        }
        SecretsError::BuiltInStore => "the built-in local store stays as it is",
        SecretsError::BadName => {
            "not a usable name. A secret: letters, digits and _, not starting with a digit, \
             and not looking like a value. A repository, environment, runner or store: \
             letters, digits . _ -"
        }
        SecretsError::BadAddress => {
            "not a usable address: https:// or libsql:// (http:// only to this machine), \
             without a user or a query"
        }
        SecretsError::TooLarge { max } => return format!("a value has at most {max} bytes"),
        SecretsError::TooMany { max } => return format!("there is no room: at most {max}"),
        SecretsError::MissingKey(item) => {
            return format!(
                "{item} is not in this machine's keyring. A store filled on another machine \
                 needs that machine's key, and moving it is not built yet"
            )
        }
        SecretsError::Damaged => "a stored secret or the list of stores cannot be read",
        SecretsError::Other(why) => return why,
    };
    text.to_string()
}

/// A path with `~` for the home folder.
fn tilde(address: &str) -> String {
    match home().ok().and_then(|h| h.to_str().map(str::to_string)) {
        Some(home) => match address.strip_prefix(&home) {
            Some(rest) if rest.starts_with('/') => format!("~{rest}"),
            _ => address.to_string(),
        },
        None => address.to_string(),
    }
}

fn describe(store: &StoreEntry) -> String {
    let address = match store.kind {
        StoreKind::Azlin => format!("local file {}", tilde(&store.address)),
        StoreKind::Libsql => format!("libsql {}", store.address),
        StoreKind::Vault => format!("Vault {}", store.address),
    };
    format!("{} ({address})", store.name)
}

/// Says on stderr which store a command uses. Every secret command does.
fn announce(secrets: &Secrets, store: &str) -> Result<(), String> {
    let entry = secrets
        .stores()
        .into_iter()
        .find(|s| s.name == store)
        .ok_or_else(|| format!("there is no store {store:?}, see `azci secret store`"))?;
    let unset = if secrets.is_chosen() { "" } else { ", no store set" };
    eprintln!("secrets: store {}{unset}", describe(&entry));
    Ok(())
}

/// The active store, announced.
fn active(secrets: &Secrets) -> Result<String, String> {
    let store = secrets.active();
    announce(secrets, &store)?;
    Ok(store)
}

fn place(scope: &Scope) -> String {
    match scope {
        Scope::Org => "organization".to_string(),
        _ => format!("{} {}", scope.kind(), scope.target()),
    }
}

/// The text on stdin, without the newline that ends it.
fn read_input(what: &str) -> Result<Zeroizing<String>, String> {
    if io::stdin().is_terminal() {
        eprintln!("type {what}, then Enter and Ctrl-D");
    }
    let mut text = Zeroizing::new(String::new());
    // a little more than the largest value, so that too much is noticed
    io::stdin()
        .take(64 * 1024 + 3)
        .read_to_string(&mut text)
        .map_err(|e| format!("reading {what}: {e}"))?;
    let kept = text.strip_suffix('\n').unwrap_or(&text);
    let kept = kept.strip_suffix('\r').unwrap_or(kept);
    Ok(Zeroizing::new(kept.to_string()))
}

fn print_value(value: &str) -> Result<(), String> {
    writeln!(io::stdout(), "{value}").map_err(|e| e.to_string())
}

/// Whether a build with the system keyring may find none: a Linux without a desktop. Whether one runs there is known only when it is asked.
const MAY_LACK_A_KEYRING: bool = cfg!(target_os = "linux");

/// Takes a variable out of the environment of this process. Its bytes are written over too: what the system shows of a process to the other
/// programs of its user (`/proc/PID/environ`) is the memory that it was started with, and `remove_var` leaves that as it is.
fn take_out(name: &str) -> Option<String> {
    let value = std::env::var(name).ok();
    #[cfg(unix)]
    if let Ok(name) = std::ffi::CString::new(name) {
        // SAFETY: `getenv` gives null or a text inside of the environment of this process, which may be written and ends with a zero. Nothing else
        // reads or changes the environment at this moment: a command takes its secrets first, while there is one thread.
        unsafe {
            let at = libc::getenv(name.as_ptr());
            if !at.is_null() {
                std::ptr::write_bytes(at, 0, libc::strlen(at));
            }
        }
    }
    std::env::remove_var(name);
    value
}

/// The secrets that the caller put into the environment for this one run.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Given(Values);

impl std::fmt::Debug for Given {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

impl Given {
    /// Takes the secrets that this command names out of the environment of this process, where no keyring gives them: nothing that azci starts later,
    /// for this run or for another job, finds them in its own. The first thing of a command, while there is one thread.
    pub fn take(args: &[String]) -> Given {
        let may_give = |source: &Source| match source.giver(HERE) {
            Giver::Environment => true,
            Giver::Keyring => MAY_LACK_A_KEYRING,
            Giver::AzWorkspace => false,
        };
        if named_in(args).next().is_none() || !with_source(|source| Ok(may_give(source))).unwrap_or(false) {
            return Given::default();
        }
        Given::of(args, &mut take_out)
    }

    fn of(args: &[String], take: &mut dyn FnMut(&str) -> Option<String>) -> Given {
        let values = named_in(args).filter_map(|name| Some((name.clone(), Zeroizing::new(take(name).filter(|value| !value.is_empty())?)))).collect();
        Given(values)
    }
}

/// The names behind `--secret` in the words of a command: those of azci, not the ones of the command that a job runs.
fn named_in(args: &[String]) -> impl Iterator<Item = &String> {
    let own = args.iter().position(|word| word == "--").unwrap_or(args.len());
    args[..own].windows(2).filter(|pair| pair[0] == "--secret" && check_name(&pair[1]).is_ok()).map(|pair| &pair[1])
}

/// The line that gives a secret to one run. The value is typed: it is in no list of commands, and only this azci gets it.
fn line_for_one_run(name: &str) -> String {
    if cfg!(windows) {
        format!("set the variable {name} for one run, and name it: azci run --secret {name} -- 'COMMAND'")
    } else {
        format!("read -rs {name}; {name}=\"${name}\" azci run --secret {name} -- 'COMMAND'")
    }
}

/// What a run asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Wanted {
    /// `--secret NAME`, as often as needed.
    pub names: Vec<String>,
    /// `--repo R`
    pub repository: Option<String>,
    /// `--env E`
    pub environment: Option<String>,
    /// `--store NAME`: this run takes its secrets from there. The active store stays.
    pub store: Option<String>,
    /// The variables the run's tools read, each with its tool. The run gets those that the
    /// store of `--store` has. Without `--store` it gets none of them.
    pub read_by_tools: Vec<(String, String)>,
    /// What the environment had of `names`. It counts only where there is no keyring.
    pub given: Given,
    /// Whose yes the values need.
    pub needs: Needs,
    /// What the values are for. The person reads it before the yes.
    pub purpose: For,
}

/// What a run is, as a question to a person says it. Every program of this user can ask for a secret at the moment in which the person waits for the
/// question of another run: with the name of the secret alone the two look the same.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum For {
    /// Nobody said it, and the question says so.
    #[default]
    NotSaid,
    /// A command, in this folder.
    Command { line: String, folder: PathBuf },
    /// The workflow files of a repository, as they were asked for: `ci:push`, or their names.
    Workflow { what: String, repository: String },
}

impl std::fmt::Display for For {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            For::NotSaid => f.write_str("a run that does not say what it is"),
            // in quotes, with every sign that a terminal obeys or a dialog draws in its own way as its number
            For::Command { line, folder } => write!(f, "a command in {}: {}", written_out(&folder.display().to_string()), written_out(&format!("{line:?}"))),
            For::Workflow { what, repository } => write!(f, "{} of {}", written_out(what), written_out(repository)),
        }
    }
}

/// Whose yes comes before the secrets of a job are read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Needs {
    /// A person's, each time: somebody named the secret for a command, or for files that no approval covers.
    #[default]
    APerson,
    /// The owner approved the repository, and the files are those of a commit that gets its secrets. An agent that says what it is asks all the same.
    TheApproval,
    /// The service of the watcher reads its own token.
    Nobody,
}

/// Whether the command line of a run changes what its jobs do with a secret, or which one they get.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typed {
    /// The run is the workflow of the commit as it stands there.
    AsCommitted,
    /// `--secret`, `--store`, `--repo` or `--env`: another secret than the approved one. `--input`: the workflow can put it into its commands. `--manifest`:
    /// the programs of the jobs come from a list of the caller.
    More,
}

impl Typed {
    pub fn of(wanted: &Wanted, inputs: &[String], manifests: &[String]) -> Typed {
        let names_a_secret = !wanted.names.is_empty() || wanted.store.is_some() || wanted.repository.is_some() || wanted.environment.is_some();
        if names_a_secret || !inputs.is_empty() || !manifests.is_empty() { Typed::More } else { Typed::AsCommitted }
    }
}

impl Needs {
    /// For a run of workflow files. The approval speaks for the secrets that the approved azci.json names, in files that azci took out of their commit
    /// itself. Every program of this user can start such a run, and it gets nothing out of it that the workflow does not do anyway. What is typed beside it
    /// ([`Typed::More`]) nobody approved. And into the files of a folder another program can write while the run goes on: a script of a job there could send
    /// the secret away. Both need a person.
    pub fn of_a_run(stands: &Stands, files: &Files, typed: Typed) -> Needs {
        match files {
            Files::Of(_) if stands.gives_secrets() && typed == Typed::AsCommitted => Needs::TheApproval,
            Files::Of(_) | Files::InFolder(_) | Files::Other => Needs::APerson,
        }
    }
}

/// The repository whose secrets a run of `repository` (`github.com/alice/shop`) reads, as the stores name it. The short name `alice/shop` is the one on
/// GitHub. One on another server has its server in the name, `gitlab.com/alice/shop`: whoever calls his repository there like yours gets nothing of yours.
/// One that lies only on this computer has none, and so has one with a sign that no store takes.
pub fn scope_of_repository(repository: &str) -> Option<String> {
    let is_word = |word: &str| !word.is_empty() && !word.starts_with('-') && word.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    let (server, path) = repository.split_once('/').filter(|(server, path)| is_word(server) && path.split('/').all(is_word))?;
    match server {
        "github.com" => Some(path.to_string()),
        // no owner on GitHub has a dot in the name, so this is never the short name of another repository
        _ if server.contains('.') => Some(repository.to_string()),
        _ => None,
    }
}

impl Wanted {
    /// Takes `flag` and its value if it is one of these options.
    pub fn take<'a>(
        &mut self,
        flag: &str,
        values: &mut impl Iterator<Item = &'a String>,
    ) -> Result<bool, String> {
        if !["--secret", "--repo", "--env", "--store"].contains(&flag) {
            return Ok(false);
        }
        let value = values
            .next()
            .ok_or_else(|| format!("{flag} needs a value"))?
            .clone();
        match flag {
            "--secret" => self.names.push(value),
            "--repo" => self.repository = Some(value),
            "--env" => self.environment = Some(value),
            _ => self.store = Some(value),
        }
        Ok(true)
    }

    /// The secrets out of the environment: all that are named, or none.
    fn from_environment(&self) -> Result<Values, String> {
        if self.store.is_some() {
            return Err(words(SecretsError::NoKeyring));
        }
        if self.names.len() > SECRETS_PER_JOB {
            return Err(words(SecretsError::TooMany { max: SECRETS_PER_JOB }));
        }
        let mut values = Values::new();
        for name in &self.names {
            check_name(name).map_err(words)?;
            let value = self.given.0.get(name).ok_or_else(|| {
                format!("azci reaches no keyring on this computer, and was not given {name}\nNext: {}", line_for_one_run(name))
            })?;
            values.insert(name.clone(), value.clone());
        }
        if !values.is_empty() {
            eprintln!("secrets: this run gets {} from the environment", self.names.join(", "));
        }
        Ok(values)
    }
}

/// Who gives a run its secrets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Giver {
    Keyring,
    AzWorkspace,
    /// This computer keeps none: the caller has put them into the environment of the run.
    Environment,
}

/// Why the stores of this computer gave nothing.
#[derive(Debug)]
enum NotRead {
    NoKeyring,
    Said(String),
}

impl NotRead {
    fn text(self) -> String {
        match self {
            NotRead::NoKeyring => words(SecretsError::NoKeyring),
            NotRead::Said(why) => why,
        }
    }
}

impl From<SecretsError> for NotRead {
    fn from(error: SecretsError) -> NotRead {
        if matches!(error, SecretsError::NoKeyring) { NotRead::NoKeyring } else { NotRead::Said(words(error)) }
    }
}

impl From<String> for NotRead {
    fn from(why: String) -> NotRead {
        NotRead::Said(why)
    }
}

/// What this machine is called as the runner of a job. A member of the network never gets this name (`mesh/net/devices.rs`), and
/// [`Source::read`] refuses it to every other machine.
pub const HERE: &str = "local";

/// Where a run takes its secrets from: the node folder, whether this build has the system keyring, and the way to open it.
pub struct Source<'a> {
    pub root: &'a Path,
    pub has_keyring: bool,
    pub keyring: &'a dyn Fn() -> Box<dyn Keyring>,
    /// What the owner of the network made of a machine (`rights.rs`).
    pub rule: &'a dyn Fn(&str) -> Result<Standing, Refusal>,
    /// Asks the person at this computer.
    pub person: &'a dyn Fn(&crate::person::Question) -> crate::person::Answer,
    pub caller: &'a crate::agent::Caller,
}

/// What a run holds for its jobs on one machine.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Got {
    pub values: Values,
    /// The names, as the jobs read them, that the settings of the machine keep from it, each with the reason.
    pub denied: BTreeMap<String, Refusal>,
}

impl Source<'_> {
    /// Who gives out the secrets of a job on `runner`. A computer with a workspace has them from AzWorkspace: always when this build has no keyring, and
    /// for every other machine.
    fn giver(&self, runner: &str) -> Giver {
        match self.has_keyring {
            true if runner != HERE && crate::keeper::has_a_workspace(self.root) => Giver::AzWorkspace,
            true => Giver::Keyring,
            false if crate::keeper::gives_secrets(self.root) => Giver::AzWorkspace,
            false => Giver::Environment,
        }
    }

    /// The secrets of a job on `runner`. Every way to a job asks here, and nothing else of azci reads a value for one, so no way goes
    /// past the list and past the settings of the machine. A secret that the machine may not see is an error with its name, and the job
    /// gets none.
    fn read(&self, wanted: &Wanted, runner: &str) -> Result<Values, String> {
        let rule = (self.rule)(runner)?;
        wanted.names.iter().try_for_each(|name| rule.may_see(name))?;
        let mut values = match self.giver(runner) {
            Giver::AzWorkspace => crate::keeper::ask(self.root, wanted, runner)?,
            Giver::Environment => wanted.from_environment()?,
            Giver::Keyring => match from_stores(self.root, (self.keyring)(), wanted, runner) {
                Ok(values) => values,
                Err(NotRead::NoKeyring) if MAY_LACK_A_KEYRING => wanted.from_environment()?,
                Err(why) => return Err(why.text()),
            },
        };
        // what the tools read is named by nobody: the job goes without the ones that are kept from it
        values.retain(|name, _| rule.may_see(name).is_ok());
        Ok(values)
    }

    /// The secrets that the machine may have, and the names of the others. Those are not read.
    fn read_open(&self, wanted: &Wanted, runner: &str) -> Result<Got, String> {
        let denied: BTreeMap<String, Refusal> = (self.rule)(runner)?.denied(wanted.names.iter().map(String::as_str)).into_iter().collect();
        let open = Wanted { names: wanted.names.iter().filter(|name| !denied.contains_key(*name)).cloned().collect(), ..wanted.clone() };
        let values = if open.names.is_empty() && (open.store.is_none() || open.read_by_tools.is_empty()) { Values::new() } else { self.read(&open, runner)? };
        Ok(Got { values, denied })
    }

    /// [`Source::read`] after the check of who asks. AzWorkspace makes that check itself.
    fn read_checked(&self, wanted: &Wanted, runner: &str) -> Result<Values, String> {
        if self.giver(runner) != Giver::AzWorkspace {
            self.confirmed(wanted, &[], runner)?;
        }
        self.read(wanted, runner)
    }

    /// The secrets of a job on this machine.
    pub fn for_here(&self, wanted: &Wanted) -> Result<Values, String> {
        if names_none(wanted) {
            return Ok(Values::new());
        }
        self.read_checked(wanted, HERE)
    }

    /// The secrets of a job on another machine.
    pub fn for_machine(&self, wanted: &Wanted, machine: &str) -> Result<Values, String> {
        if names_none(wanted) {
            return Ok(Values::new());
        }
        not_here(machine)?;
        self.read_checked(wanted, machine)
    }

    /// [`Source::for_run_from`] without stores of an azci.json.
    #[cfg(test)]
    pub fn for_run(&self, wanted: &Wanted, machines: &[String]) -> Result<Vec<Result<Got, String>>, String> {
        self.confirmed(wanted, &[], HERE)?;
        self.for_run_confirmed(wanted, machines)
    }

    /// The secrets for the jobs of one run, for this machine first and then for each of `machines`. The values that azci reads itself
    /// are asked for once. A machine that gets none has the reason in its place.
    fn for_run_confirmed(&self, wanted: &Wanted, machines: &[String]) -> Result<Vec<Result<Got, String>>, String> {
        if names_none(wanted) {
            return Ok((0..=machines.len()).map(|_| Ok(Got::default())).collect());
        }
        let others = machines.iter().map(|machine| not_here(machine).and_then(|()| self.read_open(wanted, machine)));
        Ok(std::iter::once(self.read_open(wanted, HERE)).chain(others).collect())
    }

    /// The secrets for the jobs of one run, with those that azci.json takes out of stores that it names: the name in the job, the store, the name
    /// there. The settings of a machine have to allow both names. A name of the command line wins.
    pub fn for_run_from(&self, wanted: &Wanted, from: &[(String, String, String)], machines: &[String]) -> Result<Vec<Result<Got, String>>, String> {
        // one question for all of them
        let more: Vec<String> = from.iter().map(|(name, ..)| name.clone()).filter(|name| !wanted.names.contains(name)).collect();
        self.confirmed(wanted, &more, HERE)?;
        let mut all = self.for_run_confirmed(wanted, machines)?;
        let mut stores: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
        for (name, store, there) in from.iter().filter(|(name, ..)| !wanted.names.contains(name)) {
            stores.entry(store).or_default().push((name, there));
        }
        for (store, list) in stores {
            let mut names: Vec<String> = list.iter().map(|(_, there)| (*there).to_string()).collect();
            names.sort();
            names.dedup();
            let one = Wanted { names, store: Some(store.to_string()), read_by_tools: Vec::new(), ..wanted.clone() };
            let got = self.for_run_confirmed(&one, machines)?;
            for ((have, more), machine) in all.iter_mut().zip(got).zip(std::iter::once(HERE).chain(machines.iter().map(String::as_str))) {
                let rule = (self.rule)(machine);
                put_from(have, more, &list, &|name| match &rule {
                    Ok(rule) => rule.may_see(name),
                    Err(why) => Err(why.clone()),
                });
            }
        }
        Ok(all)
    }
}

impl Source<'_> {
    /// Whether the values may be read: somebody said yes, or nobody has to. `more`: the names that azci.json takes out of other stores.
    fn confirmed(&self, wanted: &Wanted, more: &[String], runner: &str) -> Result<(), String> {
        let needs = match self.giver(runner) {
            // it asks its person itself
            Giver::AzWorkspace => return Ok(()),
            Giver::Keyring => wanted.needs,
            // whoever started the run has the values in its own environment
            Giver::Environment => Needs::TheApproval,
        };
        let is_agent = self.caller.is_agent();
        match needs {
            Needs::Nobody => return Ok(()),
            Needs::TheApproval if !is_agent => return Ok(()),
            Needs::TheApproval | Needs::APerson => {}
        }
        person_is_here(is_agent, wanted, more, &mut |question| (self.person)(question))
    }
}

fn names_none(wanted: &Wanted) -> bool {
    wanted.names.is_empty() && wanted.store.is_none()
}

/// Another machine under the name of this one would get what this one gets.
fn not_here(machine: &str) -> Result<(), String> {
    if machine == HERE {
        return Err(format!("a machine called {HERE} is taken for this one: it gets no secret until it has another name"));
    }
    Ok(())
}

/// Calls `then` with the source of this process. A job's keyring never opens the gate and never shows a dialog.
fn with_source<T>(then: impl FnOnce(&Source) -> Result<T, String>) -> Result<T, String> {
    let root = root()?;
    let caller = crate::agent::strict_caller();
    then(&Source { root: &root, has_keyring: cfg!(any(feature = "gui", test)), keyring: &|| keychain::keyring(Dialogs::Never), rule: &crate::rights::of_machine, person: &crate::person::asks, caller: &caller })
}

/// The values of the secrets a job on this machine names, from the narrowest scope that has each. Never shows a dialog or a sheet. A
/// job that names none gets none.
pub fn for_here(wanted: &Wanted) -> Result<Values, String> {
    with_source(|source| source.for_here(wanted))
}

/// [`for_here`] for a job on another machine: a member of the network or an ssh node, by the name azci has for it.
pub fn for_machine(wanted: &Wanted, machine: &str) -> Result<Values, String> {
    with_source(|source| source.for_machine(wanted, machine))
}

/// [`Source::for_run_from`] for the jobs of a workflow run. What a machine may see is read once, when the run starts: a job that is tried
/// again, and one that moves because its machine went away, has the secrets of the machine it goes to, or does not go there.
pub fn for_run_from(wanted: &Wanted, from: &[(String, String, String)], machines: &[String]) -> Result<Vec<Result<Got, String>>, String> {
    with_source(|source| source.for_run_from(wanted, from, machines))
}

/// Puts the values of one store under the names that the job reads, those that `may_see` allows. A store that does not give them leaves the
/// machine without secrets.
fn put_from(have: &mut Result<Got, String>, more: Result<Got, String>, list: &[(&str, &str)], may_see: &dyn Fn(&str) -> Result<(), Refusal>) {
    match (&mut *have, more) {
        (Ok(have), Ok(more)) => {
            for (name, there) in list {
                if let Some(why) = may_see(name).err().or_else(|| more.denied.get(*there).cloned()) {
                    have.denied.insert((*name).to_string(), why);
                } else if let Some(value) = more.values.get(*there) {
                    have.values.entry((*name).to_string()).or_insert_with(|| value.clone());
                }
            }
        }
        (Ok(_), Err(why)) => *have = Err(why),
        (Err(_), _) => {}
    }
}

/// [`for_job_in`] for AzWorkspace, after its person showed himself there.
pub fn for_job_with(root: &Path, keyring: Box<dyn Keyring>, wanted: &Wanted, runner: &str) -> Result<Values, String> {
    for_job_in(root, keyring, wanted, runner)
}

/// The names that a run asks for, and where they are looked for: `GH_TOKEN, NPM_TOKEN (repository alice/shop)`.
pub(crate) fn asked_for(wanted: &Wanted, more: &[String]) -> String {
    let names: Vec<&str> = wanted.names.iter().chain(more).map(String::as_str).collect();
    let names = if names.is_empty() { "the secrets its tools read".to_string() } else { names.join(", ") };
    // a workflow says its repository itself
    let is_said = |name: &str| matches!(&wanted.purpose, For::Workflow { repository, .. } if scope_of_repository(repository).as_deref() == Some(name));
    let repository = wanted.repository.as_ref().filter(|name| !is_said(name));
    let places: Vec<String> = [("repository", repository), ("environment", wanted.environment.as_ref()), ("store", wanted.store.as_ref())]
        .into_iter()
        .filter_map(|(kind, name)| name.map(|name| format!("{kind} {name}")))
        .collect();
    written_out(&if places.is_empty() { names } else { format!("{names} ({})", places.join(", ")) })
}

/// The check before a job takes secrets from the keyring: a person confirms it, whoever started the run (`person.rs`).
fn person_is_here(agent: bool, wanted: &Wanted, more: &[String], ask: crate::person::Ask) -> Result<(), String> {
    use crate::person::{Answer, Question};
    if names_none(wanted) && more.is_empty() {
        return Ok(());
    }
    let asked = asked_for(wanted, more);
    let who = if agent { "An agent started this run. It" } else { "This run" };
    let by_agent = if agent { ". An agent started this run" } else { "" };
    match ask(&Question::new(format!("{who} asks for {asked}. It is {}.", wanted.purpose), &format!("give {asked} to {}{by_agent}", wanted.purpose)).or("name fewer secrets at once, or put a long command into a script")) {
        Answer::Yes => Ok(()),
        Answer::No => Err("secrets: the answer was not yes, the job gets none".to_string()),
        Answer::Nobody(why) => Err(format!("secrets: {why}: the job gets none until a person says yes")),
        Answer::TooLong(why) => Err(format!("secrets: {why}")),
    }
}

/// Asks on the terminal of the user (`/dev/tty`), which a pipe of the agent does not reach.
pub(crate) fn ask_on_the_terminal(question: &str) -> Option<bool> {
    typed_on_the_terminal(question).map(|answer| answer == "yes")
}

/// A small question that ends with `[y/N]`: `y` is a yes too.
pub(crate) fn ask_y_or_n(question: &str) -> Option<bool> {
    typed_on_the_terminal(question).map(|answer| matches!(answer.to_ascii_lowercase().as_str(), "y" | "yes"))
}

/// The files of the terminal: where a question goes, and where the answer comes from. A pipe in front of azci is neither.
#[cfg(unix)]
static TERMINAL: (&str, &str) = ("/dev/tty", "/dev/tty");
#[cfg(not(unix))]
static TERMINAL: (&str, &str) = ("CONOUT$", "CONIN$");

/// Writes a question to the terminal of the user, when the run has one. The answer comes from a dialog, which shows all of the question too.
pub(crate) fn show_on_the_terminal(text: &str) {
    let written = fs::OpenOptions::new().write(true).open(TERMINAL.0).and_then(|mut out| {
        writeln!(out, "{}", crate::terminal::plain(text))?;
        out.flush()
    });
    let _not_shown = written; // drop: a run without a terminal has the pages of the dialog
}

fn typed_on_the_terminal(question: &str) -> Option<String> {
    let open = |name: &str| fs::OpenOptions::new().read(true).write(true).open(name).ok();
    let (mut out, tty) = (open(TERMINAL.0)?, open(TERMINAL.1)?);
    // what was typed or pasted before the question was there is no answer to it
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // SAFETY: the descriptor belongs to `tty`, which lives longer than the call
        if unsafe { libc::tcflush(tty.as_raw_fd(), libc::TCIFLUSH) } != 0 {
            return None;
        }
    }
    write!(out, "{} ", crate::terminal::plain(question)).ok()?;
    out.flush().ok()?;
    let mut line = String::new();
    BufReader::new(tty).read_line(&mut line).ok()?;
    Some(line.trim().to_string())
}

/// The secrets of a job on `runner`, from the stores in `root` with the keyring that is given.
pub fn for_job_in(
    root: &Path,
    keyring: Box<dyn Keyring>,
    wanted: &Wanted,
    runner: &str,
) -> Result<Values, String> {
    from_stores(root, keyring, wanted, runner).map_err(NotRead::text)
}

fn from_stores(root: &Path, keyring: Box<dyn Keyring>, wanted: &Wanted, runner: &str) -> Result<Values, NotRead> {
    if wanted.names.is_empty() && wanted.store.is_none() {
        return Ok(Values::new());
    }
    // checked before anything is printed: a value typed as a name is not echoed
    for name in &wanted.names {
        check_name(name).map_err(words)?;
    }
    if wanted.names.len() > SECRETS_PER_JOB {
        return Err(NotRead::from(SecretsError::TooMany { max: SECRETS_PER_JOB }));
    }
    let secrets = open_in(root, keyring)?;
    // asked first: a computer that never kept a secret has no store either, and "there is no such secret" would hide why
    if MAY_LACK_A_KEYRING && matches!(secrets.keyring_status(), Err(SecretsError::NoKeyring)) {
        return Err(NotRead::NoKeyring);
    }
    let store = wanted.store.clone().unwrap_or_else(|| secrets.active());
    announce(&secrets, &store)?;
    let job = JobScope {
        runner: runner.to_string(),
        environment: wanted.environment.clone(),
        repository: wanted.repository.clone(),
    };
    let mut values = Values::new();
    for name in &wanted.names {
        let one = secrets
            .for_job(&store, std::slice::from_ref(name), &job)
            .map_err(|e| match e {
                SecretsError::NotFound => NotRead::Said(format!("there is no secret {name} for this job")),
                e => NotRead::from(e),
            })?;
        values.extend(one);
    }
    // what the tools read: only from a store attached with --store, and only what it has
    let mut read_by = BTreeMap::new();
    let attached = wanted.store.is_some();
    for (name, tool) in wanted.read_by_tools.iter().filter(|_| attached) {
        // a name the library would not store is in no store
        if values.contains_key(name) || check_name(name).is_err() {
            continue;
        }
        if values.len() >= SECRETS_PER_JOB {
            eprintln!("secrets: a run gets at most {SECRETS_PER_JOB}, {name} is left out");
            continue;
        }
        match secrets.for_job(&store, std::slice::from_ref(name), &job) {
            Ok(one) => {
                values.extend(one);
                read_by.insert(name, tool);
            }
            Err(SecretsError::NotFound) => {}
            Err(e) => return Err(e.into()),
        }
    }
    if values.is_empty() {
        eprintln!("secrets: this run gets none (name them with --secret)");
    } else {
        let names: Vec<String> = values
            .keys()
            .map(|name| match read_by.get(name) {
                Some(tool) => format!("{name} (read by {tool})"),
                None => name.clone(),
            })
            .collect();
        eprintln!("secrets: this run gets {}", names.join(", "));
    }
    Ok(values)
}

/// `NAME\0value\0...`: how a job's secrets go to its supervisor, and to a node.
pub fn pack(values: &Values) -> Vec<u8> {
    let mut packed = Vec::new();
    for (name, value) in values {
        for part in [name.as_str(), value.as_str()] {
            packed.extend_from_slice(part.as_bytes());
            packed.push(0);
        }
    }
    packed
}

pub fn unpack(packed: &[u8]) -> Result<Values, String> {
    let damaged = || "the job's secrets did not arrive whole".to_string();
    let text = std::str::from_utf8(packed).map_err(|_| damaged())?;
    let mut values = Values::new();
    let mut parts = text.split_terminator('\0');
    while let Some(name) = parts.next() {
        check_name(name).map_err(|_| damaged())?;
        let value = parts.next().ok_or_else(damaged)?;
        values.insert(name.to_string(), Zeroizing::new(value.to_string()));
    }
    if !packed.is_empty() && !packed.ends_with(&[0]) {
        return Err(damaged());
    }
    Ok(values)
}

/// What the job reads from stdin ([`READ_FROM_STDIN`]).
pub fn exports(values: &Values) -> Zeroizing<String> {
    Zeroizing::new(
        values
            .iter()
            .map(|(name, value)| format!("{name}={}\n", quote(value)))
            .collect(),
    )
}

/// The beginning of the names of the values that are blanked in the log of a job and never reach its guest.
static BLANK_ONLY: &str = "AZCI_BLANK_ONLY_";

/// Adds a value that the log of the job must not show and that the job does not get.
pub fn add_blank(values: &mut Values, text: &str) {
    values.insert(format!("{BLANK_ONLY}{}", values.len()), Zeroizing::new(text.to_string()));
}

/// The beginning of the names of the values that the log of a job is searched for in base64 and in hex, with the name of the secret behind it.
static SEARCH_ONLY: &str = "AZCI_SEARCH_ONLY_";

/// Has the log of the job searched for a secret that is written in another way.
pub fn add_search(values: &mut Values, name: &str, value: &str) {
    values.insert(format!("{SEARCH_ONLY}{name}"), Zeroizing::new(value.to_string()));
}

/// The secrets of [`add_search`] with the other ways to write each.
pub fn searched(values: &Values) -> Vec<(String, String)> {
    let named = values.iter().filter_map(|(name, value)| Some((name.strip_prefix(SEARCH_ONLY)?, value)));
    named.flat_map(|(name, value)| crate::door_secrets::other_forms(value).into_iter().map(move |form| (form, name.to_string()))).collect()
}

/// The values that go into the guest.
pub fn for_the_guest(values: Values) -> Values {
    values.into_iter().filter(|(name, _)| !name.starts_with(BLANK_ONLY) && !name.starts_with(SEARCH_ONLY)).collect()
}

/// The texts to blank out of a log: every line of every value, the longest first. Lines
/// under 3 bytes are left alone.
pub fn hidden(values: &Values) -> Vec<String> {
    let mut hidden: Vec<String> = values
        .values()
        .flat_map(|v| v.lines())
        .filter(|l| l.len() >= 3)
        .map(str::to_string)
        .collect();
    hidden.sort_by_key(|h| std::cmp::Reverse(h.len()));
    hidden
}

pub fn mask(text: &[u8], hidden: &[String]) -> Vec<u8> {
    mask_front(text, hidden, text.len()).0
}

/// Blanks the front of `text` and tells how far it got. A secret that starts before `upto` is blanked whole, also when it ends
/// behind `upto`; the bytes from the returned position on wait for the next piece of the line.
pub(crate) fn mask_front(text: &[u8], hidden: &[String], upto: usize) -> (Vec<u8>, usize) {
    let mut out = Vec::with_capacity(upto);
    let mut at = 0;
    // most bytes of a log begin no secret
    let mut begins = [false; 256];
    hidden.iter().filter_map(|h| h.as_bytes().first()).for_each(|byte| begins[usize::from(*byte)] = true);
    while at < upto {
        let found = if begins[usize::from(text[at])] { hidden.iter().find(|h| text[at..].starts_with(h.as_bytes())) } else { None };
        match found {
            Some(found) => {
                out.extend_from_slice(b"***");
                at += found.len();
            }
            None => {
                out.push(text[at]);
                at += 1;
            }
        }
    }
    (out, at)
}

/// The texts that the relays of one job blank. A step of a workflow adds to them with a line `::add-mask::VALUE`: the line itself and everything
/// after it is blanked, and the value goes into a file beside the folder of the job, for the steps after it.
pub struct Blanks {
    texts: RwLock<Vec<String>>,
    /// Goes up when a text is added.
    version: AtomicUsize,
    file: Option<PathBuf>,
    /// Texts that a secret becomes in base64 or in hex, each with the name of the secret, and the file that names those which came.
    other: Vec<(String, String)>,
    found: Option<PathBuf>,
}

/// The file with the names of the secrets that a step wrote into its log in base64 or in hex.
pub static FOUND_FILE: &str = "found-secrets";

/// The file with the values that a step asked to blank, one JSON text in each line. It is read once and removed.
pub static BLANKED_FILE: &str = "blanked";
static ADD_MASK: &[u8] = b"::add-mask::";
/// More values than this one step does not add.
const MOST_ADDED: usize = 4_000;

impl Blanks {
    /// With a `file` the lines of the job are read for the command.
    pub fn new(texts: Vec<String>, file: Option<PathBuf>) -> Arc<Blanks> {
        Arc::new(Blanks { texts: RwLock::new(texts), version: AtomicUsize::new(0), file, other: Vec::new(), found: None })
    }

    /// [`Blanks::new`] that also blanks the `other` ways to write a secret, and notes in `found` whose came.
    pub fn searching(mut texts: Vec<String>, file: Option<PathBuf>, other: Vec<(String, String)>, found: PathBuf) -> Arc<Blanks> {
        texts.extend(other.iter().map(|(form, _)| form.clone()));
        texts.sort_by_key(|text| std::cmp::Reverse(text.len()));
        Arc::new(Blanks { texts: RwLock::new(texts), version: AtomicUsize::new(0), file, other, found: Some(found) })
    }

    /// Looks for the other ways to write a secret in a piece of the log.
    fn search(&self, line: &[u8]) {
        let Some(found) = self.found.as_ref().filter(|_| !self.other.is_empty()) else { return };
        let mut begins = [false; 256];
        self.other.iter().filter_map(|(form, _)| form.as_bytes().first()).for_each(|byte| begins[usize::from(*byte)] = true);
        let hit = (0..line.len()).filter(|at| begins[usize::from(line[*at])]).find_map(|at| self.other.iter().find(|(form, _)| line[at..].starts_with(form.as_bytes())));
        if let Some((_, name)) = hit {
            if let Ok(mut file) = crate::private::append(found) {
                let _ = file.write_all(format!("{name}\n").as_bytes());
            }
        }
    }

    fn texts(&self) -> Vec<String> {
        self.texts.read().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Whether the line is the command.
    fn look(&self, line: &[u8]) -> bool {
        let Some(file) = &self.file else { return false };
        let Some(value) = line.trim_ascii_start().strip_prefix(ADD_MASK) else { return false };
        let value = crate::action_files::unescaped(String::from_utf8_lossy(value).trim_end_matches(['\r', '\n']));
        let mut texts = self.texts.write().unwrap_or_else(PoisonError::into_inner);
        if value.trim().is_empty() || texts.len() >= MOST_ADDED {
            return true;
        }
        texts.extend(value.lines().filter(|line| line.len() >= 3).map(str::to_string));
        texts.sort_by_key(|text| std::cmp::Reverse(text.len()));
        self.version.fetch_add(1, Ordering::Release);
        if let Ok(mut file) = crate::private::append(file) {
            let _ = file.write_all(format!("{}\n", serde_json::Value::String(value)).as_bytes());
        }
        true
    }
}

/// The values that the step in this folder asked to blank. The file goes.
pub fn take_blanked(folder: &Path) -> Vec<String> {
    let file = folder.join(BLANKED_FILE);
    let text = crate::fsio::read_text_capped(&file, 64 << 20).unwrap_or_default();
    let _ = fs::remove_file(&file);
    text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect()
}

/// The names of the secrets that the step in this folder wrote in another way, each once.
pub fn take_found(folder: &Path) -> BTreeSet<String> {
    let text = crate::fsio::read_text_capped(&folder.join(FOUND_FILE), 1 << 20).unwrap_or_default();
    text.lines().map(str::to_string).collect()
}

/// How the copy of an output ended. What was not read can hold the line of a host panic, and what was not written is missing in the log: a step
/// whose copy is not whole has no result.
#[must_use]
#[derive(Debug)]
pub enum Copied {
    Whole,
    /// Reading stopped before the end.
    Unread(std::io::Error),
    /// All of it was read, and not all of it is in the log.
    Unwritten(std::io::Error),
    /// The thread that copied it ended without a word.
    Ended,
}

impl Copied {
    /// What the thread of a copy came to.
    pub fn of(thread: thread::JoinHandle<Copied>) -> Copied {
        thread.join().unwrap_or(Copied::Ended)
    }

    /// What is missing, `None` for a whole copy.
    pub fn trouble(&self) -> Option<String> {
        match self {
            Copied::Whole => None,
            Copied::Unread(why) => Some(format!("the output of the step was not read to its end ({why}), so the step has no result")),
            Copied::Unwritten(why) => Some(format!("the output of the step is not whole in the log ({why}), so the step has no result")),
            Copied::Ended => Some("the output of the step was not read to its end, so the step has no result".to_string()),
        }
    }
}

/// Copies a job's output into its log, line by line, with the secrets blanked. With `cap`, no more than that many bytes are
/// written: the line `trace_cut` ends what was written, and the rest is read and thrown away so that the program never waits.
/// With `watch`, every line is looked at for the host panic of the engine before it is masked, also past the cap.
pub fn relay(
    from: impl Read + Send + 'static,
    mut log: fs::File,
    blanks: Arc<Blanks>,
    cap: Option<(u64, &'static str)>,
    watch: Option<crate::host_panic::Watch>,
) -> thread::JoinHandle<Copied> {
    thread::spawn(move || {
        let mut end = Copied::Whole;
        let (mut hidden, mut version) = (blanks.texts(), 0);
        let mut from = BufReader::new(from);
        let mut line = Vec::new();
        let (mut written, mut cut) = (0u64, false);
        // A line that runs on is read in pieces of 1 MiB. The last bytes of a piece (one less than the longest secret) stay in
        // `line` and are masked together with the next piece, so that a secret across the cut is blanked whole.
        let longest = |hidden: &[String]| hidden.iter().map(String::len).max().unwrap_or(1).saturating_sub(1);
        let mut held = longest(&hidden);
        // whether `line` begins at the start of a line of the stream
        let mut fresh = true;
        loop {
            let got = match (&mut from).take(1 << 20).read_until(b'\n', &mut line) {
                Ok(got) => got,
                Err(why) => {
                    end = Copied::Unread(why);
                    0
                }
            };
            let whole = got == 0 || line.ends_with(b"\n");
            if let (Some(watch), true) = (&watch, fresh) {
                watch.look(&line);
            }
            if fresh && whole && blanks.look(&line) {
                line = b"::add-mask::***\n".to_vec();
            }
            // the other output of the job may have added one
            let now = blanks.version.load(Ordering::Acquire);
            if now != version {
                version = now;
                hidden = blanks.texts();
                held = longest(&hidden);
            }
            fresh = whole;
            if cut {
                line.clear();
            } else {
                let upto = if whole { line.len() } else { line.len().saturating_sub(held) };
                blanks.search(&line);
                let (masked, done) = mask_front(&line, &hidden, upto);
                line.drain(..done);
                let put = match cap {
                    Some((most, trace_cut)) if written + masked.len() as u64 > most => {
                        cut = true;
                        log.write_all(trace_cut.as_bytes())
                    }
                    Some(_) | None => {
                        written += masked.len() as u64;
                        log.write_all(&masked)
                    }
                };
                // the rest is read all the same: the program must not wait, and the line of a host panic may still come
                if let (Err(why), Copied::Whole) = (put, &end) {
                    end = Copied::Unwritten(why);
                }
            }
            if got == 0 {
                return end;
            }
        }
    })
}

/// `--repo R`, `--env E`, `--runner R`, or nothing for the organization.
fn scope_of(args: &[&str]) -> Result<Option<Scope>, String> {
    match args {
        [] => Ok(None),
        ["--repo", repository] => Ok(Some(Scope::Repo(repository.to_string()))),
        ["--env", environment] => Ok(Some(Scope::Env(environment.to_string()))),
        ["--runner", runner] => Ok(Some(Scope::Runner(runner.to_string()))),
        _ => Err(say_usage()),
    }
}

/// The name and the scope of a command about one secret.
fn one_secret<'a>(name: &'a str, rest: &[&str]) -> Result<(&'a str, Scope), String> {
    check_name(name).map_err(words)?;
    Ok((name, scope_of(rest)?.unwrap_or(Scope::Org)))
}

/// The answer to `azci secret set` where nothing can be kept: said before a value is typed.
fn keeps_nothing(giver: Giver, name: &str) -> String {
    let none = "azci reaches no keyring on this computer, so it keeps no secret";
    // the service that watches a repository reads these itself: the line for a run would give them to a job
    let is_own = [crate::ci_watch::STATUS_TOKEN, crate::ci_hook_in::SECRET].contains(&name);
    match giver {
        Giver::AzWorkspace if is_own => format!("{none}: save {name} in AzWorkspace (Runners, Stores), and the service gets it from there"),
        Giver::AzWorkspace => format!("{none}: save {name} in AzWorkspace (Runners, Stores), and azci run --secret {name} gets it from there"),
        Giver::Keyring | Giver::Environment if is_own && cfg!(target_os = "linux") => {
            format!("{none}. The service reads {name} from the credentials of its systemd unit: LoadCredentialEncrypted={name}:FILE, with a FILE that systemd-creds encrypt made")
        }
        Giver::Keyring | Giver::Environment if is_own => format!("{none}: the service gets {name} only from AzWorkspace here"),
        Giver::Keyring | Giver::Environment => format!("{none}. For one run, type:\n  {}", line_for_one_run(name)),
    }
}

fn set(name: &str, rest: &[&str]) -> Result<(), String> {
    let (name, scope) = one_secret(name, rest)?;
    let secrets = open(Dialogs::Allowed)?;
    if matches!(secrets.keyring_status(), Err(SecretsError::NoKeyring)) {
        return Err(keeps_nothing(with_source(|source| Ok(source.giver(HERE)))?, name));
    }
    // said before anything is written
    let store = active(&secrets)?;
    let value = read_input(&format!("the value of {name}"))?;
    let version = secrets.put(&store, &scope, name, &value).map_err(words)?;
    crate::say(&format!("{name} version {version} ({})", place(&scope)));
    Ok(())
}

fn get(name: &str, rest: &[&str]) -> Result<(), String> {
    let (name, scope) = one_secret(name, rest)?;
    let secrets = open(Dialogs::Allowed)?;
    let store = active(&secrets)?;
    let (_, value) = secrets.get(&store, &scope, name).map_err(words)?;
    seen_by_a_person(&format!("show the secret {name}"))?;
    print_value(&value)
}

fn list(rest: &[&str]) -> Result<(), String> {
    let only = scope_of(rest)?;
    let secrets = open(Dialogs::Allowed)?;
    let store = active(&secrets)?;
    let all = secrets.list(&store).map_err(words)?;
    let shown: Vec<_> = all
        .iter()
        .filter(|s| only.as_ref().is_none_or(|o| s.scope == *o))
        .collect();
    if shown.is_empty() {
        crate::say("no secrets here");
        return Ok(());
    }
    crate::say("name                      scope   target                version");
    for secret in shown {
        let target = match secret.scope.target() {
            "" => "-",
            target => target,
        };
        crate::say(&format!(
            "{:<24}  {:<6}  {target:<20}  {:>7}",
            secret.name,
            secret.scope.kind(),
            secret.version
        ));
    }
    Ok(())
}

fn rotate(name: &str, rest: &[&str]) -> Result<(), String> {
    let (name, scope) = one_secret(name, rest)?;
    let secrets = open(Dialogs::Allowed)?;
    let store = active(&secrets)?;
    let version = secrets.rotate(&store, &scope, name).map_err(words)?;
    crate::say(&format!(
        "{name} has a new random value, version {version} ({})",
        place(&scope)
    ));
    Ok(())
}

fn exchange(name: &str, rest: &[&str]) -> Result<(), String> {
    let (name, scope) = one_secret(name, rest)?;
    let secrets = open(Dialogs::Allowed)?;
    let store = active(&secrets)?;
    let new = read_input(&format!("the new value of {name}"))?;
    // the version read here is the one that gets replaced: if it changes while the user is
    // asked, nothing is written
    let (version, old) = secrets.get(&store, &scope, name).map_err(words)?;
    seen_by_a_person(&format!("replace the secret {name} and show its old value"))?;
    let new_version = secrets.edit(&store, &scope, name, version, &new).map_err(words)?;
    eprintln!("{name} version {new_version} ({}); the old value follows", place(&scope));
    print_value(&old)
}

/// Before a value goes onto the screen.
fn seen_by_a_person(reason: &str) -> Result<(), String> {
    use crate::person::{asks, Answer, Question};
    match asks(&Question::new(format!("AzCI is asked to {reason}."), reason)) {
        Answer::Yes => Ok(()),
        Answer::No => Err("not confirmed".to_string()),
        Answer::Nobody(why) | Answer::TooLong(why) => Err(why),
    }
}

/// The answer to a deletion in letters under which there is no value while there is one in small letters: another entry than the one that was named is not
/// deleted. `None`: the entry that was named is the one that is meant, whether it has a value or not.
fn other_letters(name: &str, typed: &Scope, there: &azlin_secrets::Versions) -> Option<String> {
    let known = &there.scope;
    (known != typed && !there.all.is_empty()).then(|| {
        format!("nothing was deleted: {name} is not there for the {}. The value that a job gets is saved in small letters. To delete that one:\n  azci secret delete {name} --{} {}", place(typed), known.kind(), known.target())
    })
}

fn delete(name: &str, rest: &[&str]) -> Result<(), String> {
    let yes = rest.contains(&"--yes");
    let rest: Vec<&str> = rest.iter().copied().filter(|a| *a != "--yes").collect();
    let (name, scope) = one_secret(name, &rest)?;
    let secrets = open(Dialogs::Allowed)?;
    let store = active(&secrets)?;
    let there = secrets.versions(&store, &scope, name).map_err(words)?;
    if let Some(why) = other_letters(name, &scope, &there) {
        return Err(why);
    }
    // none: it was deleted on another machine, and this one can have it in its memory
    let versions = there.all.len();
    if !yes {
        if !io::stdin().is_terminal() {
            return Err("nothing was deleted: confirm in a terminal, or add --yes".to_string());
        }
        eprint!(
            "delete {name} ({}) with all its {versions} version(s)? [y/N] ",
            place(&scope)
        );
        let mut answer = String::new();
        io::stdin().read_line(&mut answer).map_err(|e| e.to_string())?;
        if !["y", "yes"].contains(&answer.trim().to_ascii_lowercase().as_str()) {
            return Err("nothing was deleted".to_string());
        }
    }
    crate::say(&match secrets.delete_secret(&store, &scope, name).map_err(words)? {
        0 => format!("{name} was gone from the store already ({}). A job that names it gets the value of a wider scope, or none", place(&scope)),
        removed => format!("{name} deleted, {removed} version(s) ({})", place(&scope)),
    });
    Ok(())
}

fn show_stores() -> Result<(), String> {
    let secrets = open(Dialogs::Allowed)?;
    let active = active(&secrets)?;
    for store in secrets.stores() {
        crate::say(&format!(
            "{} {:<12}  {:<6}  {}",
            if store.name == active { "*" } else { " " },
            store.name,
            store.kind.name(),
            tilde(&store.address)
        ));
    }
    Ok(())
}

fn use_store(name: &str) -> Result<(), String> {
    let mut secrets = open(Dialogs::Allowed)?;
    secrets.switch(name).map_err(words)?;
    announce(&secrets, name)
}

fn delete_store(name: &str) -> Result<(), String> {
    let mut secrets = open(Dialogs::Allowed)?;
    active(&secrets)?;
    secrets.delete_store(name).map_err(words)?;
    crate::say(&format!(
        "forgot the store {name} and removed its token from the keyring. The secrets in it \
         are still there."
    ));
    Ok(())
}

/// The note that a token on the command line gets: the process list shows it and the shell history keeps it.
pub fn literal_token_note(command: &str) -> String {
    format!("AzCI: the token of {command} is on the command line, where the process list shows it and the shell history keeps it; `-` in its place reads it from standard input")
}

fn token_from(argument: &str) -> Result<Zeroizing<String>, String> {
    if argument == "-" {
        let text = read_input("the token")?;
        Ok(Zeroizing::new(text.trim().to_string()))
    } else {
        eprintln!("{}", literal_token_note("azci secret set --store"));
        Ok(Zeroizing::new(argument.to_string()))
    }
}

/// `set --store ...`
fn connect(args: &[&str]) -> Result<(), String> {
    let mut name = None;
    let mut words_left = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if *arg == "--name" {
            name = Some(*args.next().ok_or_else(say_usage)?);
        } else {
            words_left.push(*arg);
        }
    }
    let mut secrets = open(Dialogs::Allowed)?;
    let (name, access) = match words_left.as_slice() {
        [kind, address, token] if *kind == "libsql" || *kind == "vault" => {
            let kind = StoreKind::parse(kind).ok_or_else(say_usage)?;
            let name = name.unwrap_or(kind.name());
            let token = token_from(token)?;
            let access = secrets
                .reconnect(name, kind, address, Some(token))
                .map_err(words)?;
            (name, access)
        }
        ["azlin"] if name.is_none() => (LOCAL_STORE, Access::ReadWrite),
        ["azlin", rest @ ..] if rest.len() <= 2 => {
            let name = name.unwrap_or("azlin");
            let key_id = rest.first().copied().unwrap_or(DEFAULT_KEY_ID);
            let file = match rest.get(1) {
                Some(file) => std::path::absolute(file).map_err(|e| e.to_string())?,
                None => root()?.join("secrets.sqlite.db"),
            };
            let access = secrets.connect_local(name, &file, key_id).map_err(words)?;
            (name, access)
        }
        _ => return Err(say_usage()),
    };
    secrets.switch(name).map_err(words)?;
    announce(&secrets, name)?;
    crate::say(&format!(
        "{name} is the active store{}",
        match access {
            Access::ReadOnly => "; its token may only read",
            Access::ReadWrite => "; read and write",
        }
    ));
    Ok(())
}

/// `azci secret ...`
pub fn command(args: &[String]) -> Result<(), String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["set", "--store", rest @ ..] => connect(rest),
        ["set", name, rest @ ..] => set(name, rest),
        ["get", name, rest @ ..] => get(name, rest),
        ["ls", rest @ ..] => list(rest),
        ["rotate", name, rest @ ..] => rotate(name, rest),
        ["exchange", name, rest @ ..] => exchange(name, rest),
        ["delete", name, rest @ ..] => delete(name, rest),
        ["store"] => show_stores(),
        ["store", "use", name] => use_store(name),
        ["store", "delete", name] => delete_store(name),
        _ => Err(say_usage()),
    }
}

#[cfg(test)]
#[path = "secrets_test.rs"]
mod tests;
