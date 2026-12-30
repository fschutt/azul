//! The lock of an engine on macOS: a profile for `sandbox-exec`, which every Mac has and which needs no administrator. The kernel holds the engine to it
//! and to everything that it starts.
//!
//! Paths go into the profile as parameters and not into its text, so no name of a folder can write a rule.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use azlin_beneath::{Foreign, Who};
use azlin_syscalls::profile_mac::{ENGINE, SOCKETS, START, other_names, rule_of_another_name};

use super::{By, Lock, Net, Reach, Refusal};

pub(crate) static PROGRAM: &str = "/usr/bin/sandbox-exec";

pub fn lock() -> Result<Lock, Refusal> {
    if Path::new(PROGRAM).is_file() { Ok(Lock::Mac) } else { Err(Refusal::NoSandboxExec) }
}

/// What an engine of azci reads of this Mac. Of Homebrew the libraries: an engine that somebody built for himself is linked to them, and ends before its
/// first line without.
static READS: &str = r#"
(allow file-read* file-test-existence
  (literal "/private/etc/hosts") (literal "/private/etc/resolv.conf") (literal "/private/var/run/resolv.conf") (subpath "/private/etc/ssl"))
; the same files by the names that programs write. /etc and /var are links, and macOS asks for the path as it was written before it follows one
(allow file-test-existence (literal "/etc/hosts") (literal "/etc/resolv.conf") (literal "/var/run/resolv.conf") (subpath "/etc/ssl"))
(allow file-read* file-test-existence file-map-executable (subpath "/opt/homebrew/opt") (subpath "/opt/homebrew/Cellar") (subpath "/opt/homebrew/lib"))
; that the folders above these are there. What else lies in them is not told
(allow file-read-metadata file-test-existence (path-ancestors "/private/etc/ssl") (path-ancestors "/private/var/run/resolv.conf") (path-ancestors "/opt/homebrew/opt"))
"#;

/// The names of the internet: a question to a DNS server, and the socket of the service of macOS that answers `getaddrinfo`, by both of its names.
static DNS: &str = r#"
(allow network-outbound (remote udp "*:53") (literal "/private/var/run/mDNSResponder"))
(allow file-test-existence (literal "/private/var/run/mDNSResponder") (literal "/var/run/mDNSResponder"))
"#;

/// What the engine does with a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum To {
    Read,
    Write,
    /// The sockets of the job are files in it.
    Connect,
}

impl To {
    fn rights(self) -> &'static str {
        match self {
            To::Read => "file-read* file-test-existence",
            To::Write => "file-read* file-write* file-test-existence file-lock file-link file-clone",
            To::Connect => "network-outbound network-bind network-inbound",
        }
    }
}

/// The profile, and the paths that its parameters stand for.
fn profile(program: &Path, reach: &Reach) -> Result<(String, Vec<(String, PathBuf)>), String> {
    let real = |path: &Path| path.canonicalize().map_err(|e| format!("the lock of the engine: {}", crate::fsio::io_error(path, &e)));
    let mut text = format!("{START}{ENGINE}{READS}{SOCKETS}");
    let mut named = vec![("PROGRAM".to_string(), real(program)?)];
    text.push_str("(allow process-exec* file-read* file-test-existence file-map-executable (literal (param \"PROGRAM\")))\n");
    text.push_str("(allow file-read-metadata file-test-existence (path-ancestors (param \"PROGRAM\")))\n");
    // the paths by which azci and the engine ask, where they go through a link. Example: /opt/homebrew/bin/wasmer
    let mut others = other_names(program, &named[0].1);
    let bounds = reach.bounds()?;
    // these come after all folders: the last rule that fits counts, and one of the folders can lie in another one
    let mut stay = String::new();
    // The path that is compared with the kept places is the one that the rule names, links followed. macOS compares the rule with where a file really
    // lies when the engine opens it, so a link that somebody puts at the path afterwards leads out of the rule.
    let mut place = |path: &Path, to: To, by: By| -> Result<(), String> {
        let name = format!("P{}", named.len());
        match to {
            To::Read | To::Connect => {}
            // the engine of the step before could write there too, and may have been taken over: a link in the place of the folder is an error
            To::Write => drop(Foreign::open(path, Who::Job).map_err(|why| format!("the lock of the engine: {}: {why}", path.display()))?),
        }
        let real = real(path)?;
        bounds.judge(path, &real, by, &real)?;
        text.push_str(&format!("(allow {} (subpath (param \"{name}\")))\n", to.rights()));
        match to {
            To::Read | To::Connect => {}
            // the folder itself keeps its place. Without this rule an engine gives `home` another name and makes a link to ~/Documents there, and the
            // engine of the next step gets the rule for ~/Documents
            To::Write => stay.push_str(&format!("(deny file-write-unlink (literal (param \"{name}\")))\n")),
        }
        text.push_str(&format!("(allow file-read-metadata file-test-existence (path-ancestors (param \"{name}\")))\n"));
        others.extend(other_names(path, &real));
        named.push((name, real));
        Ok(())
    };
    for path in &reach.read {
        place(path, To::Read, By::Azci)?;
    }
    for path in &reach.named {
        place(path, To::Read, By::TheJob)?;
    }
    for path in reach.write.iter().chain(&reach.cache).chain(&reach.loopback) {
        place(path, To::Write, By::Azci)?;
    }
    if let Some(folder) = &reach.loopback {
        // the sockets of the job, by where they really lie
        place(folder, To::Connect, By::Azci)?;
    }
    for socket in &reach.services {
        // by its path as azci made it: where a link at this name leads now could be the choice of the service
        let name = format!("P{}", named.len());
        text.push_str(&format!("(allow network-outbound (literal (param \"{name}\")))\n"));
        text.push_str(&format!("(allow file-test-existence (literal (param \"{name}\")))\n"));
        named.push((name, socket.clone()));
    }
    for other in others {
        let name = format!("P{}", named.len());
        text.push_str(&rule_of_another_name(&name));
        named.push((name, other));
    }
    match &reach.net {
        Net::Closed => {}
        // a rule for an address knows `localhost` and `*` only
        Net::Door(door) => text.push_str(&format!("(allow network-outbound (remote tcp \"localhost:{}\"))\n", door.port())),
        Net::Ports(ports) => {
            ports.iter().for_each(|port| text.push_str(&format!("(allow network-outbound (remote tcp \"*:{port}\"))\n")));
            text.push_str(DNS);
        }
    }
    text.push_str(&stay);
    text.push_str("(deny process-fork)\n(deny file-write-setugid)\n");
    Ok((text, named))
}

/// The engine behind its profile. `sandbox-exec` becomes the engine, so the number of the process is that of the engine. It gives the program its path as
/// its name; an engine that needs another one is started by `azci __run`, which sets it.
pub fn command(program: &Path, args: &[String], arg0: Option<&'static str>, reach: &Reach) -> Result<Command, String> {
    let (text, named) = profile(program, reach)?;
    let mut command = Command::new(PROGRAM);
    for (name, path) in &named {
        let mut word = std::ffi::OsString::from(format!("{name}="));
        word.push(path);
        command.arg("-D").arg(word);
    }
    command.arg("-p").arg(text).arg(program);
    if arg0.is_some() {
        command.arg("__run");
    }
    command.args(args);
    Ok(command)
}

#[cfg(test)]
#[path = "engine_lock_mac_test.rs"]
mod tests;
