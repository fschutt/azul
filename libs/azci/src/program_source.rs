//! The program of azci for another machine: the file beside this program or in `<store>/binaries`, else the one of the newest release.
//!
//! A release is what the install scripts take: `<source>/azci/manifest` with `manifest.sig`, signed by the release key, and the files that
//! its `file` lines name. The manifest that was checked last stays in `<store>/binaries/release` with the programs that were fetched, so
//! that a list of machines can say whether a newer release is there without a question on the network, and so that a source that was taken
//! over cannot bring back an older release: a serial below the kept one is refused.
//!
//! A fetched program needs no `.release` record of its own: the kept manifest names its size and its SHA-256 (`update_record`).

use std::{
    fs,
    path::{Path, PathBuf},
};

use azul_crypto::sig::VerifyKeys;

use crate::{cache_trust, fsio, https, node, private, runtime, update, update::Program, update_record};

/// The source of the install scripts when [`SOURCE_VARIABLE`] is not set.
pub static DEFAULT_SOURCE: &str = "https://tools.azlin.io/install";
/// The variable that names another source, as for the install scripts: `https://...`, or a folder with an absolute path.
pub static SOURCE_VARIABLE: &str = "AZLIN_INSTALL_SOURCE";
/// The oldest manifest that is taken, in days, and how far ahead of this clock it may be, in seconds: the limits of the install scripts.
const MOST_AGE_DAYS: u64 = 400;
const MOST_AHEAD_S: u64 = 2 * 86_400;
/// A manifest is a few lines.
const MOST_MANIFEST_BYTES: usize = 64 << 10;
/// The most `file` lines that are read.
const MOST_FILES: usize = 64;
/// How long the manifest and a program may take, in seconds.
const MANIFEST_S: u64 = 10;
const PROGRAM_S: u64 = 600;

/// Whether an update would change a machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MachineUpdate {
    Current,
    /// The version of the newest release; of a program that a person put here the start of its sha384.
    Available(String),
    /// Another build than the newest release (its version), and nothing says that the release is the newer one.
    Other(String),
    /// The machine never said its version, or no release was seen here.
    Unknown,
}

/// Where the programs come from.
pub struct Source<'a> {
    /// `https://...`, or a folder with an absolute path (`file://` taken off).
    pub base: String,
    /// The folder of the store.
    pub store_root: &'a Path,
    /// The release key of this build, or why there is none.
    pub release: Result<VerifyKeys, String>,
    /// Seconds since 1970.
    pub now_s: u64,
}

impl<'a> Source<'a> {
    /// The source of the install scripts, the release key `release_key` (none: the one of this build).
    pub fn new(store_root: &'a Path, release_key: Option<&str>, get: &dyn Fn(&str) -> Option<String>) -> Source<'a> {
        Source {
            base: get(SOURCE_VARIABLE).filter(|base| !base.is_empty()).unwrap_or_else(|| DEFAULT_SOURCE.to_string()),
            store_root,
            release: release_of(release_key),
            now_s: crate::clock::now_ms() / 1000,
        }
    }

    /// The same with the variables of this process.
    pub fn of_this_computer(store_root: &'a Path) -> Source<'a> {
        Source::new(store_root, None, &|name| std::env::var(name).ok())
    }
}

/// The release key `hex`, else the one of this build.
pub fn release_of(hex: Option<&str>) -> Result<VerifyKeys, String> {
    match hex {
        Some(hex) => cache_trust::release_key_from(Some(hex)),
        None => cache_trust::release_key(),
    }
}

/// One file of a release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// `linux`, `macos` or `windows`.
    pub os: &'static str,
    /// `x86_64` or `aarch64`.
    pub arch: &'static str,
    /// The processor level it needs, empty when the manifest names none.
    pub level: String,
    pub name: String,
    pub sha256: String,
    pub bytes: u64,
}

/// A release: a manifest that was checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Newest {
    /// The version, as `azci --version` of its programs says it.
    pub version: String,
    pub serial: u128,
    /// Seconds since 1970.
    pub issued: u64,
    pub files: Vec<Listed>,
}

impl Newest {
    /// The file for a machine: of several processor levels the lowest, which runs on each of them.
    pub fn file(&self, os: &str, arch: &str) -> Option<&Listed> {
        self.files.iter().filter(|f| f.os == os && f.arch == arch).min_by(|a, b| a.level.cmp(&b.level))
    }

    /// The files for this machine, the best first: the ones of the processor levels in `runs` (the best first) and then the one for every
    /// processor. A machine that tells no level it runs gets the lowest one, and the run of the file shows whether it fits.
    #[cfg(feature = "mesh")]
    pub fn files_for(&self, os: &str, arch: &str, runs: &[&str]) -> Vec<&Listed> {
        let of = |level: &str| self.files.iter().find(|f| f.os == os && f.arch == arch && f.level == level);
        let best: Vec<&Listed> = runs.iter().copied().filter(|level| !level.is_empty()).chain([""]).filter_map(of).collect();
        if best.is_empty() { self.file(os, arch).into_iter().collect() } else { best }
    }
}

/// The system and the processor of a platform of the manifest.
fn platform(word: &str) -> Option<(&'static str, &'static str)> {
    match word {
        "x86_64-linux" => Some(("linux", "x86_64")),
        "aarch64-linux" => Some(("linux", "aarch64")),
        "x86_64-macos" => Some(("macos", "x86_64")),
        "aarch64-macos" => Some(("macos", "aarch64")),
        "x86_64-windows" => Some(("windows", "x86_64")),
        "aarch64-windows" => Some(("windows", "aarch64")),
        _ => None,
    }
}

/// Letters, digits and `. _ + -`: a word that can be shown and used as a file name.
fn plain(word: &str) -> bool {
    !word.is_empty() && word.len() <= 80 && !word.starts_with('.') && word.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
}

/// Reads a manifest whose signature was checked. The checks are the ones of the install scripts.
pub fn parse(manifest: &[u8], now_s: u64) -> Result<Newest, String> {
    let text = std::str::from_utf8(manifest).map_err(|_| "the manifest of azci is not text")?;
    let mut lines = text.lines();
    if !matches!(lines.next(), Some("azlin-install-manifest 1" | "azlin-install-manifest 2")) {
        return Err("the manifest of azci does not start with azlin-install-manifest 1 or 2".to_string());
    }
    let value = |word: &str| text.lines().find_map(|line| line.strip_prefix(word)?.strip_prefix(' '));
    if value("program") != Some("azci") {
        return Err("the manifest is not the one of azci".to_string());
    }
    let version = value("version").filter(|v| plain(v)).ok_or("the manifest of azci has no version")?.to_string();
    let serial = value("serial").filter(|v| v.len() <= 20 && v.bytes().all(|b| b.is_ascii_digit())).and_then(|v| v.parse::<u128>().ok()).ok_or("the manifest of azci has no serial")?;
    let issued = value("issued").filter(|v| v.len() <= 12).and_then(|v| v.parse::<u64>().ok()).ok_or("the manifest of azci does not say when it was made")?;
    if issued > now_s.saturating_add(MOST_AHEAD_S) {
        return Err("the manifest of azci is from the future: check the date and the time of this computer".to_string());
    }
    let days = now_s.saturating_sub(issued) / 86_400;
    if days > MOST_AGE_DAYS {
        return Err(format!("the manifest of azci was made {days} days ago (at most {MOST_AGE_DAYS})"));
    }
    let mut files: Vec<Listed> = Vec::new();
    for line in lines.filter(|line| line.starts_with("file ")).take(MOST_FILES) {
        let words: Vec<&str> = line.split(' ').collect();
        let (on, name, sha256, bytes, level) = match words[..] {
            ["file", on, name, sha256, bytes] => (on, name, sha256, bytes, ""),
            ["file", on, name, sha256, bytes, level] => (on, name, sha256, bytes, level),
            _ => return Err(format!("a file line of the manifest of azci has {} words", words.len())),
        };
        let Some((os, arch)) = platform(on) else { continue };
        let digest = sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        let bytes = bytes.parse::<u64>().ok().filter(|n| (1..=update::MOST_PROGRAM_BYTES).contains(n));
        let (true, Some(bytes), true) = (digest && plain(name), bytes, level.is_empty() || plain(level)) else {
            return Err(format!("the line for {on} of the manifest of azci is damaged"));
        };
        if files.iter().any(|f| (f.os, f.arch, f.level.as_str()) == (os, arch, level)) {
            return Err(format!("the manifest of azci lists {on} {level} twice"));
        }
        files.push(Listed { os, arch, level: level.to_string(), name: name.to_string(), sha256: sha256.to_string(), bytes });
    }
    Ok(Newest { version, serial, issued, files })
}

/// The folder of the last manifest and of the programs that were fetched.
fn release_dir(store_root: &Path) -> PathBuf {
    store_root.join("binaries").join("release")
}

/// Where a file of a release is kept.
pub(crate) fn place_of(store_root: &Path, file: &Listed) -> PathBuf {
    release_dir(store_root).join(&file.name)
}

/// The manifest in `folder` when the release key signed it.
fn signed_in(folder: &Path, release: &VerifyKeys, now_s: u64) -> Result<Newest, String> {
    let manifest = fsio::read_capped(&folder.join("manifest"), MOST_MANIFEST_BYTES)?;
    let signature = fsio::read_capped(&folder.join("manifest.sig"), cache_trust::MOST_SIG_BYTES)?;
    cache_trust::verify_release_text(cache_trust::SignedText::ManifestOfAzci, &manifest, &signature, release, MOST_MANIFEST_BYTES)?;
    parse(&manifest, now_s)
}

/// The release that was seen last, from the disk. Nothing is asked on the network.
pub fn kept(store_root: &Path, release: &VerifyKeys, now_s: u64) -> Option<Newest> {
    signed_in(&release_dir(store_root), release, now_s).ok()
}

/// Whether the manifest in `folder` names `program`.
pub(crate) fn names(folder: &Path, program: &Program, release: &VerifyKeys, now_s: u64) -> Result<(), String> {
    let newest = signed_in(folder, release, now_s)?;
    if is_of(&newest, program)? { Ok(()) } else { Err(format!("{}: the release {} has no such file", program.file.display(), newest.version)) }
}

/// Whether the newest release of the source names `program`. The source is asked, and nothing is kept.
pub(crate) fn newest_names(source: &Source, program: &Program) -> Result<(), String> {
    let newest = signed_there(source)?.newest;
    if is_of(&newest, program)? { Ok(()) } else { Err(format!("the newest release, azci {}, has no such file", newest.version)) }
}

/// Whether `program` is a file of a release: its system, its processor, its size and its SHA-256.
fn is_of(newest: &Newest, program: &Program) -> Result<bool, String> {
    let sha256 = runtime::sha256(&program.file)?;
    Ok(newest.files.iter().any(|f| f.os == program.os && f.arch == program.arch && f.bytes == program.bytes && f.sha256 == sha256))
}

/// The version of the release that `program` was fetched with; none for a program that a person put somewhere. The manifest beside it was
/// checked with the program ([`names`]).
pub(crate) fn release_of_program(program: &Path) -> Option<String> {
    let folder = program.parent().filter(|folder| folder.ends_with("binaries/release"))?;
    let manifest = fsio::read_capped(&folder.join("manifest"), MOST_MANIFEST_BYTES).ok()?;
    let version = std::str::from_utf8(&manifest).ok()?.lines().find_map(|line| line.strip_prefix("version "))?;
    plain(version).then(|| version.to_string())
}

/// Why the azci of a machine stays when a release would replace it: the release is not newer, or nothing says that it is. A program that
/// a person names (`--binary`, a file beside azci) always goes.
pub(crate) fn stays(have: &str, program: &Path) -> Option<String> {
    let release = release_of_program(program)?;
    let keep = !have.is_empty() && have != release && !update::newer(&release, have);
    keep.then(|| format!("it runs azci {have}, and the newest release {release} is not known to be newer"))
}

/// The bytes at `path` under the source, at most `most`.
fn read(source: &Source, path: &str, most: u64, seconds: u64) -> Result<Vec<u8>, String> {
    let base = source.base.trim_end_matches('/');
    if base.starts_with("https://") {
        let url = format!("{base}/{path}");
        let reply = https::send(&https::Call { method: "GET", url: &url, headers: &[], body: None, seconds, most, redirects: 0 }).map_err(|why| format!("{url} cannot be reached: {why}"))?;
        return if reply.status == 200 { Ok(reply.body) } else { Err(format!("{url} answered {}", reply.status)) };
    }
    let folder = Path::new(base.strip_prefix("file://").unwrap_or(base));
    if !folder.is_absolute() {
        return Err(format!("{base} is neither an https address nor a folder with an absolute path ({SOURCE_VARIABLE})"));
    }
    fsio::read_capped(&folder.join(path), usize::try_from(most).unwrap_or(usize::MAX))
}

/// The newest release as the source has it: checked, with the bytes of its two files.
struct SignedThere {
    manifest: Vec<u8>,
    signature: Vec<u8>,
    newest: Newest,
}

fn signed_there(source: &Source) -> Result<SignedThere, String> {
    let release = source.release.as_ref().map_err(Clone::clone)?;
    let manifest = read(source, "azci/manifest", MOST_MANIFEST_BYTES as u64, MANIFEST_S)?;
    let signature = read(source, "azci/manifest.sig", cache_trust::MOST_SIG_BYTES as u64, MANIFEST_S)?;
    cache_trust::verify_release_text(cache_trust::SignedText::ManifestOfAzci, &manifest, &signature, release, MOST_MANIFEST_BYTES)?;
    let newest = parse(&manifest, source.now_s)?;
    Ok(SignedThere { manifest, signature, newest })
}

/// Asks the source for the newest release and keeps its manifest.
pub fn look(source: &Source) -> Result<Newest, String> {
    let release = source.release.as_ref().map_err(Clone::clone)?;
    let SignedThere { manifest, signature, newest } = signed_there(source)?;
    let folder = release_dir(source.store_root);
    private::make_folder(&folder).map_err(|e| fsio::io_error(&folder, &e))?;
    let file = folder.join("manifest");
    fsio::locked(&file, || {
        // the age of the kept one does not matter here: it was good when it was kept
        let before = fsio::read_capped(&file, MOST_MANIFEST_BYTES).ok().filter(|bytes| {
            let signature = fsio::read_capped(&folder.join("manifest.sig"), cache_trust::MOST_SIG_BYTES).unwrap_or_default();
            cache_trust::verify_release_text(cache_trust::SignedText::ManifestOfAzci, bytes, &signature, release, MOST_MANIFEST_BYTES).is_ok()
        });
        if let Some(have) = before.as_deref().and_then(serial_in) {
            if newest.serial < have {
                return Err(format!("the manifest of azci has the serial {}, and {have} was seen before: it is refused", newest.serial));
            }
        }
        if before.as_deref() != Some(manifest.as_slice()) {
            fsio::write_whole(&folder.join("manifest.sig"), &signature)?;
            fsio::write_whole(&file, &manifest)?;
        }
        Ok(())
    })?;
    Ok(newest)
}

/// The manifest of the newest release as text, after [`look`] checked it.
#[cfg(feature = "mesh")]
pub(crate) fn text_of_newest(source: &Source) -> Result<String, String> {
    let newest = look(source)?;
    // read again and checked again: another process may have replaced it since
    let folder = release_dir(source.store_root);
    let manifest = fsio::read_capped(&folder.join("manifest"), MOST_MANIFEST_BYTES)?;
    let signature = fsio::read_capped(&folder.join("manifest.sig"), cache_trust::MOST_SIG_BYTES)?;
    cache_trust::verify_release_text(cache_trust::SignedText::ManifestOfAzci, &manifest, &signature, source.release.as_ref().map_err(Clone::clone)?, MOST_MANIFEST_BYTES)?;
    if serial_in(&manifest).is_none_or(|serial| serial < newest.serial) {
        return Err("the manifest of azci went back while it was read".to_string());
    }
    String::from_utf8(manifest).map_err(|_| "the manifest of azci is not text".to_string())
}

fn serial_in(manifest: &[u8]) -> Option<u128> {
    std::str::from_utf8(manifest).ok()?.lines().find_map(|line| line.strip_prefix("serial "))?.parse().ok()
}

/// The program for a machine that a person put here: `azci-<target>` in `beside`, then in `<store>/binaries`.
pub fn here(store_root: &Path, beside: Option<&Path>, os: &str, arch: &str) -> Option<PathBuf> {
    let name = node::program_name(os, arch);
    beside.into_iter().map(|dir| dir.join(&name)).chain([store_root.join("binaries").join(&name)]).find(|p| p.is_file())
}

/// The program for a machine, checked against the release key: the one that is here, else the one of the newest release, fetched once.
/// When the source cannot be reached, the program that was fetched before is taken.
pub fn program(source: &Source, beside: Option<&Path>, os: &str, arch: &str) -> Result<Program, String> {
    let program = checked(&found(source, beside, os, arch)?, os, arch)?;
    update_record::check_with(&program, source.release.clone())?;
    Ok(program)
}

/// The file of [`program`], fetched when none is here. It is not checked against the release key yet when a person put it here.
pub fn found(source: &Source, beside: Option<&Path>, os: &str, arch: &str) -> Result<PathBuf, String> {
    here(source.store_root, beside, os, arch).map_or_else(|| fetched(source, os, arch), Ok)
}

/// The program in `file`, when it is one for this system and processor.
pub fn checked(file: &Path, os: &str, arch: &str) -> Result<Program, String> {
    let program = Program::read(file, &crate::replicate::sha384_of)?;
    if program.os != os || program.arch != arch {
        return Err(format!("{} is for {} {}, the node is {os} {arch}", file.display(), program.os, program.arch));
    }
    Ok(program)
}

fn fetched(source: &Source, os: &str, arch: &str) -> Result<PathBuf, String> {
    let folder = release_dir(source.store_root);
    let newest = match look(source) {
        Ok(newest) => newest,
        Err(why) => {
            let release = source.release.as_ref().map_err(Clone::clone)?;
            let before = kept(source.store_root, release, source.now_s);
            let have = before.as_ref().and_then(|n| n.file(os, arch)).filter(|f| is_kept(&folder, f));
            return have.map(|f| folder.join(&f.name)).ok_or(why);
        }
    };
    let file = newest.file(os, arch).ok_or_else(|| format!("azci {} has no program for {os} {arch}", newest.version))?;
    fetch(source, &newest, file)
}

/// The path of `file`, one of the release `newest`: the one that was kept, or fetched now and checked.
pub(crate) fn fetch(source: &Source, newest: &Newest, file: &Listed) -> Result<PathBuf, String> {
    let folder = release_dir(source.store_root);
    let place = place_of(source.store_root, file);
    if !is_kept(&folder, file) {
        let bytes = read(source, &format!("azci/{}", file.name), file.bytes, PROGRAM_S)?;
        // under a name of its own until its digest is the one of the manifest
        let part = folder.join(format!(".{}.{}.part", file.name, std::process::id()));
        fsio::write_whole(&part, &bytes)?;
        let sha256 = runtime::sha256(&part);
        if bytes.len() as u64 != file.bytes || sha256.as_deref() != Ok(file.sha256.as_str()) {
            let _ = fs::remove_file(&part);
            return Err(format!("{} is not the file that the release {} names: it is not used", file.name, newest.version));
        }
        fs::rename(&part, &place).map_err(|e| fsio::io_error(&place, &e))?;
    }
    Ok(place)
}

fn is_kept(folder: &Path, file: &Listed) -> bool {
    let place = folder.join(&file.name);
    fs::metadata(&place).is_ok_and(|m| m.is_file() && m.len() == file.bytes) && runtime::sha256(&place).as_deref() == Ok(file.sha256.as_str())
}

/// Whether an update would change a machine: against the program that [`program`] would send, without a question on the network.
pub fn state_of(seen: &update::Seen, os: &str, arch: &str, store_root: &Path, beside: Option<&Path>, release: Option<&VerifyKeys>, newest: Option<&Newest>) -> MachineUpdate {
    let have = &seen.reported;
    if have.azci.is_empty() {
        return MachineUpdate::Unknown;
    }
    if let Some(file) = here(store_root, beside, os, arch) {
        return match release.and_then(|keys| update_record::sha384_in(&file, keys)) {
            Some(sha384) if sha384 == have.sha384 => MachineUpdate::Current,
            Some(sha384) => MachineUpdate::Available(sha384[..12].to_string()),
            None => MachineUpdate::Unknown,
        };
    }
    match newest.filter(|n| n.file(os, arch).is_some()) {
        None => MachineUpdate::Unknown,
        Some(n) if n.version == have.azci || update::newer(&have.azci, &n.version) => MachineUpdate::Current,
        Some(n) if update::newer(&n.version, &have.azci) => MachineUpdate::Available(n.version.clone()),
        Some(n) => MachineUpdate::Other(n.version.clone()),
    }
}

#[cfg(test)]
#[path = "program_source_test.rs"]
mod tests;
