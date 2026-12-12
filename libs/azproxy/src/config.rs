//! `/etc/azproxy/azproxy.conf`: where the proxy keeps its state and where it listens. `install` writes it
//! when it is not there and keeps it when it is (an update keeps the settings); `--port` of `install` is
//! the one flag that rewrites it. The flags of `serve` override a line for one run.

use std::path::PathBuf;

use azdrive_cli::tools::exit::Failure;

use crate::strict::Lines;

/// The first line of the file.
pub const HEADER: &str = "azproxy-config 1";
/// Where the proxy keeps its state on a server.
pub static DEFAULT_ROOT: &str = "/var/lib/azproxy";
/// The default address the proxy listens on: every address, because the pages are public. It is plain HTTP;
/// a TLS front of the owner's belongs in front of it.
pub static DEFAULT_BIND: &str = "0.0.0.0";
/// The default port: one a user without privileges can listen on.
pub const DEFAULT_PORT: u16 = 8080;

/// The settings of one proxy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub root: PathBuf,
    pub bind: String,
    pub port: u16,
    pub poll_seconds: u64,
}

impl Default for Config {
    fn default() -> Config {
        Config { root: PathBuf::from(DEFAULT_ROOT), bind: DEFAULT_BIND.to_string(), port: DEFAULT_PORT, poll_seconds: 30 }
    }
}

/// Whether `bind` can be given to a socket: an IP address, never a name or an option.
#[must_use]
pub fn valid_bind(bind: &str) -> bool {
    bind.parse::<std::net::IpAddr>().is_ok()
}

impl Config {
    /// The text of the file.
    #[must_use]
    pub fn to_text(&self) -> String {
        format!("{HEADER}\nroot {}\nbind {}\nport {}\npoll {}\n", self.root.display(), self.bind, self.port, self.poll_seconds)
    }

    /// Reads the text of the file.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a file that is not exactly this one: a bad number, a root that is not an
    /// absolute path, a bind that is no IP address, a port of 0, a poll outside 5 to 86,400 seconds.
    pub fn parse(text: &str) -> Result<Config, Failure> {
        let mut lines = Lines::new("the config file", text, HEADER)?;
        let root = lines.line("root")?;
        let bind = lines.line("bind")?;
        let port = lines.line("port")?;
        let poll = lines.line("poll")?;
        lines.end()?;
        let bad = |what: &str| Failure::config("config-bad", format!("the config file has a bad {what}"));
        if !root.starts_with('/') || root.contains("..") {
            return Err(bad("root (an absolute path)"));
        }
        if !valid_bind(bind) {
            return Err(bad("bind (an IP address)"));
        }
        let port: u16 = port.parse().ok().filter(|port| *port != 0).ok_or_else(|| bad("port (1 to 65535)"))?;
        let poll_seconds: u64 = poll.parse().ok().filter(|poll| (5..=86_400).contains(poll)).ok_or_else(|| bad("poll (5 to 86400 seconds)"))?;
        Ok(Config { root: PathBuf::from(root), bind: bind.to_string(), port, poll_seconds })
    }
}

#[cfg(test)]
#[path = "config_test.rs"]
mod tests;
