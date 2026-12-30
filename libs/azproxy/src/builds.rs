//! The builds of a site that this computer made. `azproxy package` and `azproxy deploy` write one line for each file they
//! make for a site (`--site HOST`), so that `azproxy deploy --percent` and `azproxy site preview` can name a version by its number and
//! say its root, the hash that names the file, in the record.
//!
//! ```text
//! <folder of azproxy>/builds/HOST.txt
//! azproxy-builds 1
//! build <version> <root, 64 hexadecimal digits> <seconds since 1970>
//! ```
//!
//! The newest line of a version is the one that counts: a build with the same number and other content replaces it. The list
//! holds the last [`MAX_BUILDS`] builds of the site.

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{builds as list, Kind, SdtError};

use crate::home::Home;

pub use azlin_sdt::builds::{Build, BUILDS_HEADER, MAX_BUILDS};

/// The failure for an error of the list: a list that is damaged is a config failure (78), the disk is 74.
fn failure(error: &SdtError) -> Failure {
    match error.kind {
        Kind::Io => Failure::new(exit::IO, "io", error.detail.clone()),
        _ if error.code == "sdt-builds-file" => Failure::config("builds-file", error.detail.clone()),
        _ => Failure::new(exit::REFUSED, error.code, error.to_string()),
    }
}

/// The builds of the site `host`, oldest first. A site with no list has no build.
///
/// # Errors
///
/// A config failure (78) for a file that is not a list of builds.
pub fn read(home: &Home, host: &str) -> Result<Vec<Build>, Failure> {
    list::read(home.dir(), host).map_err(|error| failure(&error))
}

/// Adds a build to the list of the site `host`.
///
/// # Errors
///
/// As [`read`], and an IO failure (74).
pub fn record(home: &Home, host: &str, build: Build) -> Result<(), Failure> {
    list::record(home.dir(), host, build).map_err(|error| failure(&error))
}

/// The root of the build `version` of the site `host`.
///
/// # Errors
///
/// A refusal (2) for a version this computer has not built for the site, with the numbers it has.
pub fn root_of(home: &Home, host: &str, version: u64) -> Result<[u8; 32], Failure> {
    let builds = read(home, host)?;
    match builds.iter().rev().find(|build| build.version == version) {
        Some(build) => Ok(build.root),
        None => {
            let mut numbers: Vec<u64> = builds.iter().rev().take(10).map(|build| build.version).collect();
            numbers.sort_unstable();
            numbers.dedup();
            let known = if numbers.is_empty() { "none".to_string() } else { numbers.iter().map(u64::to_string).collect::<Vec<_>>().join(", ") };
            Err(Failure::new(exit::REFUSED, "unknown-version", format!("this computer has no build {version} of {host} in its list (the newest it has: {known}). A build is in the list when azproxy package or azproxy deploy made it with --site {host}")))
        }
    }
}

#[cfg(test)]
#[path = "builds_test.rs"]
mod tests;
