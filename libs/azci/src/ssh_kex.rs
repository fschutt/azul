//! The key exchanges ssh offers a node: the post-quantum rule of AzWorkspace and azproxy.
//!
//! ssh offers the exchanges of [`azul_crypto::compat::SSH_KEX`], strongest first: `mlkem768x25519-sha256`, then
//! `sntrup761x25519-sha512` (and its older name with `@openssh.com`), out of the ones the ssh of this computer knows. A node that
//! offers none of them is refused, and the refusal names what it offers. A node added with `--allow-classical-kex` gets the same
//! exchanges first and then the classical default of ssh; the install of such a node says in one line when it used a classical one.
//! The choice is kept in the file of the node (`kex=classical`).

use std::process::{Command, Stdio};

use azul_crypto::compat::SSH_KEX;

/// The flag of `azci install --ssh` (and `node add`) that lets a node without a post-quantum key exchange be reached with a classical
/// one. The same word as AzWorkspace's and azproxy's.
pub const FLAG: &str = "--allow-classical-kex";

/// The exchanges ssh offers one node.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kex {
    /// The node was added with [`FLAG`]: after the post-quantum exchanges ssh may use its classical default.
    pub allow_classical: bool,
    /// The exchanges the ssh of this computer knows (`ssh -Q kex`); `None` before it was asked. Then ssh is given every post-quantum
    /// name, and an ssh that lacks one of them refuses to start.
    pub known: Option<Vec<String>>,
}

impl Kex {
    /// The exchanges for the ssh of this computer.
    ///
    /// # Errors
    ///
    /// Without the flag, when this ssh knows no post-quantum exchange: see [`option`].
    pub fn of_this_computer(allow_classical: bool) -> Result<Kex, String> {
        let known = local_names();
        option(&known, allow_classical)?;
        Ok(Kex { allow_classical, known: Some(known) })
    }

    /// The `-o` value for ssh: `KexAlgorithms=...`, or none when ssh keeps its own default (the flag, with an ssh that knows no
    /// post-quantum exchange).
    #[must_use]
    pub fn ssh_option(&self) -> Option<String> {
        let known = self.known.as_deref().unwrap_or_default();
        // an ssh that knows no post-quantum exchange and has no flag was refused by `of_this_computer`; here it is given every
        // post-quantum name and refuses to start
        option(known, self.allow_classical).unwrap_or_else(|_| option(&[], false).ok().flatten())
    }
}

/// The `KexAlgorithms` option: the post-quantum exchanges out of `known` (the answer of `ssh -Q kex`; empty when it is not known),
/// and with `allow_classical` the classical default of ssh after them (`^` puts the list in front of the default).
///
/// # Errors
///
/// Without `allow_classical`, when `known` names no post-quantum exchange: the sentence says to update OpenSSH or to give [`FLAG`].
pub fn option(known: &[String], allow_classical: bool) -> Result<Option<String>, String> {
    let strong: Vec<&str> = SSH_KEX.iter().map(|(name, _)| *name).filter(|name| known.is_empty() || known.iter().any(|k| k == name)).collect();
    match (strong.is_empty(), allow_classical) {
        (true, false) => Err(format!(
            "the ssh of this computer knows no post-quantum key exchange ({}); update OpenSSH (9.0 or later), or give {FLAG} to reach a node with a classical one",
            post_quantum_names()
        )),
        (true, true) => Ok(None),
        (false, false) => Ok(Some(format!("KexAlgorithms={}", strong.join(",")))),
        (false, true) => Ok(Some(format!("KexAlgorithms=^{}", strong.join(",")))),
    }
}

/// Whether `kex` is one of the post-quantum exchanges.
#[must_use]
pub fn is_post_quantum(kex: &str) -> bool {
    SSH_KEX.iter().any(|(name, _)| *name == kex)
}

fn post_quantum_names() -> String {
    SSH_KEX.iter().map(|(name, _)| *name).filter(|name| !name.ends_with("@openssh.com")).collect::<Vec<_>>().join(", ")
}

/// The names `ssh -Q kex` printed, one per line.
#[must_use]
pub fn parse_query(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && line.len() <= 80 && line.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-@._".contains(&b)))
        .map(str::to_string)
        .collect()
}

/// The exchanges the ssh of this computer knows; empty when ssh cannot be asked.
fn local_names() -> Vec<String> {
    Command::new("ssh")
        .args(["-Q", "kex"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| parse_query(&String::from_utf8_lossy(&out.stdout)))
        .unwrap_or_default()
}

/// The exchange a connection used, from the debug lines of ssh (`debug1: kex: algorithm: ...`).
#[must_use]
pub fn negotiated(log: &str) -> Option<String> {
    log.lines().find_map(|line| line.split_once("kex: algorithm:").map(|(_, name)| name.trim().to_string())).filter(|name| !name.is_empty())
}

/// The one line for a node whose connection used `kex`, a classical exchange; none for a post-quantum one or an unknown one.
#[must_use]
pub fn classical_line(node: &str, kex: Option<&str>) -> Option<String> {
    kex.filter(|name| !is_post_quantum(name))
        .map(|name| format!("node {node} offers no post-quantum key exchange: this connection used the classical {name} ({FLAG})"))
}

/// Why the first connection to `login` failed, from what ssh printed: the lines that are not debug lines, and for a node that offers
/// no post-quantum exchange a sentence that names what it offers and the flag.
#[must_use]
pub fn failure(login: &str, stderr: &str) -> String {
    let said: Vec<&str> = stderr.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("debug")).collect();
    if let Some(offer) = said.iter().find(|line| line.contains("no matching key exchange method found")).map(|line| line.split_once("Their offer:").map_or("", |(_, offer)| offer.trim())) {
        return format!("{login} offers no post-quantum key exchange (it offers: {offer}); update its OpenSSH (9.0 or later), or add it with {FLAG}");
    }
    match said.last() {
        Some(last) => format!("ssh to {login} failed: {last}"),
        None => format!("ssh to {login} failed"),
    }
}

#[cfg(test)]
#[path = "ssh_kex_test.rs"]
mod tests;
