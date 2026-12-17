//! The builds of a site that this computer made. `azproxy package` and `azproxy deploy` write one line for each file they
//! make for a site (`--site HOST`), so that `azproxy deploy --percent` and `azproxy preview` can name a version by its number and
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

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_sdt::text::{hex, unhex};

use crate::{home::Home, store::Store};

/// The first line of the file.
pub const BUILDS_HEADER: &str = "azproxy-builds 1";
/// The most builds the list of a site keeps.
pub const MAX_BUILDS: usize = 200;

/// One build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Build {
    pub version: u64,
    pub root: [u8; 32],
    /// Seconds since 1970 when it was made.
    pub time: u64,
}

/// The builds of the site `host`, oldest first. A site with no list has no build.
///
/// # Errors
///
/// A config failure (78) for a file that is not a list of builds.
pub fn read(home: &Home, host: &str) -> Result<Vec<Build>, Failure> {
    let path = home.builds_file(host);
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let text = Store::read_text(&path)?;
    let bad = |number: usize, why: &str| Failure::config("builds-file", format!("{} line {number}: {why}", path.display()));
    let mut lines = text.lines().enumerate().map(|(at, line)| (at + 1, line));
    if lines.next().map(|(_, line)| line) != Some(BUILDS_HEADER) {
        return Err(bad(1, &format!("the first line is {BUILDS_HEADER:?}")));
    }
    let mut builds = Vec::new();
    for (number, line) in lines {
        let parts: Vec<&str> = line.split(' ').collect();
        let [word, version, root, time] = parts.as_slice() else { return Err(bad(number, "a line is \"build VERSION ROOT TIME\"")) };
        if *word != "build" {
            return Err(bad(number, "a line is \"build VERSION ROOT TIME\""));
        }
        builds.push(Build {
            version: version.parse().map_err(|_| bad(number, "the version is no number"))?,
            root: unhex::<32>(root).ok_or_else(|| bad(number, "the root is no hash"))?,
            time: time.parse().map_err(|_| bad(number, "the time is no number"))?,
        });
    }
    Ok(builds)
}

/// Adds a build to the list of the site `host`.
///
/// # Errors
///
/// As [`read`], and an IO failure (74).
pub fn record(home: &Home, host: &str, build: Build) -> Result<(), Failure> {
    let mut builds = read(home, host)?;
    builds.push(build);
    let surplus = builds.len().saturating_sub(MAX_BUILDS);
    let mut text = format!("{BUILDS_HEADER}\n");
    for kept in builds.iter().skip(surplus) {
        text.push_str(&format!("build {} {} {}\n", kept.version, hex(&kept.root), kept.time));
    }
    let path = home.builds_file(host);
    if let Some(folder) = path.parent() {
        perm::make_private_dir(folder)?;
    }
    perm::write_file(&path, text.as_bytes(), 0o600, true)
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
