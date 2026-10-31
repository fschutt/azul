//! Which deployment a run acts on (ARCH27 RF7, class K10). An environment has a name (`--env`,
//! ctl.toml's `env` and `[envs.<name>]`, the prefix of its keychain entries) and a kind: the local
//! stack, a trial, or live. Every decision that differs between the kinds asks [`Env`], never the
//! name: a compare written at each site let dev and test behaviour reach live (`env_tests.rs`
//! keeps the string compares out of the code).
//!
//! The variables a run takes from its shell for a stand-in (CI, the tests, the local stack) are
//! one list here, [`LIVE_REFUSED`]: a live run that finds one set refuses before it does anything
//! ([`live_refusal`]), and [`var`] never hands one to live.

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
}

impl fmt::Display for Env {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The variables that point a run at a stand-in or change what it acts on: another control
/// database or Turso Platform API (ENTERPRISE27 n10), a provider stand-in or fixtures (K10-2),
/// another public domain (K10-3), the adoption of unsigned rows (K10-6), alert channels and the
/// off-site target over the secrets repo's. Every environment but live takes them (CI, the tests,
/// the local stack); live connects only to what its configuration, keychain and secrets repo name.
pub const LIVE_REFUSED: [&str; 13] = [
    "AZLIN_TURSO_URL",
    "AZLIN_TURSO_TOKEN",
    "AZLIN_TURSO_PLATFORM_API",
    "AZLIN_PROVIDER_API",
    "AZLIN_PROVIDER_FIXTURES",
    "AZLIN_DOMAIN",
    "AZLIN_ADOPT_ROWS",
    "AZLIN_DISCORD_WEBHOOK",
    "AZLIN_ALERT_WEBHOOK",
    "AZLIN_HEALTHCHECKS_PING",
    "AZLIN_ALERT_SECOND",
    "AZLIN_OFFSITE_USER",
    "AZLIN_OFFSITE_PASSWORD",
];

/// The prefix of the variables that stand in for live's keychain and secrets repo entries
/// (`AZLIN_SECRET_LIVE_<NAME>`, K10-4): live reads its own store, its signing keys behind the
/// unlock prompt.
pub const LIVE_SECRET_PREFIX: &str = "AZLIN_SECRET_LIVE_";

/// The [`LIVE_REFUSED`] variables and `AZLIN_SECRET_LIVE_*` ones set in this run.
#[must_use]
pub fn live_refused_set() -> Vec<String> {
    let mut set: Vec<String> = LIVE_REFUSED
        .into_iter()
        .filter(|v| crate::ctx::var(v).is_ok_and(|x| !x.trim().is_empty()))
        .map(String::from)
        .collect();
    let mut secrets: Vec<String> = crate::ctx::vars()
        .into_iter()
        .chain(std::env::vars_os())
        .filter_map(|(k, _)| k.into_string().ok())
        .filter(|k| k.starts_with(LIVE_SECRET_PREFIX))
        .collect();
    secrets.sort();
    secrets.dedup();
    set.extend(secrets);
    set
}

/// Why a run of `env` refuses: live and one of the [`LIVE_REFUSED`] variables (or an
/// `AZLIN_SECRET_LIVE_*` one) set. Said, not passed over in silence: whoever set it meant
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
    Some(format!(
        "{} set: live takes no stand-in from the shell; it connects only to what its \
         configuration, keychain and secrets repo name. Unset it for live; `azctl init live` \
         and `azctl config set` change what live uses",
        set.join(", ")
    ))
}

/// The variable `name` for a run of `env`: none in live when it is one of [`LIVE_REFUSED`] (a run
/// that started past [`live_refusal`] has none set; this keeps a later reader from taking one).
#[must_use]
pub fn var(env: Env, name: &str) -> Option<String> {
    if env.is_live() && LIVE_REFUSED.contains(&name) {
        return None;
    }
    crate::ctx::var(name).ok()
}

#[cfg(test)]
#[path = "env_tests.rs"]
mod tests;
