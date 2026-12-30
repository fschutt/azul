//! The lock of an engine on macOS: a profile for `sandbox-exec`, which every Mac has and which needs no administrator. The kernel holds the engine to it
//! and to everything that it starts.
//!
//! Paths go into the profile as parameters and not into its text, so no name of a folder can write a rule.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use azlin_syscalls::profile_mac::{SOCKETS, START};

use super::{By, Lock, Net, Reach, Refusal};

static PROGRAM: &str = "/usr/bin/sandbox-exec";

pub fn lock() -> Result<Lock, Refusal> {
    if Path::new(PROGRAM).is_file() { Ok(Lock::Mac) } else { Err(Refusal::NoSandboxExec) }
}

/// What an engine gets after the beginning that all profiles share. Of Homebrew the libraries: an engine that somebody built for himself is linked to
/// them, and ends before its first line without.
static ENGINE: &str = r#"
(allow file-read* file-test-existence (literal "/private/etc/hosts") (literal "/private/etc/resolv.conf") (subpath "/private/etc/ssl"))
(allow file-read* file-test-existence file-map-executable (subpath "/opt/homebrew/opt") (subpath "/opt/homebrew/Cellar") (subpath "/opt/homebrew/lib"))
; that the folders above these are there. What else lies in them is not told
(allow file-read-metadata file-test-existence (path-ancestors "/private/etc/ssl") (path-ancestors "/opt/homebrew/opt"))
; V8 and Cranelift write code and run it; a program that splits in two shares its memory by a name
(allow dynamic-code-generation)
(allow ipc-posix-shm* (ipc-posix-name-prefix "/wsm") (ipc-posix-name-prefix "wsm"))
"#;

/// The profile, and the paths that its parameters stand for.
fn profile(program: &Path, reach: &Reach) -> Result<(String, Vec<(String, PathBuf)>), String> {
    let real = |path: &Path| path.canonicalize().map_err(|e| format!("the lock of the engine: {}", crate::fsio::io_error(path, &e)));
    let mut text = format!("{START}{ENGINE}{SOCKETS}");
    let mut named = vec![("PROGRAM".to_string(), real(program)?)];
    text.push_str("(allow process-exec* file-read* file-test-existence file-map-executable (literal (param \"PROGRAM\")))\n");
    text.push_str("(allow file-read-metadata file-test-existence (path-ancestors (param \"PROGRAM\")))\n");
    let bounds = reach.bounds()?;
    // The path that is compared with the kept places is the one that the rule names, links followed. macOS compares the rule with where a file really
    // lies when the engine opens it, so a link that somebody puts at the path afterwards leads out of the rule.
    let mut place = |path: &Path, rights: &str, by: By| -> Result<(), String> {
        let name = format!("P{}", named.len());
        let real = real(path)?;
        bounds.judge(path, &real, by, &real)?;
        text.push_str(&format!("(allow {rights} (subpath (param \"{name}\")))\n"));
        text.push_str(&format!("(allow file-read-metadata file-test-existence (path-ancestors (param \"{name}\")))\n"));
        named.push((name, real));
        Ok(())
    };
    for path in &reach.read {
        place(path, "file-read* file-test-existence", By::Azci)?;
    }
    for path in &reach.named {
        place(path, "file-read* file-test-existence", By::TheJob)?;
    }
    for path in reach.write.iter().chain(&reach.cache).chain(&reach.loopback) {
        place(path, "file-read* file-write* file-test-existence file-lock file-link file-clone", By::Azci)?;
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
