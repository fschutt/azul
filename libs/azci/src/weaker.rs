//! What the settings of this machine take away from the locks and the checks of a job. Each has its line at the start of the log of a job, so whoever
//! reads a result knows what it was made under. A new setting of that kind goes into [`SETTINGS`].

use crate::{engine_lock, mesh::settings::Settings, own_jail};

/// What a value of a variable changes.
#[derive(Clone, Copy, Debug)]
enum When {
    /// With every value.
    Set,
    /// With this value only.
    Is(&'static str),
    /// When it takes the limit of memory away.
    NoMemoryLimit,
}

/// The variable, when it counts, and what a job has then.
type Setting = (&'static str, When, &'static str);

static SETTINGS: &[Setting] = &[
    (crate::job_memory::MACHINE_VARIABLE, When::NoMemoryLimit, "the jobs of this machine have no limit of memory"),
    ("AZCI_NATIVE_LIMITS", When::Set, "the box of a native job has these limits, not those of azci"),
    ("AZCI_NATIVE_MOST", When::Set, "all boxes together may take this much, not what azci allows"),
    (own_jail::Without::VARIABLE, When::Set, "a native job also runs where the kernel does not have this lock"),
    ("AZCI_WASMER", When::Set, "the jobs run in this engine, not in the one that azci pins"),
    (crate::tool_use::BASE_REGISTRY, When::Is("1"), "the engine takes the system of a job from its registry, not the file that azci pins"),
    ("AZCI_TOOLS", When::Set, "the tools come from this store, and the signed list of azci does not judge them"),
    ("AZCI_RUSTC_FLAGS", When::Set, "the Rust compiler gets these flags too"),
    (crate::rustc_cache::THROUGH_VARIABLE, When::Set, "the Rust compiler is started by this program, which can go around the rules of the cache"),
    ("AZCI_POOL_QUORUM", When::Set, "so many machines are enough for a file of the shared cache, whatever its signed list asks for"),
    ("AZCI_CACHE_HELPER_SOCKET", When::Is("loopback"), "the helper of the cache listens on a port of this machine, not on a socket of this user"),
    ("AZCI_STEP_PROTECTED", When::Set, "pushes to these branches write the cache of steps that the main branch reads"),
];

impl When {
    fn holds(self, value: &str) -> bool {
        match self {
            When::Set => true,
            When::Is(only) => value == only,
            When::NoMemoryLimit => crate::job_memory::parse(value) == Some(0),
        }
    }
}

/// One line for each: `variable` reads the environment of azci.
pub fn lines(variable: &dyn Fn(&str) -> Option<String>, settings: &Settings) -> Vec<String> {
    let mut lines: Vec<String> = SETTINGS
        .iter()
        .filter_map(|(name, when, what)| {
            let value = variable(name).map(|value| value.trim().to_string()).filter(|value| !value.is_empty() && when.holds(value))?;
            // the address of a store can have a token in it
            let shown = if *name == "AZCI_TOOLS" { "...".to_string() } else { crate::textfmt::one_line(&value, 80) };
            Some(format!("{name}={shown}: {what}"))
        })
        .collect();
    if settings.jobs_engine_lock == Some(engine_lock::Setting::Off) {
        lines.push("engine_lock = \"off\" in ci.toml: the engine of the WASM jobs and the copying of their files run without a lock".to_string());
    }
    if settings.cache_peer_trust.is_some() {
        lines.push("peer_trust = \"owner\" in ci.toml: what the machines in AZCI_CACHE_PEERS compiled is taken without a signature, until a signed list is there".to_string());
    }
    lines
}

#[cfg(test)]
#[path = "weaker_test.rs"]
mod tests;
