//! `/etc/azproxy/azproxy.conf`: where the proxy keeps its state and where it listens. `install` writes it
//! when it is not there and keeps it when it is (an update keeps the settings); `--port` and the HTTPS flags of
//! `install` are the flags that rewrite it. The flags of `serve` override a line for one run.
//!
//! `bind` and `port` are the plain listener, which is on this computer's own address only. The lines after `poll` are
//! the public part, and each is optional: `https-bind` and `https-port` (the HTTPS listener), `redirect-port` (plain
//! HTTP on the same address that sends visitors to HTTPS), and `groups` (`hybrid`, the default, or
//! `post-quantum-only`). One more line may follow `poll`: `proxy-from`, the addresses of the balancers in front of this proxy
//! (see [`crate::proxy_protocol`]): a connection from one of them starts with a PROXY protocol v2 header that names the visitor.

use std::path::PathBuf;

use azdrive_cli::tools::exit::{self, Failure};

use crate::{proxy_protocol::Trusted, strict::Lines, tls::Policy};

/// The first line of the file.
pub const HEADER: &str = "azproxy-config 1";
/// Where the proxy keeps its state on a server.
pub static DEFAULT_ROOT: &str = "/var/lib/azproxy";
/// The default address the proxy listens on: this computer only. The proxy speaks plain HTTP, and a
/// plain-HTTP listener on a public address would send every page and every visitor in the clear, so it is
/// refused ([`check_bind`]); a TLS front of the owner's, on the same server, belongs in front of it.
pub static DEFAULT_BIND: &str = "127.0.0.1";
/// The default port: one a user without privileges can listen on.
pub const DEFAULT_PORT: u16 = 8080;

/// The public part: HTTPS, and the redirect to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Https {
    /// The address of the HTTPS listener and of the redirect listener.
    pub bind: String,
    pub port: u16,
    /// The port of plain HTTP that answers with a redirect to HTTPS (and the challenge of the certificate
    /// authority, `acme_site.rs`). `None`: there is none.
    pub redirect_port: Option<u16>,
    pub policy: Policy,
}

/// The settings of one proxy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub root: PathBuf,
    pub bind: String,
    pub port: u16,
    pub poll_seconds: u64,
    /// The balancers in front of the proxy: a connection from one of these addresses starts with a PROXY protocol header that
    /// names the visitor, and that address is the one the cap and the rollout use. Empty: no balancer.
    pub proxy_from: Trusted,
    /// `None`: no HTTPS, only the plain listener on this computer.
    pub https: Option<Https>,
    /// Who may reach the plain listener. It is never in the file: only `azproxy serve --file` sets more than this computer.
    pub exposure: Exposure,
    /// What the servers of a network tell each other for the pages that they keep.
    pub network_pages: NetworkPages,
    /// The folder in memory that the service manager made for the program (`RuntimeDirectory=`). It is never in the file.
    pub runtime: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Config {
        Config { root: PathBuf::from(DEFAULT_ROOT), bind: DEFAULT_BIND.to_string(), port: DEFAULT_PORT, poll_seconds: 60, proxy_from: Trusted::default(), https: None, exposure: Exposure::ThisComputer, network_pages: NetworkPages::USUAL, runtime: None }
    }
}

/// How the servers of a network work together on the pages that they keep. It is set for each server, and a network with both kinds works: a
/// server tells each other one in the way that the other one reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkPages {
    /// Each server makes every page itself, and tells the others that a site was written to ([`crate::peers::tables`]).
    Own,
    /// Each change has a number, so nobody misses one ([`crate::peers::told`]), and a page that one server has is not made by the others
    /// ([`crate::peers::neighbour`]).
    Shared,
}

impl NetworkPages {
    /// What a server does whose config file does not say it.
    pub const USUAL: NetworkPages = NetworkPages::Own;

    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            NetworkPages::Own => "own",
            NetworkPages::Shared => "shared",
        }
    }

    #[must_use]
    pub fn from_word(word: &str) -> Option<NetworkPages> {
        [NetworkPages::Own, NetworkPages::Shared].into_iter().find(|pages| pages.word() == word)
    }

    /// For `azproxy status`.
    #[must_use]
    pub const fn sentence(self) -> &'static str {
        match self {
            NetworkPages::Own => "each server of the network makes its pages itself",
            NetworkPages::Shared => "the servers of the network give each other the pages that they have",
        }
    }
}

/// Who may reach the plain listener. A server's plain listener is for this computer only. `azproxy serve --file` is for
/// debugging, and may be told to listen on the local network, or (with `--public`) anywhere.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Exposure {
    /// Loopback only ([`check_bind`]).
    #[default]
    ThisComputer,
    /// Loopback and the addresses of local networks (private, link-local, unique local).
    LocalNetwork,
    /// Any address.
    Public,
}

/// Checks the address of a plain listener against what it may be reached from.
///
/// # Errors
///
/// A refusal (2, `plain-http-public`) for an address the exposure does not allow.
pub fn check_exposed_bind(bind: &str, exposure: Exposure) -> Result<(), Failure> {
    match exposure {
        Exposure::ThisComputer => check_bind(bind, false),
        Exposure::Public => Ok(()),
        Exposure::LocalNetwork => {
            if bind.parse::<std::net::IpAddr>().is_ok_and(crate::lan::is_lan_address) {
                Ok(())
            } else {
                Err(Failure::new(
                    exit::REFUSED,
                    "plain-http-public",
                    format!("{bind} is not an address of this computer or of a local network, and plain HTTP is not served there unless you give --public (a page would travel in plain text over the internet)"),
                ))
            }
        }
    }
}

/// Whether `bind` can be given to a socket: an IP address, never a name or an option.
#[must_use]
pub fn valid_bind(bind: &str) -> bool {
    azlin_sdt::proxy::valid_bind(bind)
}

/// Whether `bind` is an address of this computer only (`127.0.0.1`, `::1`).
#[must_use]
pub fn is_loopback(bind: &str) -> bool {
    bind.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// The rule for an address to listen on: plain HTTP only on this computer's own address. Any other address needs
/// HTTPS (`tls` is true for the HTTPS listener and for the redirect listener, which serves no content), so a plain
/// listener on a public address is refused with what to do.
///
/// # Errors
///
/// A refusal (2, `plain-http-public`) for an address that is not a loopback address while `tls` is false.
pub fn check_bind(bind: &str, tls: bool) -> Result<(), Failure> {
    if tls || is_loopback(bind) {
        return Ok(());
    }
    Err(Failure::new(
        exit::REFUSED,
        "plain-http-public",
        format!("{bind} is not an address of this computer only, and plain HTTP is never served there: a page would travel in plain text. The plain listener stays on 127.0.0.1 or ::1. A public address is the HTTPS listener (--https-bind, with a certificate: azproxy cert), or a TLS front of yours in front of the plain listener on the same server"),
    ))
}

impl Config {
    /// The text of the file.
    #[must_use]
    pub fn to_text(&self) -> String {
        let mut text = format!("{HEADER}\nroot {}\nbind {}\nport {}\npoll {}\n", self.root.display(), self.bind, self.port, self.poll_seconds);
        if !self.proxy_from.is_empty() {
            text.push_str(&format!("proxy-from {}\n", self.proxy_from.to_text()));
        }
        if let Some(https) = &self.https {
            text.push_str(&format!("https-bind {}\nhttps-port {}\n", https.bind, https.port));
            if let Some(port) = https.redirect_port {
                text.push_str(&format!("redirect-port {port}\n"));
            }
            if https.policy != Policy::Hybrid {
                text.push_str(&format!("groups {}\n", https.policy.word()));
            }
        }
        if self.network_pages != NetworkPages::USUAL {
            text.push_str(&format!("network-pages {}\n", self.network_pages.word()));
        }
        text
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
        let proxy_from = lines.optional("proxy-from")?;
        let https_bind = lines.optional("https-bind")?;
        let https_port = if https_bind.is_some() { Some(lines.line("https-port")?) } else { None };
        let redirect = lines.optional("redirect-port")?;
        let groups = lines.optional("groups")?;
        let network_pages = lines.optional("network-pages")?;
        lines.end()?;
        let bad = |what: &str| Failure::config("config-bad", format!("the config file has a bad {what}"));
        let port_of = |text: &str, what: &str| -> Result<u16, Failure> { text.parse().ok().filter(|port| *port != 0).ok_or_else(|| bad(what)) };
        let proxy_from = match proxy_from {
            Some(text) => Trusted::parse(text).map_err(|why| bad(&format!("proxy-from ({why})")))?,
            None => Trusted::default(),
        };
        let https = match (https_bind, https_port) {
            (Some(bind), Some(port)) => {
                if !valid_bind(bind) {
                    return Err(bad("https-bind (an IP address)"));
                }
                let policy = match groups {
                    Some(word) => Policy::from_word(word).ok_or_else(|| bad("groups (hybrid or post-quantum-only)"))?,
                    None => Policy::Hybrid,
                };
                let redirect_port = redirect.map(|text| port_of(text, "redirect-port (1 to 65535)")).transpose()?;
                Some(Https { bind: bind.to_string(), port: port_of(port, "https-port (1 to 65535)")?, redirect_port, policy })
            }
            _ => {
                if redirect.is_some() || groups.is_some() {
                    return Err(bad("line: redirect-port and groups need https-bind first"));
                }
                None
            }
        };
        let network_pages = match network_pages {
            Some(word) => NetworkPages::from_word(word).ok_or_else(|| bad("network-pages (own or shared)"))?,
            None => NetworkPages::USUAL,
        };
        // The settings of a server with Linux are read on a computer with Windows as well.
        let absolute = root.starts_with('/') || (cfg!(windows) && std::path::Path::new(root).is_absolute());
        if !absolute || root.contains("..") {
            return Err(bad("root (an absolute path)"));
        }
        if !valid_bind(bind) {
            return Err(bad("bind (an IP address)"));
        }
        let port: u16 = port.parse().ok().filter(|port| *port != 0).ok_or_else(|| bad("port (1 to 65535)"))?;
        let poll_seconds: u64 = poll.parse().ok().filter(|poll| (5..=86_400).contains(poll)).ok_or_else(|| bad("poll (5 to 86400 seconds)"))?;
        Ok(Config { root: PathBuf::from(root), bind: bind.to_string(), port, poll_seconds, proxy_from, https, exposure: Exposure::ThisComputer, network_pages, runtime: None })
    }
}

#[cfg(test)]
#[path = "config_test.rs"]
mod tests;
