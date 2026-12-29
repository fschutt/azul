//! The names of the variables that a step of a native job gets from the environment of azci.
//!
//! The environment of azci is the one of the person who started it, with every key in it. A name passes only when it stands here in full. How it
//! begins says nothing: `GITHUB_SHA` is a commit and `GITHUB_PAT` is a key.

/// What every program needs to find itself on a machine.
static OF_THE_SYSTEM: &[&str] = &[
    "PATH", "HOME", "USER", "LOGNAME", "SHELL", "LANG", "LANGUAGE", "TERM", "TZ", "TMPDIR", "TEMP", "TMP", "PWD", "SSL_CERT_FILE", "SSL_CERT_DIR",
    "LC_ALL", "LC_COLLATE", "LC_CTYPE", "LC_MESSAGES", "LC_MONETARY", "LC_NUMERIC", "LC_TIME", "LC_ADDRESS", "LC_IDENTIFICATION", "LC_MEASUREMENT", "LC_NAME", "LC_PAPER", "LC_TELEPHONE",
    "XDG_CACHE_HOME", "XDG_CONFIG_DIRS", "XDG_CONFIG_HOME", "XDG_DATA_DIRS", "XDG_DATA_HOME", "XDG_RUNTIME_DIR", "XDG_STATE_HOME",
];
/// How a build finds its tools.
static OF_A_BUILD: &[&str] = &["CI", "CARGO_HOME", "RUSTUP_HOME", "RUSTUP_TOOLCHAIN", "SDKROOT", "DEVELOPER_DIR"];
/// What a runner of GitHub sets for a step, besides the names that azci fills in itself ([`crate::github::KNOWN`],
/// [`crate::github::KNOWN_VARIABLES`]). The runner finds the programs that a step left running by `RUNNER_TRACKING_ID`.
static OF_A_RUNNER: &[&str] = &[
    "GITHUB_ACTOR", "GITHUB_ACTOR_ID", "GITHUB_REF_PROTECTED", "GITHUB_REPOSITORY_ID", "GITHUB_REPOSITORY_OWNER_ID", "GITHUB_RETENTION_DAYS", "GITHUB_RUN_NUMBER", "GITHUB_TRIGGERING_ACTOR",
    "GITHUB_WORKFLOW_REF", "GITHUB_WORKFLOW_SHA", "RUNNER_DEBUG", "RUNNER_TRACKING_ID",
];
/// The run that a step belongs to. An azci that the step starts reads them, for example who sent the job (`AZCI_CI_SENDER`).
static OF_THE_RUN: &[&str] = &[
    "AZCI_CI_ACTION", "AZCI_CI_CODE_FILE", "AZCI_CI_DEPTH", "AZCI_CI_FACTS", "AZCI_CI_FAMILY", "AZCI_CI_INPUTS_FILE", "AZCI_CI_SENDER", "AZCI_EMULATED", "AZCI_EVENT_FILE", "AZCI_JOBSERVER",
    "AZCI_ORIGINAL_UMASK", "AZCI_PENDING_RUN", "AZCI_PLACE", "AZCI_READY_MS", "AZCI_RUN", "AZCI_STEP_LOG", "AZCI_STEP_PROTECTED", "AZCI_STEP_RUNNING",
];
/// The settings of azci that hold for a step too: the compile cache runs there as the wrapper of rustc. The names that lead to a key of this machine
/// (`AZCI_CACHE_SIGN_KEY`, `AZCI_CACHE_SIGN_HOME`, `AZCI_MESH_HOME`) and to the tools of the person (`AZCI_TURSO_URL`) are for azci alone.
static OF_AZCI: &[&str] = &[
    "AZCI_AGENT", "AZCI_APT_CACHE", "AZCI_APT_LIMIT", "AZCI_BASE_REGISTRY", "AZCI_BOX_MEMORY", "AZCI_BUST_CACHE", "AZCI_CACHE_DIR", "AZCI_CACHE_HELPER", "AZCI_CACHE_HELPER_IDLE_S",
    "AZCI_CACHE_HELPER_SOCKET", "AZCI_CACHE_LOG", "AZCI_CACHE_MAX_MB", "AZCI_CACHE_MIN_COMPILE_MS", "AZCI_CACHE_PEERS", "AZCI_CACHE_POOL_LIST", "AZCI_CACHE_PRIMARY", "AZCI_CACHE_REMOTE",
    "AZCI_CACHE_SCOPE", "AZCI_CACHE_SIGNER_SOCKET", "AZCI_CACHE_STRICT", "AZCI_CACHE_TESTS", "AZCI_CACHE_TIMEOUT_S", "AZCI_CACHE_VERIFY", "AZCI_DISK_MAX_MB", "AZCI_ENGINE", "AZCI_HOME",
    "AZCI_JOB_MEMORY", "AZCI_MASTER_URL", "AZCI_MEASURE_LABEL", "AZCI_MEMORY", "AZCI_METRICS", "AZCI_NATIVE_LIMITS", "AZCI_NATIVE_MOST", "AZCI_NATIVE_NICE", "AZCI_NATIVE_WITHOUT", "AZCI_NODE_HOME",
    "AZCI_POOL_QUORUM", "AZCI_RUSTC_CACHE", "AZCI_RUSTC_FLAGS", "AZCI_RUSTC_MEASURE", "AZCI_RUSTC_STDERR_DIR", "AZCI_RUSTC_THROUGH", "AZCI_SQLITE", "AZCI_STEP_KEEP", "AZCI_TIME_PROGRAM", "AZCI_TOOLS",
    "AZCI_TRACE_MOST_BYTES", "AZCI_WASMER",
];

/// Whether a step gets the variable `name` when azci has it. Large and small letters are the same: Windows writes `Path`.
pub fn has(name: &str) -> bool {
    let lists: [&[&str]; 6] = [OF_THE_SYSTEM, OF_A_BUILD, OF_A_RUNNER, OF_THE_RUN, OF_AZCI, &crate::github::KNOWN_VARIABLES];
    lists.iter().copied().flatten().any(|listed| listed.eq_ignore_ascii_case(name)) || crate::github::KNOWN.iter().any(|field| name.eq_ignore_ascii_case(&format!("GITHUB_{field}")))
}

#[cfg(test)]
#[path = "step_names_test.rs"]
mod tests;
