//! "Replace": a key file of `~/.ssh` that the ssh config's hosts use is replaced by a new key, on
//! each of those hosts, with the person's own `ssh` and the old key:
//!
//! 1. each host says its OpenSSH version; the new key is the strongest all of them take;
//! 2. the new key is written beside the old one (`<file>.azlin-new`, mode 0600);
//! 3. on each host the new public line is added (with the old key), then a sign-in with the new key
//!    alone is tested;
//! 4. when one host fails, the new line is taken out again where it got in, the new files are
//!    removed, and nothing else changed;
//! 5. when all passed, the old line is removed on each host (with the new key), and the new key
//!    takes the old file's place (the old one overwritten and removed).

use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use crate::{
    ssh::Output,
    ssh_keys::{generate_as, openssh_version, strongest_for},
    ssh_move::MoveFs,
    ssh_upgrade::{add_line_script, remove_line_script, SIGNED_IN_SCRIPT},
    words::{Outcome, Words},
};

/// Hosts one replace goes to at most.
pub const MAX_HOSTS: usize = 32;

/// Runs a script on a host of the ssh config with one key file.
pub trait HostShell {
    /// The output of `script` on `host` signed in with `identity` only.
    ///
    /// # Errors
    ///
    /// The last line `ssh` wrote when it did not sign in.
    fn run(&self, host: &str, identity: &Path, script: &str) -> Result<Output, String>;
}

/// The person's own `ssh`: batch mode, only the given key, no agent.
pub struct SshShell;

impl HostShell for SshShell {
    fn run(&self, host: &str, identity: &Path, script: &str) -> Result<Output, String> {
        if host.is_empty() || host.starts_with('-') || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("host".to_string());
        }
        let mut child = azlin_start_mode::no_console_window(&mut Command::new("ssh"))
            .args(["-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes", "-o", "IdentityAgent=none", "-o", "ConnectTimeout=10", "-i"])
            .arg(identity)
            .args(["--", host, "sh", "-s"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(script.as_bytes());
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        let stdout = String::from_utf8_lossy(&out.stdout).chars().take(64 * 1024).collect();
        let stderr: String = String::from_utf8_lossy(&out.stderr).chars().take(64 * 1024).collect();
        if out.status.code() == Some(255) {
            return Err(stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("ssh failed").chars().take(200).collect());
        }
        Ok(Output { code: out.status.code().unwrap_or(-1), stdout, stderr, ..Output::default() })
    }
}

/// The script that names the OpenSSH version of a host.
pub const VERSION_SCRIPT: &str = "echo \"OPENSSH=$( { /usr/sbin/sshd -V 2>&1; sshd -V 2>&1; ssh -V 2>&1; } | grep -m1 -o 'OpenSSH_[0-9][0-9.p]*' || true)\"\n";

/// What happened on one host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostResult {
    pub host: String,
    /// `None`: done. Otherwise what went wrong.
    pub problem: Option<String>,
}

/// The outcome of a replace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rotated {
    /// Each host's result, in the order of the hosts.
    pub hosts: Vec<HostResult>,
    /// The new key took the old file's place.
    pub replaced: bool,
    /// The new key's type.
    pub algorithm: String,
    /// The new public line, when the key was replaced.
    pub public_line: Option<String>,
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn marker<'a>(out: &'a Output, name: &str) -> Option<&'a str> {
    out.stdout.lines().rev().find_map(|l| l.trim().strip_prefix(name))
}

/// Replaces the key in `file` on `hosts` (see the module).
///
/// # Errors
///
/// `azworkspace-rotate-no-hosts`, `azworkspace-rotate-too-many`, `azworkspace-rotate-write-failed`.
/// A host that fails is no error: [`Rotated::replaced`] is false and its [`HostResult`] says why.
pub fn rotate(shell: &dyn HostShell, fs: &dyn MoveFs, file: &Path, old_public_line: &str, hosts: &[String]) -> Outcome<Rotated> {
    if hosts.is_empty() {
        return Err(Words::new("azworkspace-rotate-no-hosts"));
    }
    if hosts.len() > MAX_HOSTS {
        return Err(Words::new("azworkspace-rotate-too-many").arg("max", MAX_HOSTS));
    }
    let write_failed = |e: &dyn std::fmt::Display| Words::new("azworkspace-rotate-write-failed").arg("path", file.display().to_string()).arg("reason", e.to_string());
    // 1. the strongest type every host takes (a host that does not answer takes the weaker)
    let versions: Vec<String> = hosts.iter().map(|h| shell.run(h, file, VERSION_SCRIPT).ok().and_then(|o| marker(&o, "OPENSSH=").map(str::to_string)).unwrap_or_default()).collect();
    let oldest = versions.iter().min_by_key(|v| openssh_version(v).unwrap_or((0, 0))).cloned().unwrap_or_default();
    let comment = old_public_line.split_whitespace().nth(2).unwrap_or("azlin-workspace");
    let pair = generate_as(comment, strongest_for(&oldest))?;
    let algorithm = pair.public_line.split_whitespace().next().unwrap_or_default().to_string();
    // 2. the new files beside the old ones
    let new_file = with_suffix(file, ".azlin-new");
    let new_pub = with_suffix(file, ".azlin-new.pub");
    let _ = fs.wipe(&new_file);
    let _ = fs.wipe(&new_pub);
    fs.write_new(&new_file, pair.private_pem.as_bytes()).map_err(|e| write_failed(&e))?;
    fs.write_new(&new_pub, format!("{}\n", pair.public_line).as_bytes()).map_err(|e| write_failed(&e))?;
    // 3. add and test on each host
    let add = add_line_script(&pair.public_line)?;
    let mut results = Vec::new();
    let mut added = Vec::new();
    for host in hosts {
        let problem = match shell.run(host, file, &add) {
            Err(e) => Some(e),
            Ok(out) if !matches!(marker(&out, "AZ-KEY="), Some("added" | "there")) => Some(format!("exit {}", out.code)),
            Ok(_) => {
                added.push(host.clone());
                match shell.run(host, &new_file, SIGNED_IN_SCRIPT) {
                    Ok(out) if out.stdout.lines().any(|l| l.trim() == "AZ-SIGNED-IN=1") => None,
                    Ok(out) => Some(format!("exit {}", out.code)),
                    Err(e) => Some(e),
                }
            }
        };
        results.push(HostResult { host: host.clone(), problem });
    }
    if results.iter().any(|r| r.problem.is_some()) {
        // 4. back: the new line out again where it got in, the new files away
        let take_out = remove_line_script(&pair.public_line, old_public_line)?;
        for host in &added {
            let _ = shell.run(host, file, &take_out);
        }
        let _ = fs.wipe(&new_file);
        let _ = fs.wipe(&new_pub);
        return Ok(Rotated { hosts: results, replaced: false, algorithm, public_line: None });
    }
    // 5. the old line out (signed in with the new key), then the files
    let remove_old = remove_line_script(old_public_line, &pair.public_line)?;
    for (host, result) in hosts.iter().zip(results.iter_mut()) {
        match shell.run(host, &new_file, &remove_old) {
            Ok(out) if marker(&out, "AZ-KEY=") == Some("removed") => {}
            Ok(out) => result.problem = Some(format!("old line kept: exit {}", out.code)),
            Err(e) => result.problem = Some(format!("old line kept: {e}")),
        }
    }
    fs.wipe(file).map_err(|e| write_failed(&e))?;
    fs.write_new(file, pair.private_pem.as_bytes()).map_err(|e| write_failed(&e))?;
    let pub_file = with_suffix(file, ".pub");
    let _ = fs.wipe(&pub_file);
    fs.write_new(&pub_file, format!("{}\n", pair.public_line).as_bytes()).map_err(|e| write_failed(&e))?;
    let _ = fs.wipe(&new_file);
    let _ = fs.wipe(&new_pub);
    Ok(Rotated { hosts: results, replaced: true, algorithm, public_line: Some(pair.public_line) })
}

#[cfg(test)]
#[path = "ssh_rotate_test.rs"]
mod ssh_rotate_test;
