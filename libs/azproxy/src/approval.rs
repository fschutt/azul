//! The approval of a site: which builds an admin let on it.
//!
//! A signed record of the owner ([`crate::records::Body::Approval`]) names a site, the publisher and the root of the build the admin
//! read, and whether later builds of that publisher that ask for nothing new may follow. From then on the proxy takes a build of the site
//! only when
//!
//! 1. it is the approved build, by its root; or
//! 2. a signed rollout record names it (the owner said so); a preview is no approval; or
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
//!
//! The computer of the owner keeps what it approved (`approvals/HOST.txt` in its azproxy folder), so that a server that joins the network
//! gets the approval before it gets a file ([`remembered`]).

use std::{fs, path::PathBuf};

use azdrive_cli::tools::{exit::Failure, perm};
use azlin_sdt::{
    asks::{self, Ask, Asks, Group},
    sdtfile::{self, OpenOptions, SdtFile},
    source::ReadAt,
    text::{hex, unhex},
    FileSource, Limits as SdtLimits,
};

use crate::{home::Home, records::ApprovedBuild, status::load_publisher, store::Store};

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
    /// The number of the approved build, once the proxy has it.
    pub version: Option<u64>,
    /// The proxy took the approved build. From then on it is a build like any other: it does not come back over a newer one.
    pub taken: bool,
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
    if !Store::is_there(&path)? {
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
    let taken = match value("taken")? {
        "yes" => true,
        "no" => false,
        _ => return None,
    };
    let approval = Approval { build: ApprovedBuild { publisher, root, later }, version, taken };
    (to_text(&approval) == text).then_some(approval)
}

fn to_text(approval: &Approval) -> String {
    format!(
        "{HEADER}\npublisher {}\nbuild {}\nlater {}\nversion {}\ntaken {}\n",
        hex(&approval.build.publisher),
        hex(&approval.build.root),
        if approval.build.later { "yes" } else { "no" },
        approval.version.map_or_else(|| "-".to_string(), |version| version.to_string()),
        if approval.taken { "yes" } else { "no" }
    )
}

/// Holds the approval of `host`: a record and an adoption both read the file, change it and write it back.
fn hold(proxy: &Store, host: &str) -> Result<fs::File, Failure> {
    perm::make_private_dir(&dir(proxy))?;
    let path = dir(proxy).join(format!("{host}.lock"));
    let failed = |error: std::io::Error| Failure::io(&path.display().to_string(), &error);
    let lock = azul_storage::durable::open_private(&path, fs::OpenOptions::new().create(true).truncate(false).write(true)).map_err(failed)?;
    lock.lock().map_err(failed)?;
    Ok(lock)
}

fn save(proxy: &Store, host: &str, approval: &Approval) -> Result<(), Failure> {
    perm::write_file(&file(proxy, host), to_text(approval).as_bytes(), 0o600, true)
}

/// Does what an approval record says for the site `host`: keeps the approval, or takes it away (`None`). A build that the proxy has
/// already is read again, so that the builds after it can be held against it.
///
/// # Errors
///
/// An IO failure (74).
pub fn set(proxy: &Store, host: &str, build: Option<&ApprovedBuild>, limits: &SdtLimits) -> Result<String, Failure> {
    let held = hold(proxy, host)?;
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
    let site = proxy.site(host)?;
    // a build that is live was taken already: its approval is no way back to it later
    let live = site.current().ok().flatten().and_then(|dir| crate::site::Live::read(&dir).ok()).is_some_and(|live| live.root == build.root);
    save(proxy, host, &Approval { build: build.clone(), version: None, taken: live })?;
    drop(held);
    // a follower that refused the file before asks for it again
    let _ = fs::remove_file(site.seen_file());
    let kept = site.version_dir(&build.root).map(|dir| dir.join(crate::catchup::SIGNED_FILE)).filter(|path| path.is_file());
    if let Some(path) = kept {
        // A copy that cannot be read costs only the comparison: later builds then ask again.
        if let Ok(source) = FileSource::open(&path) {
            let options = OpenOptions { limits: limits.clone(), program_version: env!("CARGO_PKG_VERSION").to_string(), publisher: Some(build.publisher) };
            if let Ok(file) = sdtfile::open(&source, &options) {
                note(proxy, host, &file, &source, false)?;
            }
        }
    }
    Ok(format!("site {host}: build {} is approved{}", &hex(&build.root)[..12], if build.later { ", and later builds of its publisher that ask for nothing new" } else { "" }))
}

/// Does what a record "ask again" says for the site `host`: from now on nothing new of `publisher` goes live there without an approval.
/// What is live stays live. An approval of that publisher loses its rule for later builds; a site that took the files of that publisher
/// without any approval (it follows a link, say) gets one for the build that is live, and one that has none live waits for the first.
/// The site of another publisher is left as it is.
///
/// # Errors
///
/// A damaged approval (78), an IO failure (74).
pub fn ask_again(proxy: &Store, host: &str, publisher: &[u8; 32]) -> Result<String, Failure> {
    let _held = hold(proxy, host)?;
    if let Some(mut approval) = load(proxy, host)? {
        if approval.build.publisher != *publisher {
            return Ok(format!("site {host}: approved for another publisher, nothing to end"));
        }
        if approval.build.later {
            approval.build.later = false;
            save(proxy, host, &approval)?;
        }
        return Ok(format!("site {host}: every later version of this publisher needs an approval"));
    }
    let site = proxy.site(host)?;
    // the place names the publisher of a link and no other file does; a place that cannot be read is an error and never "not theirs"
    let placed = if site.place_file().is_file() { site.place()?.publisher } else { None };
    if placed.or(load_publisher(&site)?) != Some(*publisher) {
        return Ok(format!("site {host}: not a site of this publisher"));
    }
    let live = site.current()?.and_then(|dir| crate::site::Live::read(&dir).ok());
    // no build has the root 0: a site with nothing live waits for the first approval
    let build = ApprovedBuild { publisher: *publisher, root: live.as_ref().map_or([0; 32], |live| live.root), later: false };
    save(proxy, host, &Approval { build, version: live.map(|live| live.version), taken: true })?;
    Ok(format!("site {host}: every version of this publisher needs an approval from now on"))
}

impl Approval {
    /// Whether `root` is the approved build and still waits to be taken: only then may it replace a newer version, or one that another
    /// computer made. An approval is not a way back for whoever kept the file.
    #[must_use]
    pub fn waits_for(&self, root: &[u8; 32]) -> bool {
        self.build.root == *root && !self.taken
    }

    /// Whether this approval lets `file` on the site `host`, and the sentence that says why not. `named` is true for a build that a signed
    /// rollout record names.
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
        refuse(format!("it asks for something new: {}", self::named(&new)))
    }

    /// What the approved build asks for; `None` before the proxy took it.
    fn approved_asks(&self, proxy: &Store, host: &str) -> Result<Option<Asks>, Failure> {
        let path = asks_file(proxy, host);
        if !Store::is_there(&path)? {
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

/// The first few of the asks `new`, for a refusal.
pub(crate) fn named(new: &[&Ask]) -> String {
    let names: Vec<String> = new.iter().take(NAMED).map(|ask| if ask.group == Group::Closed { format!("no longer {}", asks::short(&ask.to_string())) } else { asks::short(&ask.to_string()) }).collect();
    let more = if new.len() > NAMED { format!(" and {} more", new.len() - NAMED) } else { String::new() };
    format!("{}{more}", names.join(", "))
}

/// Notes that the proxy took `file` for the site `host`: when it is the approved build, what it asks for is kept, and the builds after it
/// are held against that.
///
/// # Errors
///
/// An IO failure (74), a damaged approval (78).
pub fn note_taken<R: ReadAt + ?Sized>(proxy: &Store, host: &str, file: &SdtFile, source: &R) -> Result<(), Failure> {
    note(proxy, host, file, source, true)
}

fn note<R: ReadAt + ?Sized>(proxy: &Store, host: &str, file: &SdtFile, source: &R, taken: bool) -> Result<(), Failure> {
    let _held = hold(proxy, host)?;
    let Some(mut approval) = load(proxy, host)?.filter(|approval| approval.build.root == file.build_id) else { return Ok(()) };
    // Asks that cannot be read leave nothing to compare with, so the builds after it are refused; the build counts as taken all the same.
    if let Ok(asks) = asks::of(file, source) {
        let text = format!("build {}\n{}", hex(&file.build_id), asks.to_text());
        perm::write_file(&asks_file(proxy, host), text.as_bytes(), 0o600, true)?;
    }
    approval.version = file.meta.generated.as_ref().map(|generated| generated.version);
    approval.taken |= taken;
    save(proxy, host, &approval)
}

/// An approval in one line, to compare what two computers hold.
#[must_use]
pub fn word_of(build: &ApprovedBuild) -> String {
    format!("{} {} {}", hex(&build.publisher), hex(&build.root), if build.later { "later" } else { "single" })
}

/// Reads what [`word_of`] wrote; `None` for anything else.
#[must_use]
pub fn of_word(word: &str) -> Option<ApprovedBuild> {
    let mut parts = word.split(' ');
    let build = ApprovedBuild { publisher: unhex::<32>(parts.next()?)?, root: unhex::<32>(parts.next()?)?, later: parts.next()? == "later" };
    (word_of(&build) == word).then_some(build)
}

fn remembered_file(home: &Home, host: &str) -> PathBuf {
    home.dir().join("approvals").join(format!("{host}.txt"))
}

/// Keeps on the computer of the owner what was approved for `host`; `None` takes it away.
///
/// # Errors
///
/// An IO failure (74).
pub fn remember(home: &Home, host: &str, build: Option<&ApprovedBuild>) -> Result<(), Failure> {
    let path = remembered_file(home, host);
    match build {
        Some(build) => {
            perm::make_private_dir(&home.dir().join("approvals"))?;
            perm::write_file(&path, to_text(&Approval { build: build.clone(), version: None, taken: false }).as_bytes(), 0o600, true)
        }
        None => match fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Failure::io(&path.display().to_string(), &error)),
            _ => Ok(()),
        },
    }
}

/// Notes on the computer of the owner that the rule for later builds of `publisher` ended for `host`: a server that joins gets it so.
///
/// # Errors
///
/// An IO failure (74).
pub fn remember_ended(home: &Home, host: &str, publisher: &[u8; 32]) -> Result<(), Failure> {
    match remembered(home, host) {
        Some(build) if build.later && build.publisher == *publisher => remember(home, host, Some(&ApprovedBuild { later: false, ..build })),
        _ => Ok(()),
    }
}

/// Whether a site may have the versions that `publisher` signs, by what this computer knows: it is the `own` key of the owner, or the one of the build
/// that he `approved` for the site. What a server says about a publisher is no such knowledge.
#[must_use]
pub fn is_ours(publisher: &[u8; 32], own: Option<&[u8; 32]>, approved: Option<&ApprovedBuild>) -> bool {
    own == Some(publisher) || approved.is_some_and(|build| build.publisher == *publisher)
}

/// What this computer approved for `host` last. A file that cannot be read is none: whoever asks then leaves the site out.
#[must_use]
pub fn remembered(home: &Home, host: &str) -> Option<ApprovedBuild> {
    let text = String::from_utf8(perm::read_capped(&remembered_file(home, host), MAX_FILE_BYTES).ok()?).ok()?;
    parse(&text).map(|approval| approval.build)
}

#[cfg(all(test, unix))]
#[path = "approval_test.rs"]
mod tests;
