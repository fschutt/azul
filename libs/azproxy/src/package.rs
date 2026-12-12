//! `azproxy package`: a folder of files as one `.sdt` file for a proxy. It is sealed to the proxy's key (so only
//! that proxy reads it), to the owner's key (so the owner can read it back), and signed by the owner; the site
//! id of the proxy stays the same in every version, and the version rises with every build. AzDrive's
//! `Package as page` and `/deploy` use the same function.

use std::{
    fs,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::{folder, write, Build, Kind, Keys, Limits as SdtLimits, Recipient, SdtError};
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

/// Packages `request.folder` for the proxy.
///
/// # Errors
///
/// A refusal (2) for a folder with a link in it, a file that looks like a secret and is not named, a cap that is
/// passed (the message names the setting) or an unknown proxy; (74) for the disk; (78) for a damaged key file.
pub fn package(home: &Home, request: &Request<'_>, limits: &SdtLimits, rng: &mut dyn Rng) -> Result<Packaged, Failure> {
    let record = home.record(request.proxy)?;
    let owner = home.owner_keys(true)?;
    let site_id = home.site_id(request.proxy, request.site, rng)?;
    let inputs = folder::inputs(request.folder, limits).map_err(|error| failure(&error))?;
    let name = request.name.map(str::to_string).or_else(|| request.folder.file_name().map(|name| name.to_string_lossy().to_string())).filter(|name| !name.is_empty()).unwrap_or_else(|| request.proxy.to_string());
    let mut container_id = [0u8; 16];
    rng.fill(&mut container_id).map_err(|_| Failure::new(exit::FAILED, "entropy", "the random source of this computer did not answer"))?;
    let version = request.version.unwrap_or(request.now);
    let mut build = Build::new(&name, site_id, container_id, version, request.now);
    build.generator = format!("azproxy {}", env!("CARGO_PKG_VERSION"));
    build.recipients = vec![Recipient { public: record.bridge_public, for_bridge: true }, Recipient { public: owner.slot_public(), for_bridge: false }];
    build.allow = request.allow.clone();
    let part = part_of(request.out);
    let io = |path: &Path, error: &std::io::Error| Failure::io(&path.display().to_string(), error);
    let written = (|| {
        let mut file = fs::OpenOptions::new().write(true).create(true).truncate(true).open(&part).map_err(|error| io(&part, &error))?;
        let secrets = Keys { root: &*owner.root, signer: Some(&*owner.signing_seed) };
        let written = write(&mut file, &build, &secrets, &inputs, limits, rng).map_err(|error| failure(&error))?;
        file.sync_all().map_err(|error| io(&part, &error))?;
        fs::rename(&part, request.out).map_err(|error| io(request.out, &error))?;
        Ok::<_, Failure>(written)
    })();
    match written {
        Ok(written) => Ok(Packaged { files: written.files, bytes: written.size_total, version: written.version, site_id: written.site_id, root: written.root, publisher: owner.signer_public(), notes: owner.notes.clone() }),
        Err(failure) => {
            let _ = fs::remove_file(&part);
            Err(failure)
        }
    }
}

fn part_of(out: &Path) -> PathBuf {
    let name = out.file_name().map_or_else(|| "page".to_string(), |name| name.to_string_lossy().to_string());
    out.with_file_name(format!(".{name}.part-{}", std::process::id()))
}

#[cfg(test)]
#[path = "package_test.rs"]
mod tests;
