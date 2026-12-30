//! The version of the mail server the app installs and updates to: what this build knows, or a newer signed list.
//!
//! The project took the files of eight releases away in one day, and every new mail server failed until a new app was out. So the
//! version, the hashes and the addresses can also come from a list we sign with the release key, which names our own copy of a file
//! as a second address. The app checks the signature before it calls [`Approved::parse`]; this module reads text only.
//!
//! The list is a few lines. Words are divided by one space:
//!
//! ```text
//! azlin-mail-server 1
//! program stalwart
//! serial 2026123001
//! issued 1798667600
//! version v1.4.0
//! tool v2.0.1
//! file server x86_64-unknown-linux-musl <sha256> <size> <https address> [<https address>...]
//! file tool x86_64-unknown-linux-musl <sha256> <size> <https address>
//! source <sha256> <size> <https address>
//! hole GHSA-v5rf-93jj-pxw5 high - 1.4.0
//! ```
//!
//! More than one `file server` line for one CPU are builds of the same version with different bytes (the project's own, then ours):
//! they are tried in the order of the list, each with its own hash. A `hole` line names the first version with the hole (`-`: all
//! before) and the first without it. The `source` line names the source of our own build; the app does not need it, the check of our
//! store does. A line with another first word is left out, so a later list may say more.

use crate::{
    stalwart_files::{self, Program, ReleaseFile},
    stalwart_holes::{self, Hole, Severity},
    stalwart_plan::{valid_version, Release},
    upgrade::{parse_version, Version},
    words::{Outcome, Words},
};

/// The first line of a list.
pub const FIRST_LINE: &str = "azlin-mail-server 1";
/// The longest a list is read, in bytes.
pub const MAX_BYTES: usize = 64 * 1024;
/// The oldest list that is taken, in days (the limit of the install lists).
pub const MAX_AGE_DAYS: i64 = 400;
/// How far ahead of this clock a list may be issued, in seconds.
pub const AHEAD_SECONDS: i64 = 2 * 86_400;
/// The most files and the most holes a list may name.
const MAX_LINES: usize = 500;

/// The two CPUs every list must have files for.
static TRIPLES: [&str; 2] = ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"];

/// What the app installs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approved {
    /// Higher with every signed list; 0 for what the build knows.
    pub serial: u64,
    pub release: Release,
    pub files: Vec<ReleaseFile>,
    pub holes: Vec<Hole>,
}

impl Default for Approved {
    fn default() -> Approved {
        Approved { serial: 0, release: Release::default(), files: stalwart_files::pinned(), holes: stalwart_holes::known() }
    }
}

fn bad(line: usize) -> Words {
    Words::new("azworkspace-upgrade-list-bad").arg("line", line)
}

/// `1.4.0`, three numbers and nothing else.
fn version_of(text: &str) -> Option<Version> {
    valid_version(&format!("v{text}")).then(|| parse_version(text)).flatten()
}

fn read_file(words: &[&str]) -> Option<(Program, String, String, u64, Vec<String>)> {
    let [program, triple, sha256, size, addresses @ ..] = words else { return None };
    let program = match *program {
        "server" => Program::Server,
        "tool" => Program::Tool,
        _ => return None,
    };
    Some((program, (*triple).to_string(), (*sha256).to_string(), size.parse().ok()?, addresses.iter().map(|a| (*a).to_string()).collect()))
}

fn read_hole(words: &[&str]) -> Option<Hole> {
    let [advisory, severity, since, fixed_in] = words else { return None };
    let named = !advisory.is_empty() && advisory.len() <= 40 && advisory.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let severity = match *severity {
        "low" | "medium" => Severity::Lower,
        "high" | "critical" => Severity::Serious,
        _ => return None,
    };
    let since = if *since == "-" { None } else { Some(version_of(since)?) };
    named.then_some(Hole { advisory: (*advisory).to_string(), severity, since, fixed_in: version_of(fixed_in)? })
}

impl Approved {
    /// Reads a list whose signature was checked. `now`: seconds since 1970.
    ///
    /// # Errors
    ///
    /// `azworkspace-upgrade-list-bad` with the line, for a list that is not whole: a line that does not read, a part that is there
    /// twice or not at all, no file for one of the two CPUs. `azworkspace-upgrade-list-old` for one that is too old, or from the
    /// future.
    pub fn parse(text: &str, now: i64) -> Outcome<Approved> {
        if text.len() > MAX_BYTES || text.lines().next() != Some(FIRST_LINE) {
            return Err(bad(1));
        }
        let (mut program, mut serial, mut issued, mut version, mut tool) = (None, None, None, None, None);
        let mut lines = Vec::new();
        let mut holes = Vec::new();
        for (at, line) in text.lines().enumerate().skip(1) {
            let words: Vec<&str> = line.split(' ').collect();
            let number = at + 1;
            let once = |slot: &mut Option<String>, value: &str| if slot.replace(value.to_string()).is_some() { Err(bad(number)) } else { Ok(()) };
            match words.as_slice() {
                ["program", value] => once(&mut program, value)?,
                ["serial", value] => once(&mut serial, value)?,
                ["issued", value] => once(&mut issued, value)?,
                ["version", value] => once(&mut version, value)?,
                ["tool", value] => once(&mut tool, value)?,
                ["file", rest @ ..] => lines.push(read_file(rest).ok_or_else(|| bad(number))?),
                ["hole", rest @ ..] => holes.push(read_hole(rest).ok_or_else(|| bad(number))?),
                _ => {}
            }
            if lines.len() > MAX_LINES || holes.len() > MAX_LINES {
                return Err(bad(number));
            }
        }
        let end = text.lines().count();
        let whole = |value: Option<String>| value.ok_or_else(|| bad(end));
        if whole(program)? != "stalwart" {
            return Err(bad(end));
        }
        let serial = whole(serial)?.parse::<u64>().ok().filter(|n| *n > 0).ok_or_else(|| bad(end))?;
        let issued: i64 = whole(issued)?.parse().map_err(|_| bad(end))?;
        if issued > now.saturating_add(AHEAD_SECONDS) || now.saturating_sub(issued) > MAX_AGE_DAYS * 86_400 {
            return Err(Words::new("azworkspace-upgrade-list-old"));
        }
        let release = Release { stalwart: whole(version)?, cli: whole(tool)? };
        if !valid_version(&release.stalwart) || !valid_version(&release.cli) {
            return Err(bad(end));
        }
        let files: Vec<ReleaseFile> = lines
            .into_iter()
            .map(|(program, triple, sha256, size, addresses)| {
                let version = if program == Program::Server { release.stalwart.clone() } else { release.cli.clone() };
                ReleaseFile { program, version, triple, sha256, size, addresses }
            })
            .collect();
        let complete = TRIPLES.iter().all(|triple| [(Program::Server, &release.stalwart), (Program::Tool, &release.cli)].iter().all(|(program, version)| stalwart_files::find(&files, *program, version, triple).is_some()));
        if !complete || !files.iter().all(ReleaseFile::is_sound) {
            return Err(bad(end));
        }
        Ok(Approved { serial, release, files, holes })
    }

    /// What the app uses when it has the signed list `list` as well: the release of the list when it is not older than the one of
    /// this build (an old list never takes a newer app back), the files of both, and the holes of both.
    #[must_use]
    pub fn with_list(self, list: Option<Approved>) -> Approved {
        let Some(list) = list else { return self };
        let both = |release: &Release| (parse_version(&release.stalwart), parse_version(&release.cli));
        let newer = both(&list.release) >= both(&self.release);
        let mut holes = self.holes;
        for hole in list.holes {
            match holes.iter_mut().find(|known| known.advisory == hole.advisory) {
                Some(known) if newer => *known = hole,
                Some(_) => {}
                None => holes.push(hole),
            }
        }
        let mut files = list.files;
        files.extend(self.files);
        files.dedup();
        Approved { serial: list.serial, release: if newer { list.release } else { self.release }, files, holes }
    }

    /// The version of the mail server.
    #[must_use]
    pub fn version(&self) -> Option<Version> {
        parse_version(&self.release.stalwart)
    }

    /// The holes `version` has.
    #[must_use]
    pub fn holes_of(&self, version: Version) -> Vec<&Hole> {
        stalwart_holes::of(&self.holes, version)
    }
}

#[cfg(test)]
#[path = "stalwart_approved_test.rs"]
mod stalwart_approved_test;
