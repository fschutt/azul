//! A package of Wasmer that a person adds to a job: `azci run --use ./grep.webc -- grep x y`.
//!
//! The engine runs what is in it, so it is one plain file of this machine that begins like a package. Example: `--use https://example.org/x.webc` is
//! refused, because the engine would run whatever lies at that address on that day, and so is `--use ./folder`, because the `wasmer.toml` of a folder can
//! name more folders of this machine for the guest.
//!
//! A name such as `python/python` is a package of the registry of Wasmer. The engine then has the network and takes the newest version, so it works only on a
//! machine whose owner set `AZCI_BASE_REGISTRY=1`. `--tool python` brings the pinned one from the tool store.
//!
//! A job for another machine has no package: its tools go there by their digest ([`only_here`]).

use std::{fmt, path::Path};

use serde::{Deserialize, Serialize};

use crate::{
    engine_lock::{what_is, Named},
    tool_use,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Package {
    /// The whole path of a file.
    File(String),
    /// `python/python`, `python/python@3.12`.
    Registry(String),
}

/// Whether this machine lets the engine ask the registry of Wasmer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FromRegistry {
    Open,
    Closed,
}

impl FromRegistry {
    pub fn here() -> FromRegistry {
        if tool_use::registry_allowed() { FromRegistry::Open } else { FromRegistry::Closed }
    }
}

impl Package {
    /// What the person wrote behind `--use`.
    pub fn named(text: &str) -> Result<Package, String> {
        Package::read(text, FromRegistry::here())
    }

    fn read(text: &str, registry: FromRegistry) -> Result<Package, String> {
        let refused = |why: &str| Err(format!("--use {}: {why}", crate::textfmt::one_line(text, 200)));
        if text.chars().any(char::is_control) {
            return refused("a path or a name has no line break");
        }
        let path = text.strip_prefix("file:").unwrap_or(text);
        if path.contains("://") {
            return refused("the engine runs nothing from an address. Load the file, look at it, and name it: --use ./NAME.webc");
        }
        if is_a_name(path) {
            let package = Package::Registry(path.to_string());
            return match registry {
                FromRegistry::Open => package.checked(registry),
                FromRegistry::Closed => refused(&format!("this is a package of the registry of Wasmer. --tool brings a program of the tool store, --use ./NAME.webc takes a file, and {}=1 lets this machine ask the registry", tool_use::BASE_REGISTRY)),
            };
        }
        let whole = std::path::absolute(path).map_err(|e| format!("--use {path}: {e}"))?;
        match what_is(&whole).map_err(|e| format!("--use {}", crate::fsio::io_error(&whole, &e)))? {
            Named::Package => Ok(Package::File(whole.display().to_string())),
            Named::Other => refused("a package of Wasmer is one plain file that begins like one (.webc)"),
        }
    }

    /// The package that stands in the file of a job, by the rules of today: the owner can have closed the registry since the job was made. The lock of the
    /// engine looks into the file itself.
    pub fn checked(self, registry: FromRegistry) -> Result<Package, String> {
        match (&self, registry) {
            (Package::Registry(name), FromRegistry::Closed) => Err(format!("the package {name} is one of the registry of Wasmer, and this machine does not ask it ({}=1 changes that)", tool_use::BASE_REGISTRY)),
            (Package::Registry(name), FromRegistry::Open) if !is_plain_name(name) => Err(format!("{}: this is no name of a package, such as python/python@3.12", crate::textfmt::one_line(name, 200))),
            (Package::File(path), _) if !Path::new(path).is_absolute() => Err(format!("{}: the package of a job is named by its whole path", crate::textfmt::one_line(path, 200))),
            _ => Ok(self),
        }
    }

    /// The tool of the store that it stands for: `gh` for `/home/me/gh.webc`, `python` for `python/python@3.12`.
    pub fn tool(&self) -> Option<&str> {
        match self {
            Package::File(path) => Path::new(path).file_stem()?.to_str(),
            Package::Registry(name) => name.rsplit('/').next()?.split('@').next(),
        }
    }

    pub fn is_of_the_registry(&self) -> bool {
        matches!(self, Package::Registry(_))
    }
}

/// As the engine takes it behind its own `--use`.
impl fmt::Display for Package {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Package::File(text) | Package::Registry(text) => f.write_str(text),
        }
    }
}

/// Refuses a job for another machine, or from one, that names packages.
pub fn only_here(packages: &[Package]) -> Result<(), String> {
    match packages.first() {
        None => Ok(()),
        Some(package) => Err(format!("--use {package} is for a job on this machine: a job for another one takes its programs from the tool store (--tool NAME), where each has its digest")),
    }
}

/// Whether `text` is written like a name of the registry, and not like a path.
fn is_a_name(text: &str) -> bool {
    !(text.is_empty() || text.starts_with(['/', '.', '~']) || text.ends_with(".webc") || text.contains([':', '\\']))
}

/// `owner/name` with a version or without one, in the letters that the registry has. A word that begins with a dash would be an option of the engine.
fn is_plain_name(name: &str) -> bool {
    let (path, version) = name.split_once('@').map_or((name, None), |(path, version)| (path, Some(version)));
    let plain = |part: &str| part.starts_with(|c: char| c.is_ascii_alphanumeric()) && part.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c));
    path.split('/').count() <= 2 && path.split('/').all(plain) && version.is_none_or(plain)
}

#[cfg(test)]
#[path = "package_test.rs"]
mod tests;
