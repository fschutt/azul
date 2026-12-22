//! `--host-key SHA256:...`: the ssh host key that a person read on the other machine. The key with that fingerprint goes into the
//! `known_hosts` of the store before ssh connects, and from then on ssh takes that key for the machine and no other. AzWorkspace keeps the
//! keys that a person confirmed in the same file, so a machine that was confirmed in one of the two is confirmed in both.

use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

use crate::{fsio, node, private};

/// `SHA256:` and the 43 characters of an unpadded base64, as `ssh-keygen -l` prints a key.
pub fn valid_fingerprint(text: &str) -> bool {
    text.strip_prefix("SHA256:")
        .is_some_and(|rest| rest.len() == 43 && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/'))
}

/// The fingerprint in the answer of `ssh-keygen -lf -`: `256 SHA256:... host (ED25519)`.
fn fingerprint_in(answer: &str) -> Option<&str> {
    answer.split_whitespace().find(|w| valid_fingerprint(w))
}

/// How the keys of a machine are read: `ssh-keyscan` and `ssh-keygen`, or a made-up machine in a test.
pub(crate) struct Tools<'a> {
    /// The lines of `known_hosts` for the keys that the machine shows.
    pub scan: &'a dyn Fn() -> Result<String, String>,
    /// The fingerprint of such a line.
    pub fingerprint_of: &'a dyn Fn(&str) -> Option<String>,
}

/// The type and the key of a line of `known_hosts`, without its hosts.
fn key_of(line: &str) -> Option<(&str, &str)> {
    let mut words = line.split_whitespace().skip(1);
    Some((words.next()?, words.next()?))
}

/// Pins the key with the fingerprint `wanted` for the host of `login` at `port` in the `known_hosts` of the store at `root`.
pub(crate) fn confirm_with(root: &Path, login: &str, port: u16, wanted: &str, tools: &Tools) -> Result<(), String> {
    if !valid_fingerprint(wanted) {
        return Err(format!("--host-key {wanted:?} is not SHA256: and 43 characters, as ssh-keygen -lf prints it"));
    }
    let answer = (tools.scan)()?;
    let shown: Vec<(&str, String)> = answer
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .filter_map(|line| Some((line, (tools.fingerprint_of)(line)?)))
        .collect();
    let Some((line, _)) = shown.iter().find(|(_, fingerprint)| fingerprint == wanted) else {
        let seen: Vec<&str> = shown.iter().map(|(_, fingerprint)| fingerprint.as_str()).collect();
        return Err(format!(
            "the machine shows no key with that fingerprint (it shows {}): it is not the machine you meant, or the fingerprint is of another key. Nothing was sent",
            if seen.is_empty() { "none".to_string() } else { seen.join(", ") }
        ));
    };
    let (kind, key) = key_of(line).ok_or("ssh-keyscan answered a line that is no key")?;
    let name = node::pinned_name(login, port);
    let file = root.join("known_hosts");
    private::make_folder(root).map_err(|e| fsio::io_error(root, &e))?;
    fsio::locked(&file, || {
        let before = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(fsio::io_error(&file, &e)),
        };
        let pinned: Vec<(&str, &str)> = before.lines().filter(|l| node::names_host(l, &name)).filter_map(key_of).collect();
        if pinned.contains(&(kind, key)) {
            return Ok(());
        }
        if !pinned.is_empty() {
            return Err(format!(
                "another key was confirmed for this machine before. Nothing was sent. When the machine was set up again, take the old one out: ssh-keygen -f '{}' -R '{name}'",
                file.display()
            ));
        }
        let newline = if before.is_empty() || before.ends_with('\n') { "" } else { "\n" };
        fsio::write_whole(&file, format!("{before}{newline}{name} {kind} {key}\n"))
    })
}

/// [`confirm_with`] the programs of ssh on this computer.
pub fn confirm(root: &Path, login: &str, port: u16, wanted: &str) -> Result<(), String> {
    let host = login.rsplit_once('@').map_or(login, |(_, host)| host);
    confirm_with(root, login, port, wanted, &Tools { scan: &|| keyscan(host, port), fingerprint_of: &keygen_fingerprint })
}

fn keyscan(host: &str, port: u16) -> Result<String, String> {
    // a host that starts with `-` would be an option of ssh-keyscan (-f reads a file)
    if host.is_empty() || host.starts_with('-') || host.contains(char::is_whitespace) {
        return Err(format!("{host:?} is empty, starts with a dash or holds a space"));
    }
    let out = Command::new("ssh-keyscan")
        .args(["-T", "8", "-p", &port.to_string(), "-t", "ed25519,ecdsa,rsa", "--", host])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("ssh-keyscan: {e}"))?;
    if out.stdout.is_empty() {
        return Err(format!("ssh-keyscan got no key from {host}:{port}"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn keygen_fingerprint(line: &str) -> Option<String> {
    let mut child = Command::new("ssh-keygen").args(["-lf", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    child.stdin.take()?.write_all(format!("{line}\n").as_bytes()).ok()?;
    let out = child.wait_with_output().ok()?;
    fingerprint_in(&String::from_utf8_lossy(&out.stdout)).map(str::to_string)
}

#[cfg(test)]
#[path = "host_key_test.rs"]
mod tests;
