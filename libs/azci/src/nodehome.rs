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
    let home = var("HOME");
    #[cfg(windows)]
    let home = home.or_else(|| var("USERPROFILE"));
    let home = home.ok_or("HOME is not set: set AZCI_HOME")?;
    Ok(PathBuf::from(home).join(".azlin").join("ci"))
}

/// The node folder of this process.
pub fn node_dir() -> Result<PathBuf, String> {
    node_dir_in(&|name| std::env::var(name).ok())
}

/// The variables a program that azci starts gets, so that it finds the same node folder as the one that started it.
pub fn pairs() -> Vec<(&'static str, PathBuf)> {
    node_dir().map(|dir| vec![("AZCI_NODE_HOME", dir)]).unwrap_or_default()
}

#[cfg(test)]
#[path = "nodehome_test.rs"]
mod tests;
