//! The folder of the files that belong to this machine's AzCI node: the key and the members of the mesh, the tools database, the
//! apt indexes, the runs and the compile cache.
//!
//! The order: `AZCI_NODE_HOME` (a program that azci starts gets it from the one that started it), else `AZCI_HOME/node` when
//! `AZCI_HOME` is set, else `~/.azlin/ci`. With `AZCI_HOME` set, no file of azci is written outside of it.

use std::path::PathBuf;

/// The node folder, from a way to read the variables (the one rule of `azlin-mesh-requests`, which AzWorkspace reads too).
pub fn node_dir_in(get: &dyn Fn(&str) -> Option<String>) -> Result<PathBuf, String> {
    azlin_mesh_requests::node_dir_in(get)
}

/// The home folder of the person, from a way to read the variables: `HOME`, else `USERPROFILE`.
pub fn home_folder_in(get: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    azlin_mesh_requests::home_folder_in(get)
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

/// [`wasmer_env_in`], with the node folder made before Wasmer can make it. Wasmer works with the umask of the user, and azci refuses a node
/// folder that other accounts can write in: with a umask of 002 one question to the engine would shut azci out of its own folder.
pub fn wasmer_env_ready_in(get: &dyn Fn(&str) -> Option<String>) -> Vec<(&'static str, PathBuf)> {
    let env = wasmer_env_in(get);
    if let Some(node) = env.first().and_then(|(_, folder)| folder.parent()) {
        if let Err(why) = crate::private::make_folder(node) {
            eprintln!("AzCI: {}: {why}", node.display());
        }
    }
    env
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
