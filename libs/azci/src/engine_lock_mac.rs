//! The lock of an engine on macOS: a profile for `sandbox-exec`, which every Mac has and which needs no administrator. The kernel holds the engine to it
//! and to everything that it starts.
//!
//! Paths go into the profile as parameters and not into its text, so no name of a folder can write a rule.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use super::{By, Lock, Net, Reach, Refusal};

pub(crate) static PROGRAM: &str = "/usr/bin/sandbox-exec";

pub fn lock() -> Result<Lock, Refusal> {
    if Path::new(PROGRAM).is_file() { Ok(Lock::Mac) } else { Err(Refusal::NoSandboxExec) }
}

/// The first part of the profile. `system.sb` is a profile of Apple with what every program of a Mac needs to start: the system libraries, facts about the
/// machine, a few devices. It also opens things that an engine has no use for, for example the socket of the system log. In a profile the last rule that
/// fits counts, so the lines after the import close those again.
/// The libraries of Homebrew are open because an engine that a developer built on this Mac may be linked to them.
pub(crate) static START: &str = r#"(version 1)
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

/// The profile, and the paths that its parameters stand for.
fn profile(program: &Path, reach: &Reach) -> Result<(String, Vec<(String, PathBuf)>), String> {
    let real = |path: &Path| path.canonicalize().map_err(|e| format!("the lock of the engine: {}", crate::fsio::io_error(path, &e)));
    let mut text = START.to_string();
    let mut named = vec![("PROGRAM".to_string(), real(program)?)];
    text.push_str("(allow process-exec* file-read* file-map-executable (literal (param \"PROGRAM\")))\n");
    // V8 and Cranelift write code and run it; a program that splits in two shares its memory by a name
    text.push_str("(allow dynamic-code-generation)\n(allow ipc-posix-shm* (ipc-posix-name-prefix \"/wsm\") (ipc-posix-name-prefix \"wsm\"))\n");
    let bounds = reach.bounds()?;
    // The path that is compared with the kept places is the one that the rule names, links followed. macOS compares the rule with where a file really
    // lies when the engine opens it, so a link that somebody puts at the path afterwards leads out of the rule.
    let mut place = |path: &Path, rights: &str, by: By| -> Result<(), String> {
        let name = format!("P{}", named.len());
        let real = real(path)?;
        bounds.judge(path, &real, by, &real)?;
        text.push_str(&format!("(allow {rights} (subpath (param \"{name}\")))\n"));
        named.push((name, real));
        Ok(())
    };
    for path in &reach.read {
        place(path, "file-read*", By::Azci)?;
    }
    for path in &reach.named {
        place(path, "file-read*", By::TheJob)?;
    }
    for path in reach.write.iter().chain(&reach.cache).chain(&reach.loopback) {
        place(path, "file-read* file-write*", By::Azci)?;
    }
    if let Some(folder) = &reach.loopback {
        // the sockets of the job, by where they really lie
        place(folder, "network-outbound network-bind network-inbound", By::Azci)?;
    }
    for socket in &reach.services {
        // by its path as azci made it: where a link at this name leads now could be the choice of the service
        let name = format!("P{}", named.len());
        text.push_str(&format!("(allow network-outbound (literal (param \"{name}\")))\n"));
        named.push((name, socket.clone()));
    }
    match &reach.net {
        Net::Closed => {}
        // a rule for an address knows `localhost` and `*` only
        Net::Door(door) => text.push_str(&format!("(allow network-outbound (remote tcp \"localhost:{}\"))\n", door.port())),
        Net::Ports(ports) => {
            ports.iter().for_each(|port| text.push_str(&format!("(allow network-outbound (remote tcp \"*:{port}\"))\n")));
            text.push_str("(allow network-outbound (remote udp \"*:53\") (literal \"/private/var/run/mDNSResponder\"))\n");
        }
    }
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
