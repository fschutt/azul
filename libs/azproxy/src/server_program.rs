//! The program for a server, fetched from the signed manifest of the release when none is beside this program.
//!
//! `install` copies `azproxy-<triple>` (a static musl build) to the server. When the folder of this program has no such file,
//! this module fetches it from the same source as `install.sh`: `<source>/azproxy/manifest` and `manifest.sig`, signed by the
//! release key under the domain `azlin-install-manifest v1` (suite 3: Ed25519 and ML-DSA-87, both must verify), then the file
//! that the line `file server-<arch>-linux NAME SHA256 SIZE` names, checked for its size and its SHA-256. The checks are those of
//! `install.sh`: the program is `azproxy`, the manifest was issued at most 400 days ago and at most two days ahead, a file name is
//! a plain name. The program is kept in `<home>/programs/azproxy-<triple>` (mode 0755) and taken from there while the manifest
//! names the same SHA-256.
//!
//! The source is `https://...` or a folder with an absolute path (`file://` taken off), as `AZLIN_INSTALL_SOURCE` is for the
//! install scripts. The release key is the one this build was made with (`AZPROXY_RELEASE_PUBLIC_KEY` at build time).

use std::path::{Path, PathBuf};

use azdrive_cli::{
    tools::{
        exit::{self, Failure},
        perm,
    },
    transport::UreqTransport,
};
use azlin_sdt::{text::hex, Suite};
use azul_crypto::{
    registry::SUITE_STRONG_1024,
    sig::{verify, SigSet, Verdict, VerifyKeys},
    Policy,
};
use azul_storage::{CallLimits, HttpCall, Method, Transport};

use crate::package::browser::KIT_MAX_BYTES;

/// The domain that the release key signs a manifest under (`azlin_sign`, `azlin_verify`).
pub const DOMAIN: &str = "azlin-install-manifest v1";

/// The source of the install scripts when `AZLIN_INSTALL_SOURCE` is not set.
pub static DEFAULT_SOURCE: &str = "https://tools.azlin.io/install";

/// The variable that names another source, as for the install scripts.
pub static SOURCE_VARIABLE: &str = "AZLIN_INSTALL_SOURCE";

/// The public key of the release (5,248 hex digits), when this build was made with one.
pub static RELEASE_KEY: Option<&str> = option_env!("AZPROXY_RELEASE_PUBLIC_KEY");

/// The largest program that is read or sent, in bytes.
pub const BINARY_MAX: u64 = 256 * 1024 * 1024;

/// A manifest is a few lines.
pub const MANIFEST_MAX: u64 = 1 << 20;

/// The signature set of suite 3 is 4,765 bytes.
pub const SIGNATURE_MAX: u64 = 1 << 16;

/// The oldest manifest taken, in days (the limit of the install scripts).
pub const MAX_AGE_DAYS: u64 = 400;

/// How far ahead of this clock a manifest may be issued, in seconds (two days).
pub const AHEAD_SECONDS: u64 = 2 * 86_400;

/// Where the program for a server comes from when none is beside this program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerSource {
    /// `https://...` or a folder with an absolute path; it holds `azproxy/manifest`.
    pub base: String,
    /// The folder the fetched programs are kept in.
    pub cache: PathBuf,
    /// The public key of the release, as hex; none in a build without one.
    pub release: Option<String>,
    /// Seconds since 1970 now.
    pub now: u64,
}

/// The platform of a manifest line for the program of a server of `triple`.
#[must_use]
pub fn platform_of(triple: &str) -> Option<&'static str> {
    Part::Proxy.platform(triple)
}

/// A program of a server that the manifest of azproxy lists: the proxy and the app runner are one release.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Part {
    /// `azproxy`.
    Proxy,
    /// `azrun`, the app runner.
    Runner,
    /// The engine that runs the apps of the runner.
    Engine,
    /// The package with PHP, for the sites that name it: the same for every CPU.
    Php,
}

impl Part {
    /// The name of the program.
    #[must_use]
    pub const fn bin(self) -> &'static str {
        match self {
            Part::Proxy => "azproxy",
            Part::Runner => "azrun",
            Part::Engine => "wasmer",
            Part::Php => "php",
        }
    }

    /// The platform of its manifest line for a server of `triple`.
    #[must_use]
    pub fn platform(self, triple: &str) -> Option<&'static str> {
        match (self, triple) {
            (Part::Proxy, "x86_64-unknown-linux-musl") => Some("server-x86_64-linux"),
            (Part::Proxy, "aarch64-unknown-linux-musl") => Some("server-aarch64-linux"),
            (Part::Runner, "x86_64-unknown-linux-musl") => Some("runner-x86_64-linux"),
            (Part::Runner, "aarch64-unknown-linux-musl") => Some("runner-aarch64-linux"),
            (Part::Engine, "x86_64-unknown-linux-musl") => Some("engine-x86_64-linux"),
            (Part::Engine, "aarch64-unknown-linux-musl") => Some("engine-aarch64-linux"),
            (Part::Php, _) => Some("package-php"),
            _ => None,
        }
    }
}

/// The platform of the manifest line of `azlin-root`, the program that carries out the orders of a server's owner as root, for a server of `triple`.
///
/// It is no [`Part`]: azproxy neither starts nor updates it. An app brings it to a server, and there it compares itself with the digest that came along.
#[must_use]
pub fn root_platform(triple: &str) -> Option<&'static str> {
    match triple {
        "x86_64-unknown-linux-musl" => Some("root-x86_64-linux"),
        "aarch64-unknown-linux-musl" => Some("root-aarch64-linux"),
        _ => None,
    }
}

/// The platform of the manifest line for PHP in the browsers of visitors: it is no program of a server, and one file for every processor.
pub const PHP_FOR_BROWSERS: &str = "package-php-browser";

/// What this program can speak to a server of. A release says with the line `needs-client N` which level the program that
/// updates a server to it must have: it rises when a server reads a record, a package or a list that an older command line or an
/// older AzWorkspace cannot write.
///
/// 1: the update with a rollback; the lines `peer-port` of the proxy list and of the records, `[relay]` in a package.
pub const CLIENT_LEVEL: u32 = 1;

/// The triples of the servers a release has programs for.
pub static TRIPLES: [&str; 2] = ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"];

/// The release that a source offers: its manifest, checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// The version, as the manifest writes it.
    pub version: String,
    /// The serial: higher with every release.
    pub serial: u128,
    /// When the manifest was made, in seconds since 1970.
    pub issued: u64,
    /// The least [`CLIENT_LEVEL`] of a program that brings a server to this release (0: any).
    pub needs_client: u32,
    /// The newest AzWorkspace that goes with the release, when the manifest names one (the line `azworkspace VERSION`).
    pub workspace: Option<String>,
    files: Vec<(Part, &'static str, Listed)>,
    /// `azlin-root` for each processor that the release has it for.
    root: Vec<(&'static str, Listed)>,
    /// PHP for the browsers of visitors, when the release has it.
    php_for_browsers: Option<Listed>,
}

impl Release {
    /// Whether this program is too old to bring a server to the release.
    #[must_use]
    pub fn needs_newer(&self) -> bool {
        self.needs_client > CLIENT_LEVEL
    }

    /// Refuses a release that this program is too old for.
    ///
    /// # Errors
    ///
    /// (2, `needs-newer`) as [`Release::needs_newer`].
    pub fn usable(&self) -> Result<(), Failure> {
        if self.needs_newer() {
            return Err(refused("needs-newer", format!("the release {} needs a newer azproxy on this computer: update this program first", self.version)));
        }
        Ok(())
    }

    /// The file of `part` for a server of `triple`, when the release has one.
    #[must_use]
    pub fn file(&self, part: Part, triple: &str) -> Option<&Listed> {
        self.files.iter().find(|(have, on, _)| *have == part && *on == triple).map(|(_, _, file)| file)
    }

    /// The files of `parts` that the release does not have for a server of `triple`, by the names of the manifest.
    #[must_use]
    pub fn lacks(&self, parts: &[Part], triple: &str) -> Vec<&'static str> {
        parts.iter().filter(|part| self.file(**part, triple).is_none()).filter_map(|part| part.platform(triple)).collect()
    }

    /// Refuses a release that lacks one of `parts` for a server of `triple`, with the name of each file. Asked before the first file is fetched and
    /// before anything is changed on a server.
    ///
    /// # Errors
    ///
    /// (2, `no-server-build`) with the names.
    pub fn has_all(&self, parts: &[Part], triple: &str) -> Result<(), Failure> {
        let lacks = self.lacks(parts, triple);
        if lacks.is_empty() {
            return Ok(());
        }
        Err(refused("no-server-build", self.lacks_text(&lacks, triple)))
    }

    /// The sentence for files that the release lacks.
    #[must_use]
    pub fn lacks_text(&self, lacks: &[&str], triple: &str) -> String {
        format!("the release {} has no file {} (a server with the processor {}). Nothing was changed on the server", self.version, lacks.join(", "), triple.split('-').next().unwrap_or(triple))
    }
}

/// The file of a manifest for one platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub sha256: String,
    pub size: u64,
}

fn refused(code: &str, message: String) -> Failure {
    Failure::new(exit::REFUSED, code, message)
}

fn bad(message: impl Into<String>) -> Failure {
    Failure::config("manifest", message.into())
}

/// The release key of this build, or why there is none.
///
/// # Errors
///
/// No key, or one that is no suite 3 bundle.
pub fn release_keys(release: Option<&str>) -> Result<VerifyKeys, Failure> {
    let text = release.map(str::trim).filter(|text| !text.is_empty()).ok_or_else(|| refused("no-release-key", "this build of azproxy holds no release key, so it fetches no program for a server".to_string()))?;
    if text.len() > 16_384 || text.len() % 2 != 0 {
        return Err(bad("the release key of this build is no key"));
    }
    let bytes = (0..text.len()).step_by(2).map(|at| u8::from_str_radix(text.get(at..at + 2).unwrap_or("x"), 16)).collect::<Result<Vec<u8>, _>>().map_err(|_| bad("the release key of this build is not hex"))?;
    VerifyKeys::from_bytes(SUITE_STRONG_1024, &bytes).map_err(|error| bad(format!("the release key of this build is not a suite 3 key: {error:?}")))
}

/// Whether `signature` is a good signature of the release under suite 3 over `manifest`.
///
/// # Errors
///
/// A failure (78) that says why it is not.
pub fn check_signature(release: &VerifyKeys, manifest: &[u8], signature: &[u8]) -> Result<(), Failure> {
    let policy = Policy::strongest();
    let set = SigSet::from_bytes(signature, &policy.limits).map_err(|error| bad(format!("the signature of the manifest is not a signature set: {error:?}")))?;
    if set.suite != SUITE_STRONG_1024 {
        return Err(bad(format!("the manifest is signed under suite {}, the release key is suite 3", set.suite.0)));
    }
    match verify(&policy, release, DOMAIN, manifest, &set) {
        Verdict::Verified(verified) if verified.suite == SUITE_STRONG_1024 && verified.post_quantum => Ok(()),
        Verdict::Verified(_) => Err(bad("the manifest verified, but not under the post-quantum suite 3")),
        Verdict::Unverified(failure) => Err(bad(format!("the manifest is not signed by the release key: {:?}", failure.reason))),
    }
}

/// The file the manifest lists for `platform`, after the checks of the install scripts.
///
/// # Errors
///
/// A failure (78) for a manifest that is not one of azproxy, too old, from the future, or with a file line that is not
/// well formed; (2) when it lists no file for the platform.
pub fn listed(manifest: &str, platform: &str, now: u64) -> Result<Listed, Failure> {
    let mut lines = manifest.lines();
    match lines.next() {
        Some("azlin-install-manifest 1" | "azlin-install-manifest 2") => {}
        _ => return Err(bad("the manifest does not start with azlin-install-manifest 1 or 2")),
    }
    let (mut program, mut issued, mut found) = (None, None, Vec::new());
    for line in lines {
        let words: Vec<&str> = line.split(' ').collect();
        match words.as_slice() {
            ["program", name] => program = Some(*name),
            ["issued", seconds] => issued = Some(seconds.parse::<u64>().ok().filter(|_| seconds.len() <= 12).ok_or_else(|| bad("the issued line of the manifest is no time"))?),
            ["file", on, rest @ ..] if *on == platform => found.push(rest.to_vec()),
            _ => {}
        }
    }
    if program != Some("azproxy") {
        return Err(bad("the manifest is not the one of azproxy"));
    }
    let issued = issued.ok_or_else(|| bad("the manifest has no issued line"))?;
    if issued > now.saturating_add(AHEAD_SECONDS) {
        return Err(bad("the manifest is issued in the future: check the date and time of this computer"));
    }
    let days = now.saturating_sub(issued) / 86_400;
    if days > MAX_AGE_DAYS {
        return Err(bad(format!("the manifest was issued {days} days ago, over the limit of {MAX_AGE_DAYS} days")));
    }
    let words = match found.as_slice() {
        [] => return Err(refused("no-server-build", format!("the manifest of azproxy lists no program for {platform} yet"))),
        [one] => one,
        _ => return Err(bad(format!("the manifest lists {platform} more than once"))),
    };
    let [name, sha256, size] = words.as_slice() else {
        return Err(bad(format!("the file line for {platform} has {} words after the platform", words.len())));
    };
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.starts_with('.') {
        return Err(bad(format!("the manifest names a file that is not a plain name: {name}")));
    }
    if sha256.len() != 64 || !sha256.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) {
        return Err(bad(format!("the SHA-256 of {name} is not 64 lower-case hex digits")));
    }
    let size = size.parse::<u64>().ok().filter(|size| *size > 0 && *size <= BINARY_MAX).ok_or_else(|| bad(format!("the size of {name} is not a number from 1 to {BINARY_MAX}")))?;
    Ok(Listed { name: (*name).to_string(), sha256: (*sha256).to_string(), size })
}

/// Reads `path` under the source: an https address, or a folder with an absolute path.
fn read(base: &str, path: &str, max: u64) -> Result<Vec<u8>, Failure> {
    let base = base.trim_end_matches('/');
    if base.starts_with("https://") {
        let url = format!("{base}/{path}");
        let call = HttpCall { method: Method::Get, url: url.clone(), headers: Vec::new(), body: Vec::new(), content_type: String::new(), limits: CallLimits::object(max) };
        let reply = UreqTransport::new().send(&call).map_err(|why| Failure::new(exit::TRY_LATER, "source-unreachable", format!("{url} cannot be reached: {why}")))?;
        if reply.status != 200 {
            return Err(Failure::new(exit::TRY_LATER, "source-unreachable", format!("{url} answered {}", reply.status)));
        }
        if reply.body.len() as u64 > max {
            return Err(bad(format!("{url} is larger than {max} bytes")));
        }
        return Ok(reply.body);
    }
    let folder = Path::new(base.strip_prefix("file://").unwrap_or(base));
    if !folder.is_absolute() {
        return Err(refused("bad-source", format!("{base} is neither an https address nor a folder with an absolute path")));
    }
    perm::read_capped(&folder.join(path), max)
}

/// The text of the manifest of the source, after its signature was checked.
fn signed_manifest(source: &ServerSource) -> Result<String, Failure> {
    let release = release_keys(source.release.as_deref())?;
    let manifest = read(&source.base, "azproxy/manifest", MANIFEST_MAX)?;
    let signature = read(&source.base, "azproxy/manifest.sig", SIGNATURE_MAX)?;
    check_signature(&release, &manifest, &signature)?;
    String::from_utf8(manifest).map_err(|_| bad("the manifest is not text"))
}

/// The one value of the line `word VALUE` of a manifest.
fn value_of<'a>(manifest: &'a str, word: &str) -> Option<&'a str> {
    manifest.lines().find_map(|line| line.strip_prefix(word)?.strip_prefix(' '))
}

/// Reads a manifest whose signature was checked.
///
/// # Errors
///
/// As [`listed`], and (78) for a version or a serial that is none.
pub fn parse_release(manifest: &str, now: u64) -> Result<Release, Failure> {
    let version = value_of(manifest, "version").filter(|text| !text.is_empty() && text.len() <= 80 && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))).ok_or_else(|| bad("the version line of the manifest is no version"))?;
    let serial = value_of(manifest, "serial").filter(|text| text.len() <= 20 && !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())).and_then(|text| text.parse::<u128>().ok()).ok_or_else(|| bad("the serial line of the manifest is no number"))?;
    let issued = value_of(manifest, "issued").and_then(|text| text.parse::<u64>().ok()).unwrap_or_default();
    let plain = |text: &&str| !text.is_empty() && text.len() <= 80 && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b));
    // a line that is there and no number is a level this program does not know: too high
    let needs_client = value_of(manifest, "needs-client").map_or(0, |text| text.parse::<u32>().unwrap_or(u32::MAX));
    let workspace = value_of(manifest, "azworkspace").filter(plain).map(str::to_string);
    let mut files = Vec::new();
    for part in [Part::Proxy, Part::Runner, Part::Engine, Part::Php] {
        for triple in TRIPLES {
            let Some(platform) = part.platform(triple) else { continue };
            match listed(manifest, platform, now) {
                Ok(file) => files.push((part, triple, file)),
                Err(failure) if failure.code == "no-server-build" => {}
                Err(failure) => return Err(failure),
            }
        }
    }
    let mut root = Vec::new();
    for triple in TRIPLES {
        let Some(platform) = root_platform(triple) else { continue };
        match listed(manifest, platform, now) {
            Ok(file) => root.push((triple, file)),
            Err(failure) if failure.code == "no-server-build" => {}
            Err(failure) => return Err(failure),
        }
    }
    let php_for_browsers = match listed(manifest, PHP_FOR_BROWSERS, now) {
        Ok(file) => Some(file),
        Err(failure) if failure.code == "no-server-build" => None,
        Err(failure) => return Err(failure),
    };
    Ok(Release { version: version.to_string(), serial, issued, needs_client, workspace, files, root, php_for_browsers })
}

/// The newest release of the source. The highest serial seen is kept beside the programs, and a manifest with a lower one is
/// refused: a source that is taken over cannot bring back an old program.
///
/// # Errors
///
/// As [`fetch`], and (78, `manifest-older`) for a serial below one that was seen.
pub fn newest(source: &ServerSource) -> Result<Release, Failure> {
    newest_text(source).map(|(release, _)| release)
}

/// The same with the text of the manifest, whose lines `hole ...` say which versions have a hole.
///
/// # Errors
///
/// As [`newest`].
pub fn newest_text(source: &ServerSource) -> Result<(Release, String), Failure> {
    let text = signed_manifest(source)?;
    let release = parse_release(&text, source.now)?;
    let file = source.cache.join("azproxy.serial");
    let seen = perm::read_capped(&file, 64).ok().and_then(|bytes| String::from_utf8(bytes).ok()).and_then(|text| text.trim().parse::<u128>().ok()).unwrap_or(0);
    if release.serial < seen {
        return Err(Failure::config("manifest-older", format!("the manifest has the serial {}, and {seen} was seen before: it is refused", release.serial)));
    }
    if release.serial > seen {
        std::fs::create_dir_all(&source.cache).map_err(|error| Failure::io(&source.cache.display().to_string(), &error))?;
        perm::write_file(&file, format!("{}\n", release.serial).as_bytes(), 0o644, true)?;
    }
    Ok((release, text))
}

/// The program `part` of `release` for a server of `triple`: the kept one when it has the SHA-256 of the release, else fetched and
/// kept as `<cache>/<program>-<triple>`.
///
/// # Errors
///
/// As [`fetch`].
pub fn program(source: &ServerSource, release: &Release, part: Part, triple: &str) -> Result<PathBuf, Failure> {
    let file = release.file(part, triple).ok_or_else(|| refused("no-server-build", release.lacks_text(&[part.platform(triple).unwrap_or(part.bin())], triple)))?;
    keep(source, file, &format!("{}-{triple}", part.bin()))
}

/// The file with PHP for the browsers of visitors of the newest release: the kept one when the manifest names its SHA-256, else fetched and kept.
/// `None`: the release has none.
///
/// # Errors
///
/// As [`fetch`].
pub fn php_for_browsers(source: &ServerSource) -> Result<Option<Vec<u8>>, Failure> {
    let release = newest(source)?;
    release.usable()?;
    let Some(file) = &release.php_for_browsers else { return Ok(None) };
    if file.size > KIT_MAX_BYTES {
        return Err(bad(format!("{} has {} bytes, more than the runtime can have ({KIT_MAX_BYTES})", file.name, file.size)));
    }
    read_again(&keep(source, file, "php-browser")?, file).map(Some)
}

/// The bytes of `azlin-root` of the newest release for a server of `triple`: from the kept file when the manifest names its SHA-256, else fetched and
/// kept.
///
/// # Errors
///
/// As [`fetch`].
pub fn root_program(source: &ServerSource, triple: &str) -> Result<Vec<u8>, Failure> {
    let release = newest(source)?;
    release.usable()?;
    let listed = release.root.iter().find(|(on, _)| *on == triple).map(|(_, file)| file);
    let file = listed.ok_or_else(|| refused("no-server-build", release.lacks_text(&[root_platform(triple).unwrap_or("root")], triple)))?;
    read_again(&keep(source, file, &format!("azlin-root-{triple}"))?, file)
}

/// The kept file. It is read a second time, so it is compared a second time: every visitor, or root on a server, runs these bytes.
fn read_again(kept: &Path, file: &Listed) -> Result<Vec<u8>, Failure> {
    let bytes = perm::read_capped(kept, file.size)?;
    if hex(&Suite::V1.digest(&[&bytes])) != file.sha256 {
        return Err(refused("program-changed", format!("{} is not the file of the release any more", kept.display())));
    }
    Ok(bytes)
}

/// The program for a server of `triple`: the kept one when the manifest names its SHA-256, else fetched and kept. The manifest passes
/// the checks of [`newest`]: an install takes no release that an update refuses.
///
/// # Errors
///
/// (2) no release key in this build, a triple that has no server program, no program for it in the manifest, a release that needs a
/// newer program here (`needs-newer`); (75) the source cannot be reached; (78) a manifest or a program that fails a check, or a
/// manifest that is older than one that was seen (nothing is kept then); (74) the disk.
pub fn fetch(source: &ServerSource, triple: &str) -> Result<PathBuf, Failure> {
    let release = newest(source)?;
    release.usable()?;
    program(source, &release, Part::Proxy, triple)
}

/// The file `file` of the source, kept under `name` in the folder of the programs.
fn keep(source: &ServerSource, file: &Listed, name: &str) -> Result<PathBuf, Failure> {
    let kept = source.cache.join(name);
    if kept.is_file() {
        if let Ok(bytes) = perm::read_capped(&kept, BINARY_MAX) {
            if hex(&Suite::V1.digest(&[&bytes])) == file.sha256 {
                return Ok(kept);
            }
        }
    }
    let bytes = read(&source.base, &format!("azproxy/{}", file.name), file.size)?;
    if bytes.len() as u64 != file.size {
        return Err(bad(format!("{} has {} bytes, the manifest says {}", file.name, bytes.len(), file.size)));
    }
    let sha256 = hex(&Suite::V1.digest(&[&bytes]));
    if sha256 != file.sha256 {
        return Err(bad(format!("{} has the SHA-256 {sha256}, the manifest says {}", file.name, file.sha256)));
    }
    std::fs::create_dir_all(&source.cache).map_err(|error| Failure::io(&source.cache.display().to_string(), &error))?;
    perm::write_file(&kept, &bytes, 0o755, true)?;
    Ok(kept)
}

#[cfg(test)]
#[path = "server_program_test.rs"]
mod tests;
