//! The local network, for debugging: `azproxy discover` asks who is there and `azproxy announce` answers. The question and the answer are
//! the ones of [`azlin_lan`], which azci and AzWorkspace use too; here are the failures and the lines of the command.

use std::{net::UdpSocket, sync::atomic::AtomicBool};

use azdrive_cli::tools::exit::{self, Failure};
pub use azlin_lan::{is_lan_address, AnnounceSettings, Announced, Announcement, DiscoverSettings, Found, ANNOUNCE_SECONDS, ANNOUNCE_SECONDS_MAX, DISCOVER_SECONDS, DISCOVER_SECONDS_MAX, MAX_FOUND, PORT};
use azlin_lan::LanError;

fn failure(error: LanError) -> Failure {
    let text = error.to_string();
    match error {
        LanError::InUse(_) => Failure::new(exit::REFUSED, "lan-port-taken", text),
        LanError::NotPlain(_) => Failure::usage(text),
        LanError::NotSent(_) => Failure::new(exit::FAILED, "lan-send", text),
        LanError::Io(_) => Failure::new(exit::FAILED, "io", text),
    }
}

/// Asks the local network who is there.
///
/// # Errors
///
/// A failure when the socket cannot be made or when the question could be sent to none of the targets.
pub fn discover(settings: &DiscoverSettings) -> Result<Vec<Found>, Failure> {
    azlin_lan::discover(settings).map_err(failure)
}

/// The lines `azproxy discover` prints.
#[must_use]
pub fn found_text(found: &[Found], seconds: u64) -> String {
    if found.is_empty() {
        return format!("nobody answered in {seconds} seconds\nNext: on the other machine run: azproxy announce\n");
    }
    let mut text = String::new();
    for one in found {
        let proxy = if one.announcement.port == 0 { String::new() } else { format!("  proxy on port {}", one.announcement.port) };
        text.push_str(&format!("{:<16} {:<15}  ssh {}{proxy}  {} {}\n", one.announcement.name, one.address, one.announcement.ssh_port, one.announcement.program, one.announcement.version));
    }
    text.push_str(&format!("Next: azproxy install --ssh USER@{} --lan\n", found[0].announcement.name));
    text
}

/// `azproxy discover --json`.
#[must_use]
pub fn found_json(found: &[Found], seconds: u64) -> serde_json::Value {
    let rows: Vec<serde_json::Value> = found
        .iter()
        .map(|one| {
            serde_json::json!({
                "name": one.announcement.name,
                "address": one.address.to_string(),
                "ssh_port": one.announcement.ssh_port,
                "port": one.announcement.port,
                "program": one.announcement.program,
                "version": one.announcement.version,
            })
        })
        .collect();
    serde_json::json!({ "seconds": seconds, "found": rows })
}

/// Answers the questions of the local network until the time is over or `stop` is set.
///
/// # Errors
///
/// A usage failure (64) for a name that cannot be announced, a refusal (2) when the port is in use (another announcer on
/// this computer), a failure for any other socket error.
pub fn announce(settings: &AnnounceSettings, me: &Announcement, stop: &AtomicBool, log: &mut dyn FnMut(&str)) -> Result<Announced, Failure> {
    azlin_lan::announce(settings, me, stop, log).map_err(failure)
}

/// Checks that what is announced can be read back.
///
/// # Errors
///
/// A usage failure (64) for a name or a program that cannot be announced.
pub fn check_announcement(me: &Announcement) -> Result<(), Failure> {
    azlin_lan::check_announcement(me).map_err(failure)
}

/// [`announce`] on a socket that is bound already.
///
/// # Errors
///
/// As [`announce`], without the port that is in use.
pub fn announce_on(socket: UdpSocket, join_group: bool, seconds: u64, me: &Announcement, stop: &AtomicBool, log: &mut dyn FnMut(&str)) -> Result<Announced, Failure> {
    azlin_lan::announce_on(socket, join_group, seconds, me, stop, log).map_err(failure)
}

#[cfg(test)]
#[path = "lan_test.rs"]
mod tests;
