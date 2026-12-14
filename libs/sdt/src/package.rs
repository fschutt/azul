//! A folder of files as one `.sdt` file for one proxy, or for every proxy of a network. It is sealed to the key of each
//! proxy (so only those proxies read it) and to the key of the owner (so the owner can read it back), and signed by the
//! owner. The site id stays the same in every version of a site, and the version rises with every build.
//!
//! This is the one function that `azproxy package` and AzDrive (`Package as page`, `/deploy`) call, so both
//! make the same file from the same folder. It reads the files of the folder through [`crate::folder`] (links
//! are refused, the caps of [`Limits`] hold), and refuses a path that looks like a secret unless the caller
//! names it ([`Request::allow`]). The file is written next to its place and renamed, so a reader sees the old
//! file or the new one and never half of one.
//!
//! The keys are given, not read: the caller holds them ([`crate::custody`]). Nothing here reads the
//! environment or the clock.
//!
//! The suite of the file is the suite of the owner's keys, and the keys of the proxies must be of it. Keys made by this build are
//! of suite 3: the key slots are sealed with P-384 and ML-KEM-1024 together, and the footer is signed with Ed25519 and
//! ML-DSA-87 together. Suite 1 (X25519, Ed25519, not post-quantum) is for the tests (CUT.md).

use std::{
    fs,
    path::{Path, PathBuf},
};

use azul_crypto::rng::Rng;

use crate::{
    error::{Result, SdtError},
    folder,
    keys::OwnerKeys,
    limits::Limits,
    prelude::MAX_SLOTS,
    suite::Suite,
    writer::{write, Build, Keys, Recipient},
};

/// The most proxies one file is sealed to: it has [`MAX_SLOTS`] key slots and one is the owner's.
pub const MAX_FILE_PROXIES: usize = MAX_SLOTS - 1;

/// What to package and where the file goes.
pub struct Request<'a> {
    /// The folder with the files of the page.
    pub folder: &'a Path,
    /// The `.sdt` file to write (replaced when it is there).
    pub out: &'a Path,
    /// The public keys of the key slots of the proxies: what the file is sealed to. From 1 to [`MAX_FILE_PROXIES`], none twice,
    /// each of the suite of the owner's keys ([`Suite::slot_public_bytes`] long).
    pub proxies: Vec<Vec<u8>>,
    /// The id of the site. It is the same in every version of the site.
    pub site_id: [u8; 16],
    /// The version. `None`: `now`, which rises with every build.
    pub version: Option<u64>,
    /// The name of the page. `None`: the name of the folder.
    pub name: Option<&'a str>,
    /// The name when there is neither a name nor a folder name (the folder is `/`).
    pub fallback_name: &'a str,
    /// The paths that look like secrets and are named on purpose.
    pub allow: Vec<String>,
    /// The size of a block as a power of two, from 18 to 22 (256 KiB to 4 MiB). `None`: 20, 1 MiB.
    pub block_log2: Option<u8>,
    /// The epoch of the file key. It is 0 until a proxy is taken out of a network: the epoch of the network then goes up, and a
    /// proxy that is out cannot read a file of the new epoch.
    pub epoch: u32,
    /// Seconds since 1970 now.
    pub now: u64,
    /// Who made the file (`azproxy 0.1.0`): written into the file.
    pub generator: &'a str,
}

/// What was made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packaged {
    pub files: usize,
    pub bytes: u64,
    pub version: u64,
    pub site_id: [u8; 16],
    pub root: [u8; 32],
    /// The id of the publisher that signed it: a link to the page ends with `#pk=` and these digits.
    pub publisher: [u8; 32],
}

/// Packages `request.folder` for the proxy, signed and sealed with the keys of `owner`.
///
/// # Errors
///
/// `sdt-input-folder`, `sdt-folder-link`, `sdt-folder-kind` and `sdt-folder-name` for a folder that is not
/// one or holds what a page cannot hold, `sdt-input-declaration` for an app file (`.sdt-app.json`) that says
/// what cannot be built, `sdt-reject-closure`, `sdt-reject-runtime` and `sdt-reject-requires` for an app whose
/// shell or runtimes do not fit its files, `sdt-too-large` for a cap that is passed (the sentence names the
/// setting), `sdt-secret-name` for a path that looks like a secret and is not named, `sdt-input-name` for a
/// name that is not from 1 to 256 bytes, `sdt-io` for the disk.
pub fn package(request: &Request<'_>, owner: &OwnerKeys, limits: &Limits, rng: &mut dyn Rng) -> Result<Packaged> {
    check_proxies(&request.proxies, owner.suite)?;
    let inputs = folder::inputs(request.folder, limits)?;
    let declared = folder::declaration(request.folder)?;
    let name = request.name.map(str::to_string).or_else(|| request.folder.file_name().map(|name| name.to_string_lossy().to_string())).filter(|name| !name.is_empty()).unwrap_or_else(|| request.fallback_name.to_string());
    let mut container_id = [0u8; 16];
    rng.fill(&mut container_id).map_err(|_| SdtError::input("sdt-rng", "the random source failed"))?;
    let version = request.version.unwrap_or(request.now);
    let mut build = Build::new(owner.suite, &name, request.site_id, container_id, version, request.now);
    build.generator = request.generator.to_string();
    build.recipients = request.proxies.iter().map(|public| Recipient { public: public.clone(), for_bridge: true }).chain([Recipient { public: owner.slot_public(), for_bridge: false }]).collect();
    build.epoch = request.epoch;
    build.allow = request.allow.clone();
    build.declared = declared;
    if let Some(block_log2) = request.block_log2 {
        build.block_log2 = block_log2;
    }
    let part = part_of(request.out);
    let io = |path: &Path, error: &std::io::Error| SdtError::io(format!("{}: {error}", path.display()));
    let written = (|| {
        let mut file = fs::OpenOptions::new().write(true).create(true).truncate(true).open(&part).map_err(|error| io(&part, &error))?;
        let secrets = Keys { root: &owner.root, signer: Some(&*owner.signing_seed) };
        let written = write(&mut file, &build, &secrets, &inputs, limits, rng)?;
        file.sync_all().map_err(|error| io(&part, &error))?;
        fs::rename(&part, request.out).map_err(|error| io(request.out, &error))?;
        Ok::<_, SdtError>(written)
    })();
    match written {
        Ok(written) => Ok(Packaged { files: written.files, bytes: written.size_total, version: written.version, site_id: written.site_id, root: written.root, publisher: owner.publisher() }),
        Err(error) => {
            let _ = fs::remove_file(&part);
            Err(error)
        }
    }
}

/// The proxies a file is sealed to: from 1 to [`MAX_FILE_PROXIES`], none twice, each with a key of `suite`, the suite of the
/// owner's keys. A key of another suite is a proxy that was installed under another suite than the owner's keys: the sentence
/// says so, and nothing is sealed to a key that is not read as the suite says.
fn check_proxies(proxies: &[Vec<u8>], suite: Suite) -> Result<()> {
    if proxies.is_empty() || proxies.len() > MAX_FILE_PROXIES {
        return Err(SdtError::input(
            "sdt-input-proxies",
            format!("a file is sealed to from 1 to {MAX_FILE_PROXIES} proxies (it has {MAX_SLOTS} key slots and one is the owner's), this request names {}", proxies.len()),
        ));
    }
    if let Some(at) = proxies.iter().position(|key| key.len() != suite.slot_public_bytes()) {
        let found = Suite::of_public_len(proxies[at].len()).map_or_else(|| "no suite this build knows".to_string(), |other| format!("suite {}", other.id()));
        return Err(SdtError::input(
            "sdt-input-proxies",
            format!("the key of proxy {} is a key of {found}, and the keys of the owner are of suite {}: install the proxy again, or make the owner's keys again, so that both are of one suite", at + 1, suite.id()),
        ));
    }
    for (index, key) in proxies.iter().enumerate() {
        if proxies[..index].contains(key) {
            return Err(SdtError::input("sdt-input-proxies", "two proxies of the request have the same key"));
        }
    }
    Ok(())
}

/// The file the bytes go to first, next to the place: hidden, and named for this process.
fn part_of(out: &Path) -> PathBuf {
    let name = out.file_name().map_or_else(|| "page".to_string(), |name| name.to_string_lossy().to_string());
    out.with_file_name(format!(".{name}.part-{}", std::process::id()))
}

#[cfg(test)]
#[path = "package_test.rs"]
mod tests;
