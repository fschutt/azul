//! `azproxy package`: a folder of files as one `.sdt` file for a proxy. It is sealed to the proxy's key (so only
//! that proxy reads it), to the owner's key (so the owner can read it back), and signed by the owner; the site
//! id of the proxy stays the same in every version, and the version rises with every build. The file is made by
//! `azlin_sdt::package::package`, which AzDrive's `Package as page` and `/deploy` call too; this function finds the
//! record, the site id and the owner's keys of this computer and hands them in.

use std::path::Path;

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{package as sdt, Kind, Limits as SdtLimits, SdtError};
use azul_crypto::Rng;

use crate::home::Home;

/// What to package and where the file goes.
pub struct Request<'a> {
    /// The folder with the files of the page.
    pub folder: &'a Path,
    /// The `.sdt` file to write (replaced when it is there).
    pub out: &'a Path,
    /// The proxy the file is for: its public key and its site id.
    pub proxy: &'a str,
    /// The site of the proxy the file is for, when it has more than one: each has its own site id.
    pub site: Option<&'a str>,
    /// The version. `None`: the time now in seconds since 1970, which rises with every build.
    pub version: Option<u64>,
    /// The name of the page. `None`: the name of the folder.
    pub name: Option<&'a str>,
    /// The paths that look like secrets and are named on purpose.
    pub allow: Vec<String>,
    /// The size of a block as a power of two, from 18 to 22. `None`: 20, 1 MiB.
    pub block_log2: Option<u8>,
    /// Seconds since 1970 now.
    pub now: u64,
}

/// What was made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packaged {
    pub files: usize,
    pub bytes: u64,
    pub version: u64,
    pub site_id: [u8; 16],
    pub root: [u8; 32],
    /// The public key that signed it: a link to the page ends with `#pk=` and these digits.
    pub publisher: [u8; 32],
    /// What was done on the way that the person should read (the owner key moved into the keyring).
    pub notes: Vec<String>,
}

/// The failure for an error of the container crate: what the person can change is a refusal (2), the disk is 74.
fn failure(error: &SdtError) -> Failure {
    let exit = if error.kind == Kind::Io { exit::IO } else { exit::REFUSED };
    Failure::new(exit, error.code, error.to_string())
}

/// Packages `request.folder` for the proxy. The record, the site id and the owner's keys are the ones of this
/// computer; the file is made by [`azlin_sdt::package::package`], which AzDrive calls too.
///
/// # Errors
///
/// A refusal (2) for a folder with a link in it, a file that looks like a secret and is not named, a cap that is
/// passed (the message names the setting) or an unknown proxy; (74) for the disk; (78) for a damaged key file.
pub fn package(home: &Home, request: &Request<'_>, limits: &SdtLimits, rng: &mut dyn Rng) -> Result<Packaged, Failure> {
    let record = home.record(request.proxy)?;
    let owner = home.owner_keys(true)?;
    let site_id = home.site_id(request.proxy, request.site, rng)?;
    let generator = format!("azproxy {}", env!("CARGO_PKG_VERSION"));
    let asked = sdt::Request {
        folder: request.folder,
        out: request.out,
        proxy_public: record.bridge_public,
        site_id,
        version: request.version,
        name: request.name,
        fallback_name: request.proxy,
        allow: request.allow.clone(),
        block_log2: request.block_log2,
        now: request.now,
        generator: &generator,
    };
    let made = sdt::package(&asked, &owner.keys, limits, rng).map_err(|error| failure(&error))?;
    Ok(Packaged { files: made.files, bytes: made.bytes, version: made.version, site_id: made.site_id, root: made.root, publisher: made.publisher, notes: owner.notes })
}

#[cfg(test)]
#[path = "package_test.rs"]
mod tests;
