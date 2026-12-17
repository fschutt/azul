//! The folder of the files that belong to this machine's AzCI node: the key and the members of the mesh, the tools database, the
//! apt indexes, the runs and the compile cache.
//!
//! The order: `AZCI_NODE_HOME` (a program that azci starts gets it from the one that started it), else `AZCI_HOME/node` when
//! `AZCI_HOME` is set, else `~/.azlin/ci`. With `AZCI_HOME` set, no file of azci is written outside of it.

use std::path::PathBuf;

/// The node folder, from a way to read the variables.
pub fn node_dir_in(get: &dyn Fn(&str) -> Option<String>) -> Result<PathBuf, String> {
    let var = |name: &str| get(name).filter(|v| !v.is_empty());
    let absolute = |text: String, name: &str| std::path::absolute(text).map_err(|e| format!("{name}: {e}"));
    if let Some(dir) = var("AZCI_NODE_HOME") {
        return absolute(dir, "AZCI_NODE_HOME");
    }
    if let Some(home) = var("AZCI_HOME") {
        return Ok(absolute(home, "AZCI_HOME")?.join("node"));
    }
    let home = home_folder_in(get).ok_or("HOME is not set: set AZCI_HOME")?;
    Ok(home.join(".azlin").join("ci"))
}

/// The home folder of the person, from a way to read the variables: `HOME`, else `USERPROFILE`.
pub fn home_folder_in(get: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    ["HOME", "USERPROFILE"].iter().find_map(|name| get(name).filter(|v| !v.is_empty())).map(PathBuf::from)
}

/// [`home_folder_in`] for this process.
pub fn home_folder() -> Option<PathBuf> {
    home_folder_in(&|name| std::env::var(name).ok())
}

/// The node folder of this process.
pub fn node_dir() -> Result<PathBuf, String> {
    node_dir_in(&|name| std::env::var(name).ok())
}

/// The folder above the default node folder (`~/.azlin`), which other programs of the user share. A node folder that a variable names
/// (`AZCI_NODE_HOME`, `AZCI_HOME`) leaves the folder above it to its owner and answers `None`.
pub fn default_parent_in(get: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let set = |name: &str| get(name).is_some_and(|value| !value.is_empty());
    if set("AZCI_NODE_HOME") || set("AZCI_HOME") {
        return None;
    }
    node_dir_in(get).ok()?.parent().map(PathBuf::from)
}

/// [`default_parent_in`] for this process.
pub fn default_parent() -> Option<PathBuf> {
    default_parent_in(&|name| std::env::var(name).ok())
}

/// Where Wasmer keeps its compiled modules and its packages when `AZCI_HOME` is set and no variable of Wasmer
/// (`WASMER_CACHE_DIR`, `WASMER_DIR`) says: `wasmer-cache` in the node folder.
pub fn wasmer_cache_in(get: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let set = |name: &str| get(name).filter(|v| !v.is_empty());
    if set("WASMER_CACHE_DIR").is_some() || set("WASMER_DIR").is_some() || set("AZCI_HOME").is_none() {
        return None;
    }
    node_dir_in(get).ok().map(|dir| dir.join("wasmer-cache"))
}

/// What the `wasmer` program that azci starts gets in its environment: the cache and the folder of Wasmer below the node folder,
/// so that it makes no folder in the home folder of the user. Empty when [`wasmer_cache_in`] has no folder.
pub fn wasmer_env_in(get: &dyn Fn(&str) -> Option<String>) -> Vec<(&'static str, PathBuf)> {
    match wasmer_cache_in(get) {
        Some(cache) => {
            let dir = cache.with_file_name("wasmer-dir");
            vec![("WASMER_CACHE_DIR", cache), ("WASMER_DIR", dir)]
        }
        None => Vec::new(),
    }
}

/// The variables a program that azci starts gets, so that it finds the same node folder and the same cache of Wasmer as the one
/// that started it.
pub fn pairs() -> Vec<(&'static str, PathBuf)> {
    let get = |name: &str| std::env::var(name).ok();
    let mut out = Vec::new();
    if let Ok(dir) = node_dir_in(&get) {
        out.push(("AZCI_NODE_HOME", dir));
    }
    let wasmer = wasmer_env_in(&get);
    if !wasmer.is_empty() {
        out.extend(wasmer);
    } else if let Some(dir) = crate::compiled::cache_dir(&get) {
        out.push(("WASMER_CACHE_DIR", dir));
    }
    out
}

#[cfg(test)]
#[path = "nodehome_test.rs"]
mod tests;
