//! The watch of a server: it notices that somebody broke in, and tells it on other servers.
//!
//! What decides something knows no clock, no socket and no kernel:
//! - [`item`]: what a server consists of (services, programs, ports, accounts, keys), as a list that can be compared.
//! - [`share`]: the places of a list with a limit, for each account its own. What finds none is counted and told.
//! - [`judge`]: what the difference between two such lists means, and how much it weighs.
//! - [`alert`]: what is told.
//! - [`signed`]: the texts that are signed: by the owner how a server is meant to be, by a server what it saw and that it is alive.
//! - [`silence`]: which server has stopped sending heartbeats.
//! - [`holes`]: whether an advisory about a program of others touches the version that is used here.
//! - [`board`]: all of it for a person: the one model behind the command line and the windows.
//! - [`prompt`]: an alert as a task for an agent. What an attacker may have written stands in it as data.
//! - [`command`]: the words `azci alert ...` and `azproxy alert ...`.
//!
//! What looks and keeps:
//! - [`files`], [`proc`], [`setuid`]: the files, the processes and the ports of a Linux server.
//! - [`sessions`]: who signed in, as systemd has written it down. A sign-in that no process told is an alert of its own.
//! - [`notice`]: the kernel says that a file changed, or that somebody opened one.
//! - [`canary`]: files that look like keys and that only an intruder opens.
//! - [`machine`]: whether the server itself is in order: its kernel, updates, settings.
//! - [`lookout`]: asks the lists of advisories about the programs of others that are used here.
//! - [`packages`]: whether the package manager put a file there.
//! - [`desk`]: the folder with what this server and the others said. [`numbers`]: which alerts were here, and which stay when there are too many.
//! - [`watch`]: one look after the other. [`tell`]: what it sees goes to the other servers.
//!
//! **What it does not see.** It finds changes. Somebody who changes no file that is looked at, opens no port and lives in a process that was there
//! before is not seen; neither is a process that lives for less than [`watch::EVERY`]. A program below `azproxy serve` or `azrun serve` is known by the unit
//! of systemd when its parent has ended, if the unit has the name of the program. For azci there is no such rule: a job may leave programs behind in the same
//! way. Whoever is root on a server can stop the watch or make it lie: the others notice the silence, not the lie. Of a sign-in it knows the account and the address, not the key: only root can read which key it
//! was. A stolen key that is used from the address of its owner makes the number of the line higher and no new line.
//!
//! **Whom to believe after a break-in.** A server signs its alerts with its own key. If a server is taken over, its own alerts can no longer be
//! believed; those of the others can. Example: `web1` is taken over at 02:14. What `web1` said until then stands on `web2` and stays there. What it
//! says from then on, also "all is well", may come from the attacker. The alerts of `web2` are signed with the key of `web2`, so they still count.

#![forbid(unsafe_code)]

pub mod alert;
pub mod board;
pub mod canary;
pub mod command;
pub mod desk;
pub mod files;
pub mod holes;
pub mod item;
pub mod judge;
pub mod left;
pub mod lookout;
pub mod machine;
pub mod notice;
pub mod numbers;
pub mod packages;
pub mod proc;
pub mod prompt;
pub mod room;
pub mod sessions;
pub mod setuid;
pub mod share;
pub mod signed;
pub mod silence;
pub mod stand;
pub mod tell;
pub mod watch;

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.is_ascii() || text.len() % 2 != 0 {
        return None;
    }
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok()).collect()
}

/// The digest of `data`, as every list of this crate has it: SHA-384 in hexadecimal digits.
#[must_use]
pub fn digest(data: &[u8]) -> String {
    hex(&azul_crypto::hash::hash(azul_crypto::hash::HashRole::Content.alg(), data).bytes)
}

/// `text` with at most `most` bytes, cut between two characters.
pub(crate) fn cut(text: &str, most: usize) -> &str {
    &text[..text.floor_char_boundary(most)]
}

/// Milliseconds since 1970.
#[must_use]
pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| u64::try_from(time.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
#[path = "help_test.rs"]
mod help;
