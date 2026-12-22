//! The `azproxy.json` of a repository that `azproxy package REPO` detected: the writer of `sdtwrite.rs` makes the text of the tables, and
//! what a person reads and edits in `.azproxy/` is JSON.
//!
//! - `.azproxy/azproxy.json`: made by the first run, kept by every later one, so that it may be edited. One that a run of before wrote as
//!   `sdt.toml` is taken over once.
//! - `.azproxy/azproxy.generated.json`: what this run detected.
//! - `.azproxy/build/azproxy.json`: what is packaged.

use std::{fs, path::Path};

use azdrive_cli::tools::exit::Failure;
use azlin_sdt::{
    limits::Limits,
    pack::AZPROXY_VERSION,
    sitefile::{self, Site},
};

use super::write;
use crate::packager::{failure, failure_of};

/// The file with what this run detected.
pub const GENERATED: &str = "azproxy.generated.json";

/// The `azproxy.json` of a text with tables.
///
/// # Errors
///
/// A refusal (2) when the text does not read: a value that was detected is none that a site file takes.
pub fn of_tables(tables: &str) -> Result<String, Failure> {
    sitefile::from_toml(tables, AZPROXY_VERSION, &Limits::default()).map(|site| site.made.unwrap_or_default()).map_err(|error| failure(&error))
}

/// Writes `azproxy.generated.json`, and `azproxy.json` when the folder has none. The sentence says that an older `sdt.toml` was taken over.
///
/// # Errors
///
/// A refusal (2) for an older `sdt.toml` that does not read, (74) for the disk.
pub fn write_both(out_dir: &Path, generated: &str) -> Result<Option<String>, Failure> {
    write(&out_dir.join(GENERATED), generated.as_bytes())?;
    let edited = out_dir.join(sitefile::FILE);
    if edited.exists() {
        return Ok(None);
    }
    let older = out_dir.join(sitefile::OLD_FILE);
    if !older.is_file() {
        write(&edited, generated.as_bytes())?;
        return Ok(None);
    }
    let site = sitefile::read(out_dir, AZPROXY_VERSION, &Limits::default()).map_err(|error| failure_of(&older.display().to_string(), &error))?;
    write(&edited, site.made.unwrap_or_default().as_bytes())?;
    Ok(Some(sitefile::made_text(&edited)))
}

/// Reads the `azproxy.json` of `.azproxy/`.
///
/// # Errors
///
/// A refusal (2) with the line and the key for the first thing that is wrong in it.
pub fn edited(out_dir: &Path) -> Result<Site, Failure> {
    let path = out_dir.join(sitefile::FILE);
    let text = fs::read_to_string(&path).map_err(|error| Failure::io(&path.display().to_string(), &error))?;
    sitefile::parse(&text, AZPROXY_VERSION).map_err(|error| failure_of(&path.display().to_string(), &error))
}
