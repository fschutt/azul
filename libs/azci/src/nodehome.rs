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

/// The variable a program that azci starts gets, so that it finds the same node folder as the one that started it.
pub fn pairs() -> Vec<(&'static str, PathBuf)> {
    // drop: without a home folder there is no node folder, and the program that is started says so itself
    node_dir_in(&|name| std::env::var(name).ok()).map(|dir| ("AZCI_NODE_HOME", dir)).into_iter().collect()
}

#[cfg(test)]
#[path = "nodehome_test.rs"]
mod tests;
