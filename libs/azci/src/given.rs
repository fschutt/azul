//! The variables of the programs that azci starts, one by one by their names.
//!
//! The environment of azci is the one of the person who started it, with every token in it. So no program gets it. What a program gets stands in a list
//! here, and the value of a name that is not in one stays with azci. A name that begins like one of GitHub is nothing by that: `GITHUB_PAT` is a key.
//!
//! - [`to_a_step`]: a step of a native job, the code of a repository.
//! - [`to_azci`]: azci itself, which works for a job in a process of its own. It gets the settings of azci and what the network and the system need.
//! - [`to_a_program`]: another program of ours beside a job.

use std::{ffi::OsStr, path::Path};

use azlin_walls::{
    variables::{looks, Looks, NotSet},
    Variables,
};

/// Reads one variable of this process.
pub type Get<'a> = &'a dyn Fn(&str) -> Option<String>;

/// The variable of this machine that lists more names (separated by commas) that reach the steps. Never one that looks like a secret: a secret goes to a
/// step through the workflow.
pub static KEEP_VARIABLE: &str = "AZCI_STEP_KEEP";
/// The variable that names the wrapper of rustc. The compile cache of azci is such a wrapper (`RUSTC_WRAPPER=azci`), so the steps of a job that builds
/// with the cache need it.
pub static WRAPPER_VARIABLE: &str = "RUSTC_WRAPPER";

/// Marks an azci that another one started for its work. It delivers no hook of an earlier job: the programs of the person that a hook starts need the
/// person's own environment, and this one has a part of it.
pub static HELPER: &str = "AZCI_HELPER";

/// What every program needs to find itself on a machine.
static OF_THE_SYSTEM: &[&str] = &[
    "PATH", "HOME", "USER", "LOGNAME", "SHELL", "LANG", "LANGUAGE", "TERM", "TZ", "TMPDIR", "TEMP", "TMP", "SSL_CERT_FILE", "SSL_CERT_DIR",
    // the languages of a C library, one by one
    "LC_ALL", "LC_COLLATE", "LC_CTYPE", "LC_MESSAGES", "LC_MONETARY", "LC_NUMERIC", "LC_TIME", "LC_ADDRESS", "LC_IDENTIFICATION", "LC_MEASUREMENT", "LC_NAME", "LC_PAPER", "LC_TELEPHONE",
    "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_RUNTIME_DIR", "XDG_STATE_HOME",
];
/// What a program of Windows does not start without.
static OF_WINDOWS: &[&str] = &[
    "SYSTEMROOT", "SYSTEMDRIVE", "WINDIR", "COMSPEC", "PATHEXT", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "PROGRAMDATA", "PROGRAMFILES", "PROGRAMFILES(X86)", "USERNAME", "USERDOMAIN",
    "COMPUTERNAME", "HOMEDRIVE", "HOMEPATH", "NUMBER_OF_PROCESSORS", "PROCESSOR_ARCHITECTURE",
];
/// How a build finds its tools.
static OF_A_BUILD: &[&str] = &["CI", "PWD", "CARGO_HOME", "RUSTUP_HOME", "RUSTUP_TOOLCHAIN", "SDKROOT", "DEVELOPER_DIR"];
/// What a runner sets for a step, besides what azci can fill in itself ([`crate::github::KNOWN`], [`crate::github::KNOWN_VARIABLES`]). None of them is
/// a secret, and those of a runner that are (`ACTIONS_RUNTIME_TOKEN`, `ACTIONS_ID_TOKEN_REQUEST_TOKEN`) are not here.
static OF_GITHUB: &[&str] = &[
    "GITHUB_ACTOR", "GITHUB_ACTOR_ID", "GITHUB_REF_PROTECTED", "GITHUB_REPOSITORY_ID", "GITHUB_REPOSITORY_OWNER_ID", "GITHUB_RETENTION_DAYS", "GITHUB_RUN_NUMBER", "GITHUB_TRIGGERING_ACTOR",
    "GITHUB_WORKFLOW_REF", "GITHUB_WORKFLOW_SHA", "RUNNER_DEBUG",
];
/// What the compile cache reads in a step, where it runs as the wrapper of rustc, and what a step of a step has to know of the run it is in. The key that
/// signs entries is not here (`AZCI_CACHE_SIGN_KEY`, `AZCI_CACHE_SIGN_HOME`): a step asks the signer at its socket.
static OF_AZCI_IN_A_STEP: &[&str] = &[
    "AZCI_BUST_CACHE", "AZCI_CACHE_DIR", "AZCI_CACHE_HELPER", "AZCI_CACHE_HELPER_IDLE_S", "AZCI_CACHE_HELPER_SOCKET", "AZCI_CACHE_LOG", "AZCI_CACHE_MAX_MB", "AZCI_CACHE_MIN_COMPILE_MS",
    "AZCI_CACHE_PEERS", "AZCI_CACHE_POOL_LIST", "AZCI_CACHE_PRIMARY", "AZCI_CACHE_REMOTE", "AZCI_CACHE_SCOPE", "AZCI_CACHE_SIGNER_SOCKET", "AZCI_CACHE_STRICT", "AZCI_CACHE_TESTS",
    "AZCI_CACHE_TIMEOUT_S", "AZCI_CACHE_VERIFY", "AZCI_CI_CODE_FILE", "AZCI_CI_DEPTH", "AZCI_CI_FAMILY", "AZCI_HOME", "AZCI_MEASURE_LABEL", "AZCI_NODE_HOME", "AZCI_ORIGINAL_UMASK",
    "AZCI_PENDING_RUN", "AZCI_POOL_QUORUM", "AZCI_RUSTC_CACHE", "AZCI_RUSTC_FLAGS", "AZCI_RUSTC_MEASURE", "AZCI_RUSTC_STDERR_DIR", "AZCI_RUSTC_THROUGH", "AZCI_STEP_PROTECTED",
    "AZCI_STEP_RUNNING", "AZCI_TIME_PROGRAM", "AZCI_WASMER",
];
/// The other settings of azci: for azci itself and never for a step. The two last ones open the store of tools of the person.
static OF_AZCI: &[&str] = &[
    "AZCI_AGENT", "AZCI_APT_CACHE", "AZCI_APT_LIMIT", "AZCI_AZDRIVE", "AZCI_AZPROXY", "AZCI_BASE_REGISTRY", "AZCI_BOX_MEMORY", "AZCI_CACHE_SIGN_HOME", "AZCI_CACHE_SIGN_KEY", "AZCI_CI_FACTS",
    "AZCI_CI_INPUTS_FILE", "AZCI_CI_SENDER", "AZCI_CLAUDE", "AZCI_DISK_MAX_MB", "AZCI_ENGINE", "AZCI_EVENT_FILE", "AZCI_JOBSERVER", "AZCI_JOB_MEMORY", "AZCI_LAN", "AZCI_MESH_HOME", "AZCI_METRICS",
    "AZCI_NATIVE_LIMITS", "AZCI_NATIVE_MOST", "AZCI_NATIVE_NICE", "AZCI_NATIVE_WITHOUT", "AZCI_PLACE", "AZCI_READY_MS", "AZCI_RUN", "AZCI_SECRET_VARS", "AZCI_SERVICE", "AZCI_SQLITE",
    "AZCI_STEP_KEEP", "AZCI_STEP_LOG", "AZCI_TOOLS", "AZCI_TRACE_MOST_BYTES", "AZLIN_CI_RUNS", "WASMER_CACHE_DIR", "WASMER_DIR", "AZCI_TURSO_URL", "AZCI_TURSO_TOKEN",
];
/// How a program reaches the network and the other programs of the person's session. An address of a proxy can have a login in it: for programs of ours.
static OF_THE_SESSION: &[&str] = &[
    "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY", "http_proxy", "https_proxy", "all_proxy", "no_proxy", "SSH_AUTH_SOCK", "SSH_CONNECTION", "DBUS_SESSION_BUS_ADDRESS", "DISPLAY",
    "WAYLAND_DISPLAY",
];

fn of_github() -> impl Iterator<Item = String> {
    let known = crate::github::KNOWN.iter().map(|field| format!("GITHUB_{}", field.to_ascii_uppercase()));
    known.chain(crate::github::KNOWN_VARIABLES.iter().chain(OF_GITHUB).map(|name| (*name).to_string()))
}

fn listed(lists: &[&[&str]]) -> Vec<String> {
    lists.iter().copied().flatten().map(|name| (*name).to_string()).collect()
}

fn names_of_a_step() -> Vec<String> {
    listed(&[OF_THE_SYSTEM, OF_WINDOWS, OF_A_BUILD, OF_AZCI_IN_A_STEP]).into_iter().chain(of_github()).collect()
}

/// The names that this machine adds for its steps, and those among them that look like a secret, which reach none.
pub fn kept(list: &str) -> (Vec<String>, Vec<String>) {
    let mut names: Vec<String> = Vec::new();
    for name in list.split(',').map(str::trim).filter(|name| !name.is_empty()) {
        if !names.iter().any(|there| there == name) {
            names.push(name.to_string());
        }
    }
    names.into_iter().partition(|name| looks(name) == Looks::Plain)
}

/// Sets a variable that azci made itself.
pub fn put(variables: &mut Variables, name: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Result<(), String> {
    let name = name.as_ref();
    variables.set(name, value).map_err(|why| format!("the variable {}: {}", name.to_string_lossy(), said(why)))
}

fn said(why: NotSet) -> &'static str {
    match why {
        NotSet::BadName => "no system has a variable with such a name",
        NotSet::BadValue => "its value has a zero byte",
        NotSet::OthersCouldRead => "it is a secret, and other programs of this user could read it",
    }
}

/// Sets those of `names` that this process has.
fn those(names: impl IntoIterator<Item = String>, get: Get<'_>) -> Variables {
    let mut variables = Variables::none();
    for name in names {
        if let Some(value) = get(&name) {
            // drop: a value that came out of an environment has no zero byte, and the names are ours or, from the list of the person, name nothing then
            let _ = variables.set(name, value);
        }
    }
    variables
}

/// The variables of a native step, and the names out of `here` (those of this process) that it does not get. `own` is the program that runs.
pub fn to_a_step(get: Get<'_>, here: &[String], own: Option<&Path>) -> (Variables, Vec<String>) {
    let (more, _) = kept(&get(KEEP_VARIABLE).unwrap_or_default());
    // an address can have a login in it, whatever the name of its variable
    let mut variables = those(names_of_a_step(), &|name| get(name).filter(|value| !crate::own_sources::names_a_login(value)));
    for (name, value) in those(more, get).iter() {
        // drop: it was in the other one already
        let _ = variables.set(name, value);
    }
    if let Some(wrapper) = get(WRAPPER_VARIABLE).filter(|wrapper| names_this_program(wrapper, own)) {
        // drop: as in `those`
        let _ = variables.set(WRAPPER_VARIABLE, wrapper);
    }
    let mut left: Vec<String> = here.iter().filter(|name| variables.get(name).is_none()).cloned().collect();
    left.sort();
    (variables, left)
}

/// Whether the value of RUSTC_WRAPPER leads to the program that runs this job, `own`: that program is the compile cache of azci, a program that this
/// machine already runs.
fn names_this_program(value: &str, own: Option<&Path>) -> bool {
    let Some(own) = own else { return false };
    match (std::fs::canonicalize(value), std::fs::canonicalize(own)) {
        (Ok(given), Ok(mine)) => given == mine,
        _ => false,
    }
}

/// [`to_a_step`] out of this process.
pub fn to_a_step_here() -> (Variables, Vec<String>) {
    to_a_step(&here, &crate::environment::variable_names(), std::env::current_exe().ok().as_deref())
}

fn here(name: &str) -> Option<String> {
    std::env::var_os(name).map(|value| value.to_string_lossy().into_owned())
}

/// The line that tells which variables are left out of the steps, at most eight names, and which of the list of this machine look like a secret.
pub fn left_out_text(left: &[String], list: &str) -> String {
    let shown = left.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
    let more = if left.len() > 8 { format!(" and {} more", left.len() - 8) } else { String::new() };
    let secret = match kept(list).1 {
        names if names.is_empty() => String::new(),
        names => format!(". {KEEP_VARIABLE} names {}, which looks like a secret and reaches no step: set it in env: from the secrets of the workflow", names.join(", ")),
    };
    format!("AzCI: the steps of this job get the variables of a fixed list (PATH, HOME, those of GitHub and a few more); left out: {shown}{more}. A step reads one of them when the workflow sets it in env:, or when {KEEP_VARIABLE} names it on this machine{secret}")
}

/// The variables of azci itself in a process of its own: its settings, and what this machine hands to the steps, which it has to know to hand it on.
pub fn to_azci(get: Get<'_>) -> Variables {
    let (more, _) = kept(&get(KEEP_VARIABLE).unwrap_or_default());
    let names = names_of_a_step().into_iter().chain(listed(&[OF_AZCI, OF_THE_SESSION])).chain([WRAPPER_VARIABLE.to_string()]).chain(more);
    let mut variables = those(names, get);
    // drop: both are words that every system can hold
    let _ = variables.set(HELPER, "1");
    variables
}

/// [`to_azci`] out of this process.
pub fn to_azci_here() -> Variables {
    to_azci(&here)
}

/// The variables of another program of ours beside a job: the system and the network, and nothing of azci or of the job.
pub fn to_a_program(get: Get<'_>) -> Variables {
    those(listed(&[OF_THE_SYSTEM, OF_WINDOWS, OF_THE_SESSION]), get)
}

/// [`to_a_program`] out of this process.
pub fn to_a_program_here() -> Variables {
    to_a_program(&here)
}

#[cfg(test)]
#[path = "given_test.rs"]
mod tests;
