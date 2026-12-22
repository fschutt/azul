//! Fake model files for pictures and scenario runs: what an app's `--sample` puts in its models folder.
//!
//! One model is installed and one is half way, the rest are not there. The files are empty (a hole of the right size), so
//! the page shows real sizes and states and nothing is downloaded or kept on disk. A model that has files already is left as it is.
//! The files carry no weights: a run that asks for them fails with a diagnostic, it never loads them.

use std::{fs, io, path::Path};

use crate::{
    catalog::{find, ModelSpec},
    store::{ModelStore, Status, MANIFEST},
};

/// The model the sample installs.
pub const INSTALLED: &str = "qwen3-1.7b";
/// The model the sample leaves half way.
pub const PARTIAL: &str = "qwen3-0.6b";

/// Puts the sample into the models folder `root`.
///
/// # Errors
///
/// A folder or a file cannot be made.
pub fn install(root: &Path) -> io::Result<()> {
    let store = ModelStore::at(root);
    if let Some(spec) = find(INSTALLED) {
        if store.status(spec) == Status::Absent {
            write_installed(&store, spec)?;
        }
    }
    if let Some(spec) = find(PARTIAL) {
        if store.status(spec) == Status::Absent {
            write_partial(&store, spec)?;
        }
    }
    Ok(())
}

fn hole(path: &Path, bytes: u64) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::File::create(path)?.set_len(bytes)
}

pub(crate) fn write_installed(store: &ModelStore, spec: &ModelSpec) -> io::Result<()> {
    let dir = store.dir(spec);
    for f in spec.files {
        hole(&dir.join(f.name), f.bytes)?;
    }
    fs::write(dir.join(MANIFEST), b"{\"sample\":true}\n")
}

/// The first file is half fetched (a `.partial` file as an interrupted download leaves it).
fn write_partial(store: &ModelStore, spec: &ModelSpec) -> io::Result<()> {
    let dir = store.dir(spec);
    if let Some(f) = spec.files.first() {
        hole(&dir.join(format!("{}.partial", f.name)), f.bytes / 2)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "sample_test.rs"]
mod sample_test;
