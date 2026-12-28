//! The sandbox profile of a native job on a Mac: a text for `sandbox-exec`, which every Mac has. The kernel holds the first program of the job to it and
//! everything that this one starts, and nobody can put it off again.
//!
//! All is closed but what stands here: the programs of the system to be run, the folder of the job to be written, and one port of this machine when
//! the job has a door. Paths go in as parameters and not into the text, so no name of a folder can write a rule. The last rule that fits counts, so
//! what the base profile of Apple opens and a job must not have is closed below it.
//!
//! Apple calls `sandbox-exec` deprecated and has no written promise for the language of these profiles. So azci never trusts that a profile holds: each
//! job begins with a try of it (`mac_box.rs`).

use std::{ffi::OsString, path::{Path, PathBuf}, process::Command};

pub static PROGRAM: &str = "/usr/bin/sandbox-exec";

/// The door of the job.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Net {
    Closed,
    /// The port of this machine where the door of the job listens.
    Door(u16),
}

/// What a job reaches. All are real paths: the kernel compares those.
#[derive(Clone, Debug)]
pub struct Reach {
    /// The folder of the job.
    pub job: PathBuf,
    /// A folder in it that the job reads and does not write.
    pub seen: PathBuf,
    /// The developer tools that this Mac has chosen.
    pub tools: PathBuf,
    /// The folders for temporary files that macOS gives the user of the job. Empty when the job runs as the person: those are the person's.
    pub temporary: Vec<PathBuf>,
    pub net: Net,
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
  (subpath "/Library/Developer/CommandLineTools") (subpath (param "TOOLS")))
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
; what azci puts there between two steps
(deny file-write* (subpath (param "SEEN")))
"#;

/// What no rule before it opens again.
static LAST: &str = "(deny file-write-setugid)\n";

/// The text of the profile.
pub fn text(reach: &Reach) -> String {
    let mut text = START.to_string();
    for number in 0..reach.temporary.len() {
        text.push_str(&format!("(allow process-exec* file-read* file-write* file-map-executable (subpath (param \"TEMPORARY{number}\")))\n"));
    }
    match reach.net {
        Net::Closed => {}
        // a rule for an address knows the names `localhost` and `*` only
        Net::Door(port) => text.push_str(&format!("(allow network-outbound (remote tcp \"localhost:{port}\"))\n")),
    }
    text.push_str(LAST);
    text
}

/// The text of a job without a door, for the key of a try: when the text has changed since the last try, the try is made again.
pub fn text_of_a_job() -> String {
    text(&Reach { job: PathBuf::new(), seen: PathBuf::new(), tools: PathBuf::new(), temporary: Vec::new(), net: Net::Closed })
}

/// The words that start a program behind the profile. `sandbox-exec` becomes the program, so the number of the process is that of the program.
pub fn words(reach: &Reach) -> Vec<OsString> {
    let mut words: Vec<OsString> = vec![PROGRAM.into()];
    let mut named = |name: &str, path: &Path| {
        let mut word = OsString::from(format!("{name}="));
        word.push(path);
        words.extend(["-D".into(), word]);
    };
    named("JOB", &reach.job);
    named("SEEN", &reach.seen);
    named("TOOLS", &reach.tools);
    reach.temporary.iter().enumerate().for_each(|(number, folder)| named(&format!("TEMPORARY{number}"), folder));
    words.extend(["-p".into(), text(reach).into()]);
    words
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
