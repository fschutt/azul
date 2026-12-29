//! The `azproxy.json` of a repository that `azproxy package REPO` detected: the writer of `sdtwrite.rs` makes the text of the tables, and
//! what a person reads and edits in `.azproxy/` is JSON.
//!
//! - `.azproxy/azproxy.json`: made by the first run, and by every later one until a person changes it: then it is kept. One that a run of
//!   before wrote as `sdt.toml` and a person changed is taken over once.
//! - `.azproxy/azproxy.generated.json`: what this run detected.
//! - `.azproxy/build/azproxy.json`: what is packaged.

use azdrive_cli::tools::exit::Failure;
use azlin_sdt::{
    limits::Limits,
    pack::AZPROXY_VERSION,
    sitefile::{self, Site},
};

use crate::{
    packager::{failure, failure_of},
    repofolder::{Readers, RepoFolder},
};

/// The file with what this run detected.
pub const GENERATED: &str = "azproxy.generated.json";
/// The same of a version that wrote tables.
static OLD_GENERATED: &str = "sdt.generated.toml";

/// The `azproxy.json` of a text with tables.
///
/// # Errors
///
/// A refusal (2) when the text does not read: a value that was detected is none that a site file takes.
pub fn of_tables(tables: &str) -> Result<String, Failure> {
    sitefile::from_toml(tables, AZPROXY_VERSION, &Limits::default()).map(|site| site.made.unwrap_or_default()).map_err(|error| failure(&error))
}

/// Writes `azproxy.generated.json`, and `azproxy.json` unless a person changed it: one that is still as the last run wrote it follows the site.
/// The sentence says that an older `sdt.toml` was taken over; `true`: the file is the person's.
///
/// # Errors
///
/// A refusal (2) for an older `sdt.toml` that does not read, (74) for the disk.
pub fn write_both(out: &RepoFolder, generated: &str) -> Result<(Option<String>, bool), Failure> {
    let write = |name: &str, text: &str| out.write(name, text.as_bytes(), Readers::Everybody);
    let before = out.text(GENERATED)?;
    write(GENERATED, generated)?;
    if let Some(edited) = out.text(sitefile::FILE)? {
        let is_kept = edited != generated && Some(&edited) != before.as_ref();
        if !is_kept {
            write(sitefile::FILE, generated)?;
        }
        return Ok((None, is_kept));
    }
    let made_before = out.text(OLD_GENERATED)?;
    let Some(older) = out.text(sitefile::OLD_FILE)?.filter(|text| Some(text) != made_before.as_ref()) else {
        write(sitefile::FILE, generated)?;
        return Ok((None, false));
    };
    let site = sitefile::from_toml(&older, AZPROXY_VERSION, &Limits::default()).map_err(|error| failure_of(&out.path_of(sitefile::OLD_FILE).display().to_string(), &error))?;
    write(sitefile::FILE, &site.made.unwrap_or_default())?;
    Ok((Some(sitefile::made_text(&out.path_of(sitefile::FILE))), true))
}

/// Reads the `azproxy.json` of `.azproxy/`.
///
/// # Errors
///
/// A refusal (2) with the line and the key for the first thing that is wrong in it.
pub fn edited(out: &RepoFolder) -> Result<Site, Failure> {
    let path = out.path_of(sitefile::FILE).display().to_string();
    let text = out.text(sitefile::FILE)?.ok_or_else(|| Failure::io(&path, &std::io::ErrorKind::NotFound.into()))?;
    sitefile::parse(&text, AZPROXY_VERSION).map_err(|error| failure_of(&path, &error))
}
