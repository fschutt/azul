//! The sandbox profile of a native job on a Mac: a text for `sandbox-exec`, which every Mac has. The kernel holds the first program of the job to it and
//! everything that this one starts, and nobody can put it off again.
//!
//! All is closed but what stands here: the programs of the system to be run, the folder of the job to be written, and one port of this machine when
//! the job has a door. Paths go in as parameters and not into the text, so no name of a folder can write a rule. The last rule that fits counts, so
//! what the base profile of Apple opens and a job must not have is closed below it.
//!
//! Apple calls `sandbox-exec` deprecated and has no written promise for the language of these profiles. So azci never trusts that a profile holds: each
//! job begins with a try of it (`mac_box.rs`).

use std::{ffi::OsString, path::Path, process::Command};

pub static PROGRAM: &str = "/usr/bin/sandbox-exec";

/// The door of the job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Net {
    Closed,
    /// The port of this machine where the door of the job listens.
    Door(u16),
}

static START: &str = r#"(version 1)
(deny default)
(import "system.sb")

; what the base opens and a job does not get: a service that fetches certificates from the network, settings of the person, crash files,
; the list of all processes and their words
(deny mach-lookup (global-name "com.apple.trustd") (global-name "com.apple.trustd.agent"))
(deny mach-lookup (global-name "com.apple.cfprefsd.agent") (global-name "com.apple.cfprefsd.daemon") (local-name "com.apple.cfprefsd.agent"))
(deny mach-lookup (global-name "com.apple.analyticsd") (global-name "com.apple.runningboard") (global-name "com.apple.dt.automationmode.reader"))
(deny file-write* (prefix "/cores/"))
(deny file-read* (literal "/private/etc/master.passwd"))
(deny sysctl-read (sysctl-name-prefix "kern.proc"))

(allow process-fork)
(allow process-info* (target same-sandbox))
(allow signal (target same-sandbox))
(allow file-read-metadata)

; the programs of the system and of the developer tools. A set-id program does not start in a sandbox
(allow process-exec* file-read* file-map-executable
  (subpath "/bin") (subpath "/sbin") (subpath "/usr/bin") (subpath "/usr/sbin") (subpath "/usr/libexec")
  (subpath "/Library/Developer/CommandLineTools") (subpath "/Applications/Xcode.app"))
(allow file-read* file-map-executable
  (subpath "/Library/Developer") (subpath "/private/etc/ssl")
  (literal "/private/etc/hosts") (literal "/private/etc/shells") (literal "/private/etc/bashrc") (literal "/private/etc/profile")
  (literal "/private/etc/zshenv") (literal "/private/etc/zprofile") (literal "/private/etc/zshrc") (literal "/private/etc/paths") (subpath "/private/etc/paths.d")
  (subpath "/private/var/select") (literal "/private/var/db/xcode_select_link") (literal "/dev/fd"))
(allow dynamic-code-generation)

; the folder of the job, and nothing beside it
(allow process-exec* file-read* file-write* file-map-executable (subpath (param "JOB")))
; sockets that are files in that folder
(allow network-bind network-inbound network-outbound (subpath (param "JOB")))
(deny file-write-setugid)
"#;

/// The text of the profile.
pub fn text(net: Net) -> String {
    let mut text = START.to_string();
    match net {
        Net::Closed => {}
        // a rule for an address knows the names `localhost` and `*` only
        Net::Door(port) => text.push_str(&format!("(allow network-outbound (remote tcp \"localhost:{port}\"))\n")),
    }
    text
}

/// The words that start a program behind the profile. `sandbox-exec` becomes the program, so the number of the process is that of the program. `job` has
/// to be the real path of the folder: the kernel compares real paths.
pub fn words(job: &Path, net: Net) -> Vec<OsString> {
    let mut folder = OsString::from("JOB=");
    folder.push(job);
    vec![PROGRAM.into(), "-D".into(), folder, "-p".into(), text(net).into()]
}

/// A command from its words.
pub fn command(words: &[OsString]) -> Option<Command> {
    let (first, rest) = words.split_first()?;
    let mut command = Command::new(first);
    command.args(rest);
    Some(command)
}

#[cfg(test)]
#[path = "mac_profile_test.rs"]
mod tests;
