//! The SSH host key of a rescue system, and the yes that a person gives to it.
//!
//! A new server gets its node.toml over SSH while it runs its provider's rescue system. The file
//! holds the server's keys and its token, so azctl must know that it talks to that server and not to
//! somebody in between. The provider's API names the host key of the rescue system for some servers.
//! For the others (a virtual server at Hetzner, for example) a person compares: the provider's
//! console shows the fingerprint of the key, and azctl shows the one it was given.
//!
//! At a terminal azctl asks. Where nobody can answer (`--json`, `--yes`) the run ends with an error
//! of the kind `host_key` that names the fingerprint, before anything secret was sent. The next run
//! says yes to exactly this key: `--host-key SHA256:...`.
//!
//! A rescue system makes a new host key each time it starts. So a run that ends this way leaves the
//! server in its rescue system and writes down which key it showed ([`Waiting`]), and the next run
//! goes back to it instead of starting the rescue system again, where the key would be another one.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::config;
use super::fleet::{self, Server};
use super::out;
use super::providers::adapter::Rescue;
use super::providers::{Api, Configured};
use super::target::Claimed;

/// A server that waits in its rescue system for a person's yes to its host key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Waiting {
    provider: String,
    server: String,
    ip: String,
    /// The keys it showed, `<type> <base64>` each.
    host_keys: Vec<String>,
}

/// What a person says about the host key of a rescue system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer<'a> {
    /// It is the key with this fingerprint (`--host-key`).
    Is(&'a str),
    /// Ask at the terminal.
    Ask,
    /// Nobody is there to be asked.
    Nobody,
}

impl<'a> Answer<'a> {
    /// The answer a run has: the fingerprint of `--host-key`, else the terminal. A `yes` to the plan
    /// is no answer, since the plan was made before the rescue system showed its key.
    #[must_use]
    pub fn of(named: Option<&'a str>, yes: bool) -> Answer<'a> {
        match named.map(str::trim).filter(|n| !n.is_empty()) {
            Some(fingerprint) => Answer::Is(fingerprint),
            None if !yes && !out::json() && crate::ctx::terminal() => Answer::Ask,
            None => Answer::Nobody,
        }
    }
}

/// The base64 of a fingerprint, which a person may type with or without its `SHA256:`.
fn bare(fingerprint: &str) -> &str {
    let f = fingerprint.trim();
    f.strip_prefix("SHA256:").unwrap_or(f)
}

/// Whether one of the keys with the fingerprints `seen` is the one with `fingerprint`.
fn among(seen: &[String], fingerprint: &str) -> bool {
    seen.iter().any(|s| bare(s) == bare(fingerprint))
}

/// Those of `host_keys` that have this fingerprint.
fn only(host_keys: &[String], fingerprint: &str) -> Vec<String> {
    let is = |line: &&String| {
        among(
            &fleet::fingerprints(std::slice::from_ref(*line)),
            fingerprint,
        )
    };
    host_keys.iter().filter(is).cloned().collect()
}

/// The rescue system of `server`: the one that waits for this `answer`, or a freshly started one,
/// which power-cycles the server.
pub async fn session(
    api: &Api,
    p: &Configured,
    server: &Claimed<Server>,
    ssh_key: Option<&str>,
    answer: Answer<'_>,
) -> anyhow::Result<Rescue> {
    if let Answer::Is(fingerprint) = answer {
        if let Some(keys) = waiting_with(server, fingerprint)? {
            say!(
                "{} still waits in its rescue system with the host key {fingerprint}",
                server.words()
            );
            return Ok(Rescue {
                password: azlin_proto::Secret::default(),
                host_keys: keys,
            });
        }
    }
    forget(server)?;
    fleet::boot_rescue(api, p, server, ssh_key).await
}

/// The host key under which node.toml may go to the rescue system of `server`, whose provider named no
/// key for it and which showed `host_keys`. The rest of the run takes this key alone.
///
/// # Errors
/// A person said no, named another key, or nobody was there to be asked. For the last two the server
/// keeps waiting in its rescue system, and the error (kind `host_key`) names the fingerprint.
pub fn check(
    server: &Claimed<Server>,
    host_keys: &[String],
    answer: Answer<'_>,
) -> anyhow::Result<Vec<String>> {
    let ip = server.ip();
    let seen = fleet::fingerprints(host_keys);
    let shown = if seen.is_empty() {
        "no key that azctl can read".to_string()
    } else {
        seen.join(", ")
    };
    match answer {
        Answer::Is(fingerprint) if among(&seen, fingerprint) => {
            say!("the rescue system on {ip} shows the SSH host key you named ({fingerprint})");
            Ok(only(host_keys, fingerprint))
        }
        Answer::Is(fingerprint) => {
            remember(server, host_keys)?;
            Err(out::err(
                out::HOST_KEY,
                format!(
                    "the rescue system on {ip} shows the SSH host key {shown}, and you named {fingerprint}. A rescue system that was started again has a new key; if the provider's console does not show {shown} for it either, somebody stands between this computer and the server. Only the public disk image was sent. Go on with `--host-key {shown}` when the console shows it",
                ),
            ))
        }
        Answer::Ask => {
            let asked = format!(
                "the rescue system on {ip} shows the SSH host key {shown}, and its provider names none: does the provider's console show the same fingerprint? (No: node.toml with the server's secrets is not sent)"
            );
            if config::confirm(&asked, false)? {
                // every key that the question named
                return Ok(host_keys.to_vec());
            }
            Err(out::err(
                out::REFUSED,
                format!("the rescue system on {ip} shows a host key you did not confirm: node.toml was not sent, only the public disk image was"),
            ))
        }
        Answer::Nobody => {
            remember(server, host_keys)?;
            Err(out::err(
                out::HOST_KEY,
                format!(
                    "is {shown} the SSH host key of the rescue system on {ip}? Its provider names none, so compare it with the fingerprint in the provider's console. Only the public disk image was sent; the server waits in its rescue system. Go on with `--host-key {shown}`"
                ),
            ))
        }
    }
}

/// The file in which a waiting rescue system is written down.
fn file(server: &Server) -> anyhow::Result<PathBuf> {
    let name = format!("{}-{}", server.provider, server.id);
    anyhow::ensure!(
        name.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "{name:?} is no name for a file"
    );
    Ok(config::config_dir()
        .join("rescue-waiting")
        .join(format!("{name}.json")))
}

fn remember(server: &Claimed<Server>, host_keys: &[String]) -> anyhow::Result<()> {
    let of = server.get();
    let waiting = Waiting {
        provider: of.provider.clone(),
        server: of.id.clone(),
        ip: server.ip().to_string(),
        host_keys: host_keys.to_vec(),
    };
    config::write_private(&file(of)?, &serde_json::to_vec_pretty(&waiting)?)
}

/// The keys of the rescue system that `server` waits in, when `fingerprint` is one of theirs.
fn waiting_with(
    server: &Claimed<Server>,
    fingerprint: &str,
) -> anyhow::Result<Option<Vec<String>>> {
    let path = file(server.get())?;
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(anyhow::anyhow!("{}: {e}", path.display())),
    };
    let waiting: Waiting =
        serde_json::from_slice(&bytes).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    let ours = waiting.provider == server.get().provider
        && waiting.server == server.get().id
        && waiting.ip == server.ip();
    let keys = only(&waiting.host_keys, fingerprint);
    Ok((ours && !keys.is_empty()).then_some(keys))
}

/// The server left its rescue system, or is about to start it again.
pub fn forget(server: &Claimed<Server>) -> anyhow::Result<()> {
    let path = file(server.get())?;
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(anyhow::anyhow!("{}: {e}", path.display())),
    }
}

#[cfg(test)]
#[path = "rescue_tests.rs"]
mod tests;
