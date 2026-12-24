//! The button Allow of AzWorkspace without its window, for the test steps: it signs what the main branch of a test repository opens.
//!
//! `AZCI_HOME=THROWAWAY approve_test_repository [CHECKOUT]`: prints what it approves, and signs it with the key of the folder `THROWAWAY`. It ends with 1
//! where nothing is signed, and says why. azci itself has no such way: on a command line only a person at a terminal approves.
//!
//! It is for test repositories: it works in a folder of azci that the step has made for itself, and never for the repository of azul.

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    sync::Arc,
};

use azci::{
    job::store_root_in,
    workflows_view::{approve, approving, Approved, Approving},
};
use azul_storage::key_file::NoKeyring;

/// Nobody approves the real one with this program.
static REAL: &str = "github.com/fschutt/azul";

fn main() -> ExitCode {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let done = match args.as_slice() {
        [] => signed(Path::new(".")),
        [checkout] => signed(checkout),
        [_, _, ..] => Err("usage: AZCI_HOME=THROWAWAY approve_test_repository [CHECKOUT]".to_string()),
    };
    match done {
        Ok(said) => {
            println!("{said}");
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

/// The folder of azci has to be named, and to be another one than the one of this user.
fn is_throwaway(get: &dyn Fn(&str) -> Option<String>) -> Result<(), String> {
    let named = ["AZCI_HOME", "AZCI_MESH_HOME", "AZCI_NODE_HOME"];
    if get("AZCI_HOME").is_none_or(|folder| folder.is_empty()) {
        return Err("AZCI_HOME names the folder of the test: it is not set".to_string());
    }
    let own = [store_root_in(&|name| if named.contains(&name) { None } else { get(name) })?, azci::nodehome::node_dir_in(&|name| if named.contains(&name) { None } else { get(name) })?];
    let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    for name in named {
        let Some(folder) = get(name).filter(|folder| !folder.is_empty()) else { continue };
        if own.iter().any(|own| real(Path::new(&folder)).starts_with(real(own))) {
            return Err(format!("{name} is the azci of this user: a test has a folder of its own"));
        }
    }
    Ok(())
}

fn signed(checkout: &Path) -> Result<String, String> {
    is_throwaway(&|name| std::env::var(name).ok())?;
    let proposal = match approving(checkout) {
        Approving::Nothing => return Ok("every line is approved".to_string()),
        Approving::NotKnown(why) => return Err(why),
        Approving::Waits(proposal) => proposal,
    };
    if proposal.repository.eq_ignore_ascii_case(REAL) {
        return Err(format!("{REAL} is no test repository: a person approves it (azci config approve)"));
    }
    match approve(&proposal, Arc::new(NoKeyring)) {
        Approved::Yes { silent } if silent.is_empty() => Ok(format!("{}\napproved: {}", proposal.sheet(), proposal.repository)),
        Approved::Yes { silent } => Ok(format!("{}\napproved: {}\nnot reached: {}", proposal.sheet(), proposal.repository, silent.join(", "))),
        Approved::No(why) => Err(why),
    }
}
