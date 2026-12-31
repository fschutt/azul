//! The lock of the process that handles files on macOS: a profile of `sandbox-exec`, which is around the process from its start. Paths go into it as
//! parameters, so no name of a folder can write a rule.
//!
//! macOS compares a rule with where a file really lies, so another spelling of `.git` is closed as well, and so is a link to it.

use std::{
    ffi::OsString,
    io,
    os::fd::RawFd,
    path::{Path, PathBuf},
    process::Command,
};

use super::{start, May, Place};
use crate::engine_lock::{system::PROGRAM, Lock};

/// The first part of the profile. `system.sb` is a profile of Apple with what every program of a Mac needs to start: the system libraries, facts about the
/// machine, a few devices. It also opens things that this process has no use for, for example the socket of the system log. In a profile the last rule that
/// fits counts, so the lines after the import close those again.
/// The libraries of Homebrew are open because an azci that a developer built on this Mac may be linked to them.
static START: &str = r#"(version 1)
(deny default)
(import "system.sb")
(deny mach-lookup)
(deny mach-register)
(deny network-outbound (literal "/private/var/run/syslog"))
(deny file-write* (prefix "/cores/"))
(deny file-read* (literal "/private/etc/master.passwd") (literal "/private/etc/passwd"))
(deny sysctl-read (sysctl-name-prefix "kern.proc"))
(allow process-info* (target self))
(allow signal (target self))
(allow file-read-metadata)
(allow file-read* (literal "/private/etc/hosts") (literal "/private/etc/resolv.conf") (subpath "/private/etc/ssl"))
(allow file-read* file-map-executable (subpath "/opt/homebrew/opt") (subpath "/opt/homebrew/Cellar") (subpath "/opt/homebrew/lib"))
"#;

/// What the process tries to open once it runs.
pub static OUTSIDE: &str = "/etc/passwd";

/// The profile, and the paths that its parameters stand for.
pub struct Held {
    text: String,
    named: Vec<(String, PathBuf)>,
}

pub fn ready(lock: Lock, places: &[Place<'_>]) -> Result<Held, String> {
    if lock != Lock::Mac {
        return Err("this is no lock of macOS".to_string());
    }
    let program = std::env::current_exe().and_then(|program| program.canonicalize()).map_err(|e| format!("the process for the files: {e}"))?;
    let mut held = Held { text: START.to_string(), named: Vec::new() };
    held.rule("allow process-exec* file-read* file-map-executable", "literal", program);
    for place in places {
        let root = place.folder.canonicalize().map_err(|e| format!("the lock of the process for the files: {}", crate::fsio::io_error(place.folder, &e)))?;
        let rights = match place.may {
            May::Read => "allow file-read*",
            May::Write => "allow file-read* file-write*",
        };
        let Some(only) = &place.only else {
            held.rule(rights, "subpath", root);
            continue;
        };
        for name in &only.open {
            if let Some(entry) = below(&root, Path::new(name)) {
                held.rule(rights, "subpath", entry);
            }
        }
        for name in &only.listed {
            if let Some(entry) = below(&root, Path::new(name)) {
                held.rule("allow file-read*", "literal", entry);
            }
        }
        // the last rule that fits counts: also where the whole project is open
        held.rule("deny file-read* file-write*", "subpath", root.join(".git"));
        if place.may == May::Write {
            held.text.push_str("(deny file-write* (regex #\"/\\.[gG][iI][tT](/|$)\"))\n");
        }
    }
    held.text.push_str("(allow file-read-metadata)\n(deny process-fork)\n(deny file-write-setugid)\n");
    Ok(held)
}

/// The entry `name` below a folder, `None` when it is not there or a link stands on the way or in its place.
fn below(root: &Path, name: &Path) -> Option<PathBuf> {
    let mut at = root.to_path_buf();
    for part in name.components() {
        let std::path::Component::Normal(part) = part else { return None };
        at.push(part);
        if std::fs::symlink_metadata(&at).ok()?.file_type().is_symlink() {
            return None;
        }
    }
    Some(at)
}

impl Held {
    fn rule(&mut self, what: &str, kind: &str, path: PathBuf) {
        let name = format!("P{}", self.named.len());
        self.text.push_str(&format!("({what} ({kind} (param \"{name}\")))\n"));
        self.named.push((name, path));
    }

    pub fn rules(&self) -> Option<(RawFd, u32)> {
        None
    }

    /// `sandbox-exec` becomes azci, so the number of the process is that of azci.
    pub fn command(&self, words: &[OsString]) -> Result<Command, String> {
        let mut command = Command::new(PROGRAM);
        for (name, path) in &self.named {
            let mut word = OsString::from(format!("{name}="));
            word.push(path);
            command.arg("-D").arg(word);
        }
        let (_, program) = self.named.first().ok_or("the profile names no program")?;
        command.arg("-p").arg(&self.text).arg(program);
        start::words_of(&mut command, words);
        Ok(command)
    }
}

/// The files that azci opens are marked so that they close in a new program.
pub fn close_the_rest() -> io::Result<()> {
    Ok(())
}

/// The lock is around the process already.
pub fn shut(_rules: Option<(RawFd, u32)>) -> io::Result<()> {
    Ok(())
}
