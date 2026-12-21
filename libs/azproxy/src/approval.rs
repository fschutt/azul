//! The approval of a site: which builds an admin let on it.
//!
//! A signed record of the owner ([`crate::records::Body::Approval`]) names a site, the publisher and the root of the build the admin
//! read, and whether later builds of that publisher that ask for nothing new may follow. From then on the proxy takes a build of the site
//! only when
//!
//! 1. it is the approved build, by its root; or
//! 2. a signed rollout or preview record names it (the owner said so); or
//! 3. the record lets later builds follow, the build is signed by the approved publisher, it is newer than the approved one, and it asks
//!    for nothing that the approved build did not ask for ([`azlin_sdt::asks`]).
//!
//! Everything else is refused with a sentence that names what is new, whatever way the file came: a push, a link, a drive or a peer of the
//! network. A site without an approval works as before.
//!
//! The state is two files of the proxy, `control/approvals/HOST.txt` (what the record said) and `control/approvals/HOST.asks` (what the
//! approved build asks for, written from the verified file when it is taken). They lie outside the folder of the site, so an approval can
//! come before the first version. A file that is damaged stops the site from taking versions; it is never read as "no approval".
//!
//! The approval names the publisher, so a site that was pinned to another one moves to it: the owner of the proxy signed that.

use std::{fs, path::PathBuf};

use azdrive_cli::tools::{exit::Failure, perm};
use azlin_sdt::{
    asks::{self, Asks},
    sdtfile::{self, OpenOptions, SdtFile},
    source::ReadAt,
    text::{hex, unhex},
    FileSource, Limits as SdtLimits,
};

use crate::{records::ApprovedBuild, store::Store};

/// The first line of the file of an approval.
pub const HEADER: &str = "azproxy-approval 1";
/// The most bytes of that file that are read.
const MAX_FILE_BYTES: u64 = 4 * 1024;
/// The most new asks a refusal names.
const NAMED: usize = 3;

/// The approval of one site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approval {
    pub build: ApprovedBuild,
    /// The number of the approved build, once the proxy took it.
    pub version: Option<u64>,
}

fn dir(proxy: &Store) -> PathBuf {
    crate::control::dir(proxy).join("approvals")
}

fn file(proxy: &Store, host: &str) -> PathBuf {
    dir(proxy).join(format!("{host}.txt"))
}

fn asks_file(proxy: &Store, host: &str) -> PathBuf {
    dir(proxy).join(format!("{host}.asks"))
}

/// The approval of the site `host` of the proxy, if it has one.
///
/// # Errors
///
/// A config failure (78) for a file that is damaged, an IO failure (74).
pub fn load(proxy: &Store, host: &str) -> Result<Option<Approval>, Failure> {
    let path = file(proxy, host);
    if !path.exists() {
        return Ok(None);
    }
    let damaged = || Failure::config("approval-file", format!("{} is damaged: the site takes no new version until the approval is sent again", path.display()));
    let text = String::from_utf8(perm::read_capped(&path, MAX_FILE_BYTES)?).map_err(|_| damaged())?;
    let approval = parse(&text).ok_or_else(damaged)?;
    Ok(Some(approval))
}

fn parse(text: &str) -> Option<Approval> {
    let mut lines = text.lines();
    if lines.next() != Some(HEADER) {
        return None;
    }
    let mut value = |name: &str| lines.next()?.strip_prefix(name)?.strip_prefix(' ');
    let publisher = unhex::<32>(value("publisher")?)?;
    let root = unhex::<32>(value("build")?)?;
    let later = match value("later")? {
        "yes" => true,
        "no" => false,
        _ => return None,
    };
    let version = match value("version")? {
        "-" => None,
        number => Some(number.parse().ok()?),
    };
    let approval = Approval { build: ApprovedBuild { publisher, root, later }, version };
    (to_text(&approval) == text).then_some(approval)
}

fn to_text(approval: &Approval) -> String {
    format!(
        "{HEADER}\npublisher {}\nbuild {}\nlater {}\nversion {}\n",
        hex(&approval.build.publisher),
        hex(&approval.build.root),
        if approval.build.later { "yes" } else { "no" },
        approval.version.map_or_else(|| "-".to_string(), |version| version.to_string())
    )
}

fn save(proxy: &Store, host: &str, approval: &Approval) -> Result<(), Failure> {
    perm::make_private_dir(&dir(proxy))?;
    perm::write_file(&file(proxy, host), to_text(approval).as_bytes(), 0o600, true)
}

/// Does what an approval record says for the site `host`: keeps the approval, or takes it away (`None`). A build that the proxy has
/// already is read again, so that the builds after it can be held against it.
///
/// # Errors
///
/// An IO failure (74).
pub fn set(proxy: &Store, host: &str, build: Option<&ApprovedBuild>, limits: &SdtLimits) -> Result<String, Failure> {
    let asks = asks_file(proxy, host);
    if asks.exists() {
        fs::remove_file(&asks).map_err(|error| Failure::io(&asks.display().to_string(), &error))?;
    }
    let Some(build) = build else {
        let path = file(proxy, host);
        if path.exists() {
            fs::remove_file(&path).map_err(|error| Failure::io(&path.display().to_string(), &error))?;
        }
        return Ok(format!("site {host}: versions need no approval"));
    };
    save(proxy, host, &Approval { build: build.clone(), version: None })?;
    let kept = proxy.site(host)?.version_dir(&build.root).map(|dir| dir.join(crate::catchup::SIGNED_FILE)).filter(|path| path.is_file());
    if let Some(path) = kept {
        // A copy that cannot be read costs only the comparison: later builds then ask again.
        if let Ok(source) = FileSource::open(&path) {
            let options = OpenOptions { limits: limits.clone(), program_version: env!("CARGO_PKG_VERSION").to_string(), publisher: Some(build.publisher) };
            if let Ok(file) = sdtfile::open(&source, &options) {
                note_taken(proxy, host, &file, &source)?;
            }
        }
    }
    Ok(format!("site {host}: build {} is approved{}", &hex(&build.root)[..12], if build.later { ", and later builds of its publisher that ask for nothing new" } else { "" }))
}

impl Approval {
    /// Whether this approval lets `file` on the site `host`, and the sentence that says why not. `named` is true for a build that a signed
    /// rollout or preview record names.
    ///
    /// # Errors
    ///
    /// The outer error is a failure of the disk or a damaged file; the inner one is the refusal.
    pub fn admits<R: ReadAt + ?Sized>(&self, proxy: &Store, host: &str, file: &SdtFile, source: &R, named: bool) -> Result<Result<(), String>, Failure> {
        if named || file.build_id == self.build.root {
            return Ok(Ok(()));
        }
        let version = file.meta.generated.as_ref().map_or(0, |generated| generated.version);
        let refuse = |why: String| Ok(Err(format!("version {version} of {host} is not approved: {why} (sdt-needs-approval)")));
        if !self.build.later {
            return refuse("every version of this site needs the approval of an admin".to_string());
        }
        if file.sig.publisher != self.build.publisher {
            return refuse("another publisher signed it".to_string());
        }
        let Some(approved) = self.approved_asks(proxy, host)? else {
            return refuse("the approved version is not on this server yet, so there is nothing to compare with".to_string());
        };
        if self.version.is_some_and(|approved| version <= approved) {
            return refuse("it is not newer than the approved version".to_string());
        }
        let wanted = match asks::of(file, source) {
            Ok(wanted) => wanted,
            Err(error) => return refuse(error.detail),
        };
        let new = wanted.new_over(&approved);
        if new.is_empty() {
            return Ok(Ok(()));
        }
        let names: Vec<String> = new.iter().take(NAMED).map(ToString::to_string).collect();
        let more = if new.len() > NAMED { format!(" and {} more", new.len() - NAMED) } else { String::new() };
        refuse(format!("it asks for something new: {}{more}", names.join(", ")))
    }

    /// What the approved build asks for; `None` before the proxy took it.
    fn approved_asks(&self, proxy: &Store, host: &str) -> Result<Option<Asks>, Failure> {
        let path = asks_file(proxy, host);
        if !path.exists() {
            return Ok(None);
        }
        let damaged = || Failure::config("approval-file", format!("{} is damaged: send the approval again", path.display()));
        let text = String::from_utf8(perm::read_capped(&path, asks::MAX_TEXT_BYTES as u64 + 128)?).map_err(|_| damaged())?;
        let (first, rest) = text.split_once('\n').ok_or_else(damaged)?;
        if first.strip_prefix("build ").and_then(unhex::<32>) != Some(self.build.root) {
            return Ok(None);
        }
        Asks::from_text(rest).map(Some).map_err(|_| damaged())
    }
}

/// Notes that the proxy took `file` for the site `host`: when it is the approved build, what it asks for is kept, and the builds after it
/// are held against that.
///
/// # Errors
///
/// An IO failure (74), a damaged approval (78).
pub fn note_taken<R: ReadAt + ?Sized>(proxy: &Store, host: &str, file: &SdtFile, source: &R) -> Result<(), Failure> {
    let Some(mut approval) = load(proxy, host)?.filter(|approval| approval.build.root == file.build_id) else { return Ok(()) };
    let Ok(asks) = asks::of(file, source) else { return Ok(()) };
    let text = format!("build {}\n{}", hex(&file.build_id), asks.to_text());
    perm::write_file(&asks_file(proxy, host), text.as_bytes(), 0o600, true)?;
    approval.version = file.meta.generated.as_ref().map(|generated| generated.version);
    save(proxy, host, &approval)
}

#[cfg(all(test, unix))]
#[path = "approval_test.rs"]
mod tests;
