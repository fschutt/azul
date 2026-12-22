//! Which deployment a run acts on (ARCH27 RF7, class K10). An environment has a name (`--env`,
//! ctl.toml's `env` and `[envs.<name>]`, the prefix of its keychain entries) and a kind: the local
//! stack, a trial, or live. Every decision that differs between the kinds asks [`Env`], never the
//! name: a compare written at each site let dev and test behaviour reach live (`env_tests.rs`
//! keeps the string compares out of the code).
//!
//! The variables a run takes from its shell for a stand-in (CI, the tests, the local stack) are
//! one table here, [`VARS`] (what each variable is, and which a live run refuses: [`live_refused`]): a live
//! run that finds one set refuses before it does anything ([`live_refusal`]), and [`var`] never
//! hands one to live.

use std::fmt;

/// The kind of environment a run acts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Env {
    /// The local stack (`azctl dev up`): its own sqld, token server and load balancer.
    Dev,
    /// A trial deployment, and every environment the configuration adds by another name.
    Trial,
    /// Production.
    Live,
}

/// The local stack's name.
pub const DEV: &str = "dev";
/// The trial's name, the default environment (§7.13).
pub const TRIAL: &str = "trial";
/// Production's name.
pub const LIVE: &str = "live";

impl Env {
    /// The kind of the environment named `name`: `dev` is the local stack, `live` is live, every
    /// other name (`trial`, an environment ctl.toml adds) is a trial. Names reach here through
    /// [`Env::parse`] at the run's start, so a name that only looks like live never gets this far.
    #[must_use]
    pub fn of(name: &str) -> Env {
        match name {
            DEV => Env::Dev,
            LIVE => Env::Live,
            _ => Env::Trial,
        }
    }

    /// `name` checked once, where a run takes it: letters, digits, `-` and `_`, at most 32, no
    /// other spelling of a built-in name (`Live`, `LIVE`), and no other name that says production
    /// (`prod`, `live-eu`): any of them would act as a trial with live's intent.
    pub fn parse(name: &str) -> Result<Env, String> {
        let ok = !name.is_empty()
            && name.len() <= 32
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !ok {
            return Err(format!(
                "environment {name:?}: letters, digits, - and _ only, at most 32"
            ));
        }
        for builtin in [DEV, TRIAL, LIVE] {
            if name != builtin && name.eq_ignore_ascii_case(builtin) {
                return Err(format!("environment {name:?}: write it {builtin}"));
            }
        }
        // an environment ctl.toml adds acts as a trial: a name that says production would get
        // none of live's guards (the confirm, the audit row, the refused stand-ins)
        let says_production = name
            .to_ascii_lowercase()
            .split(['-', '_'])
            .map(|t| t.trim_end_matches(|c: char| c.is_ascii_digit()).to_string())
            .any(|t| t == LIVE || t.starts_with("prod"));
        if name != LIVE && says_production {
            return Err(format!(
                "environment {name:?}: production is the environment named live (only it gets \
                 live's guards); name another environment otherwise"
            ));
        }
        Ok(Env::of(name))
    }

    /// The built-in name of this kind (a trial's own name may differ).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Env::Dev => DEV,
            Env::Trial => TRIAL,
            Env::Live => LIVE,
        }
    }

    #[must_use]
    pub fn is_dev(self) -> bool {
        self == Env::Dev
    }

    #[must_use]
    pub fn is_live(self) -> bool {
        self == Env::Live
    }

    #[must_use]
    pub fn is_trial(self) -> bool {
        self == Env::Trial
    }

    /// The build the nodes of this environment run: the local stack runs dev builds, every other
    /// environment release builds. What a release build refuses of a setting (an empty
    /// `admin_from`, one that covers half the internet) is refused when it is made, not when
    /// the node reads it (REVIEW28 B2-4; delta NODE-DATA 19).
    #[must_use]
    pub fn build(self) -> azlin_proto::netops::Build {
        azlin_proto::netops::Build::of(self.is_dev())
    }

    /// `list` as the `admin_from` of this environment's nodes, read by the one rule
    /// ([`azlin_proto::netops::AdminFrom::parse`]) for the build they run ([`Env::build`]).
    ///
    /// # Errors
    /// What the rule refuses for that build, in its words.
    pub fn admin_from(
        self,
        list: &[String],
    ) -> Result<azlin_proto::netops::AdminFrom, azlin_proto::netops::Refusal> {
        azlin_proto::netops::AdminFrom::parse(list, self.build())
    }
}

impl fmt::Display for Env {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// What a variable is (ARCH28 RF26 step 6, AR4-3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// Tunes something; it points the run at nothing else.
    Config,
    /// Names where the operator's own configuration or secrets live (`AZLIN_CONFIG_DIR`,
    /// `AZLIN_SECRETS_REPO`). Live takes it, because every isolated run of the tests sets it - and
    /// a leftover one does NOT fail closed: `secrets::repo` opens any directory as it is, so an
    /// old clone of the real repo works as live's (X-DELTA-OPS-CMD-26). The one thing that names
    /// where live's configuration is, is what an operator sets on purpose.
    Location,
    /// Points the run at another thing than the configuration names: a database, a provider, a
    /// domain, a folder of configuration or secrets. A trial takes it; live refuses it.
    Redirect,
    /// Carries a secret: never shown, never in a document.
    Secret,
    /// Only the tests, the harness and the local stack set it.
    TestOnly,
}

impl Class {
    /// What it is called in a message.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Class::Config => "setting",
            Class::Location => "location",
            Class::Redirect => "redirect",
            Class::Secret => "secret",
            Class::TestOnly => "test setting",
        }
    }
}

/// One variable azctl reads or hands to the programs it starts.
#[derive(Debug, Clone, Copy)]
pub struct EnvVar {
    pub name: &'static str,
    pub class: Class,
    /// A live run that finds it set refuses before it does anything ([`live_refusal`]), and
    /// [`var`] never hands it to live. Every [`Class::Redirect`] is.
    pub refused_in_live: bool,
    pub why: &'static str,
}

const fn config(name: &'static str, why: &'static str) -> EnvVar {
    EnvVar {
        name,
        class: Class::Config,
        refused_in_live: false,
        why,
    }
}

const fn location(name: &'static str, why: &'static str) -> EnvVar {
    EnvVar {
        name,
        class: Class::Location,
        refused_in_live: false,
        why,
    }
}

const fn secret(name: &'static str, why: &'static str) -> EnvVar {
    EnvVar {
        name,
        class: Class::Secret,
        refused_in_live: false,
        why,
    }
}

const fn test_only(name: &'static str, why: &'static str) -> EnvVar {
    EnvVar {
        name,
        class: Class::TestOnly,
        refused_in_live: false,
        why,
    }
}

/// A variable a live run refuses: a stand-in or another target (`redirect`), or another sort that
/// live must not take from the shell.
const fn refused(name: &'static str, class: Class, why: &'static str) -> EnvVar {
    EnvVar {
        name,
        class,
        refused_in_live: true,
        why,
    }
}

/// Every `AZLIN_*`, `AZCTL_*` and `AZ_*` variable the code of azctl names, with what it is. A
/// variable the code names that is not here fails `every_env_literal_is_registered`, so none
/// re-points a live run unclassified (REVIEW28 X-AR4-23: `AZLIN_CONFIG_DIR` and the others were
/// on no list). The ones live refuses are the 13 names the old hand-kept list held: another
/// control database or Turso Platform API (ENTERPRISE27 n10), a provider stand-in or fixtures
/// (K10-2), another public domain (K10-3), the adoption of unsigned rows (K10-6), alert channels
/// and the off-site target over the secrets repo's. Every environment but live takes them (CI,
/// the tests, the local stack); live connects only to what its configuration, keychain and
/// secrets repo name.
///
/// Not refused on purpose: `AZLIN_CONFIG_DIR` and `AZLIN_SECRETS_REPO` ([`Class::Location`]: every
/// isolated run of the tests sets them; a leftover one is not closed by anything), and what azctl
/// SETS for the apps it starts - `AZLIN_CONFIG`, `AZLIN_TOKEN_URL`, `AZLIN_S3_URL`, `AZLIN_DATA`,
/// `AZLIN_PROFILE` (REVIEW28 X-AR4-23 named them; no run of a command reads them, except that
/// `AZLIN_CONFIG` is read by `dev use-local` and `dev use-default`, which switch the apps' config
/// file) - and `AZLIN_SQLD` and `AZLIN_DEV_STATE`, which only locate programs and folders of the
/// local stack. Every `AZLIN_SECRET_*` variable is refused in live ([`FAMILY_SECRET_PREFIX`]
/// names the family), whatever the secret's own name (X-DELTA-OPS-CMD-26).
pub const VARS: &[EnvVar] = &[
    // ---- a live run refuses these ----
    refused(
        "AZLIN_TURSO_URL",
        Class::Redirect,
        "another control database",
    ),
    refused(
        "AZLIN_TURSO_TOKEN",
        Class::Secret,
        "the token of that database",
    ),
    refused(
        "AZLIN_TURSO_PLATFORM_API",
        Class::Redirect,
        "another Turso Platform API (a stand-in)",
    ),
    refused(
        "AZLIN_PROVIDER_API",
        Class::Redirect,
        "a stand-in for every provider's API",
    ),
    refused(
        "AZLIN_PROVIDER_FIXTURES",
        Class::Redirect,
        "recorded answers instead of the providers",
    ),
    refused(
        "AZLIN_DOMAIN",
        Class::Redirect,
        "another public domain for the nodes' names",
    ),
    refused(
        "AZLIN_ADOPT_ROWS",
        Class::Config,
        "adopts rows that carry no signature (K10-6)",
    ),
    refused(
        "AZLIN_DISCORD_WEBHOOK",
        Class::Redirect,
        "another alert channel",
    ),
    refused(
        "AZLIN_ALERT_WEBHOOK",
        Class::Redirect,
        "another alert channel",
    ),
    refused(
        "AZLIN_HEALTHCHECKS_PING",
        Class::Redirect,
        "another dead-man's switch",
    ),
    refused(
        "AZLIN_ALERT_SECOND",
        Class::Redirect,
        "another second channel for pages",
    ),
    refused(
        "AZLIN_OFFSITE_USER",
        Class::Redirect,
        "another off-site target's user",
    ),
    refused(
        "AZLIN_OFFSITE_PASSWORD",
        Class::Secret,
        "another off-site target's password",
    ),
    // ---- where the operator's configuration and secrets live ----
    location(
        "AZLIN_CONFIG_DIR",
        "the folder of ctl.toml and the nodes' node.toml copies",
    ),
    location(
        "AZLIN_SECRETS_REPO",
        "a secrets repository (a local path) in place of the configured one",
    ),
    // ---- secrets ----
    secret("AZCTL_ELSTER_PIN", "the PIN of the ELSTER certificate"),
    secret("AZLIN_CACHE_ACCESS_KEY", "the build cache's access key"),
    secret("AZLIN_CACHE_SECRET_KEY", "the build cache's secret key"),
    secret(
        "AZLIN_IPMI_PASSWORD",
        "a new server's IPMI password (handed by the window, never an argument)",
    ),
    secret(
        "AZLIN_KEYCHAIN_PASSPHRASE",
        "the passphrase of the file key store",
    ),
    secret(
        "AZLIN_SETUP_SECRET",
        "the secret a window hands a run (a token, a value)",
    ),
    // ---- configuration ----
    config("AZLIN_AZINIT", "the node program for process mode"),
    config(
        "AZLIN_BUILD",
        "the setting a deployed Worker names its build in",
    ),
    config("AZLIN_BUILD_CACHE", "the folder of the build cache"),
    config(
        "AZLIN_BUILD_IN_CONTAINER",
        "the build runs on the host, not in the container",
    ),
    config("AZLIN_CACHE_ENDPOINT", "the build cache's object store"),
    config(
        "AZLIN_CONFIG",
        "the apps' shared config: what azctl hands the apps it starts",
    ),
    config(
        "AZLIN_CONTROL_URL",
        "the control URL an image build bakes in",
    ),
    config("AZLIN_DATA", "the data folder azctl hands AzDrive"),
    config("AZLIN_DEV_DB", "the local control database's engine"),
    config(
        "AZLIN_DEV_DB_MEMORY",
        "the local control database in memory",
    ),
    config(
        "AZLIN_DEV_PORT_BASE",
        "the first port of the local environment",
    ),
    config("AZLIN_DEV_STATE", "the local environment's state folder"),
    config("AZLIN_IMAGE_VERSION", "the version an image build writes"),
    config(
        "AZLIN_KEYCHAIN",
        "which key store a run reads its secrets from",
    ),
    config(
        "AZLIN_OFFLINE",
        "azctl hands the build the order not to fetch",
    ),
    config("AZLIN_OPERATOR", "the operator's name in audit rows"),
    config("AZLIN_PAY_SANDBOX_PORT", "the payment sandbox's port"),
    config("AZLIN_PROFILE", "the profile azctl hands AzDrive"),
    config(
        "AZLIN_APPROVERS_ANCHOR",
        "the approver list an image build starts from",
    ),
    config(
        "AZLIN_RELEASE_PUBKEY",
        "a release public key an image build adds",
    ),
    config(
        "AZLIN_S3_URL",
        "the endpoint azctl hands the apps it starts",
    ),
    config("AZLIN_SQLD", "the sqld program of the local stack"),
    config(
        "AZLIN_TOKEN_URL",
        "the token server azctl hands the apps it starts",
    ),
    config("AZLIN_VM_CPUS", "the local VMs' processors"),
    config("AZLIN_VM_MEMORY_MB", "the local VMs' memory"),
    config("AZ_KEYRING", "the key store azctl hands AzDrive"),
    config("AZ_KEYRING_FILE", "the file of that key store"),
    // ---- tests, the harness and the local stack ----
    test_only(
        "AZLIN_CHAOS_RUN_OPEN",
        "the open chaos scenarios to run anyway",
    ),
    test_only("AZLIN_CHAOS_WRITE_MBPS", "the chaos load's write rate"),
    test_only(
        "AZLIN_DEV_ADMIN_TOKEN_LIFETIME_SECS",
        "the dev nodes' admin token lifetime",
    ),
    test_only("AZLIN_DEV_DAV", "the off-site stand-in's address"),
    test_only(
        "AZLIN_DEV_DAV_ADMIN",
        "the off-site stand-in's admin address",
    ),
    test_only(
        "AZLIN_DEV_GENERATION_OVERLAP_SECS",
        "the master-rotation overlap of the dev nodes",
    ),
    test_only("AZLIN_DEV_IROH_RELAY", "the local relay's address"),
    test_only(
        "AZLIN_DEV_META_SSD",
        "a directory as each dev node's metadata SSD",
    ),
    test_only(
        "AZLIN_DISK_TOTAL",
        "a process-mode disk's size, handed to the node",
    ),
    test_only("AZLIN_IROH_ADDR", "a dev node's iroh address, handed to it"),
    test_only("AZLIN_IROH_NODE", "a dev node's iroh id, handed to it"),
    test_only(
        "AZLIN_KEEP_LOGS",
        "where a wipe keeps the environment's logs",
    ),
    test_only("AZLIN_LOCAL_STATE", "the contract test's state folder"),
    test_only("AZLIN_PAY_SANDBOX", "the payment sandbox's address"),
    test_only("AZLIN_TEST_HOOKS", "the hooks a dev node runs with"),
    test_only("AZLIN_VM_DRILLS", "the VM drills' hot-plugged disks"),
    test_only(
        "AZ_E2E_ALLOW_HTTP",
        "AzDrive's plain-HTTP allowance in the end-to-end suites",
    ),
];

/// Variables named by a prefix: `AZLIN_SECRET_<ENV>_<FILE>_<KEY>` stands in for a secret of the
/// secrets repo; in a live run every one is refused ([`FAMILY_SECRET_PREFIX`]).
pub const FAMILIES: &[EnvVar] = &[EnvVar {
    name: "AZLIN_SECRET_",
    class: Class::Secret,
    refused_in_live: false,
    why: "a secret of the secrets repo (its environment's, as the next letters say)",
}];

/// The variables a live run refuses, by name (the families aside, [`FAMILY_SECRET_PREFIX`]).
pub fn live_refused() -> impl Iterator<Item = &'static str> {
    VARS.iter().filter(|v| v.refused_in_live).map(|v| v.name)
}

/// The registry's row of `name`: its own, else the family whose prefix it carries.
#[must_use]
pub fn describe(name: &str) -> Option<&'static EnvVar> {
    VARS.iter()
        .find(|v| v.name == name)
        .or_else(|| FAMILIES.iter().find(|f| name.starts_with(f.name)))
}

/// The prefix of every variable that stands in for a secret of the keychain or the secrets repo
/// (`AZLIN_SECRET_<ENV>_<NAME>`): live reads its own store, its signing keys behind the unlock
/// prompt, so a live run takes none of them. The keychain's per-name guard knows only a name whose
/// first segment is `live` (K10-4); a name with no environment in front (`secrets/age-identity`,
/// `pair/..`, `ci/github-token`, `build/..`) has none to match, so the run refuses the whole
/// family (X-DELTA-OPS-CMD-26).
pub const FAMILY_SECRET_PREFIX: &str = "AZLIN_SECRET_";

/// The [`live_refused`] variables and the `AZLIN_SECRET_*` ones set in this run.
#[must_use]
pub fn live_refused_set() -> Vec<String> {
    let mut set: Vec<String> = live_refused()
        .filter(|v| crate::ctx::var(v).is_ok_and(|x| !x.trim().is_empty()))
        .map(String::from)
        .collect();
    let mut secrets: Vec<String> = crate::ctx::vars()
        .into_iter()
        .chain(std::env::vars_os())
        .filter_map(|(k, _)| k.into_string().ok())
        .filter(|k| k.starts_with(FAMILY_SECRET_PREFIX))
        .collect();
    secrets.sort();
    secrets.dedup();
    set.extend(secrets);
    set
}

/// Why a run of `env` refuses: live and one of the [`live_refused`] variables (or an
/// `AZLIN_SECRET_*` one) set. Said, not passed over in silence: whoever set it meant
/// something else to happen.
#[must_use]
pub fn live_refusal(env: Env) -> Option<String> {
    if !env.is_live() {
        return None;
    }
    let set = live_refused_set();
    if set.is_empty() {
        return None;
    }
    // each with what it is, so the person sees why it is not taken
    let named: Vec<String> = set
        .iter()
        .map(|n| match describe(n) {
            Some(v) => format!("{n} ({}: {})", v.class.word(), v.why),
            None => n.clone(),
        })
        .collect();
    Some(format!(
        "{} set: live takes no stand-in from the shell; it connects only to what its \
         configuration, keychain and secrets repo name. Unset it for live; `azctl init live` \
         and `azctl config set` change what live uses",
        named.join(", ")
    ))
}

/// The variable `name` for a run of `env`: none in live when it is one of [`live_refused`] (a run
/// that started past [`live_refusal`] has none set; this keeps a later reader from taking one).
#[must_use]
pub fn var(env: Env, name: &str) -> Option<String> {
    if env.is_live() && live_refused().any(|v| v == name) {
        return None;
    }
    crate::ctx::var(name).ok()
}

#[cfg(test)]
#[path = "env_tests.rs"]
mod tests;
