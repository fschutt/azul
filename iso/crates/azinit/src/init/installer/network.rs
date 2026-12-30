//! What an order asks about the network of the server.
//!
//! In the rescue system of a provider the program `ip` answers. The ISO has no such program, so init writes down what it set up itself, in the words of
//! `ip`, and the process of an order reads that.
//!
//! ```text
//! 1: eth0 inet 203.0.113.7/24 scope global
//! 1: eth0 inet6 2001:db8:0:0:0:0:0:7/64 scope global
//! default via 203.0.113.1 dev eth0
//! ```

use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::{Path, PathBuf},
};

use azlin_node_setup::server::system::Asked;
use azlin_proto::node_json::{Mac, NodeJson};

use crate::{
    init::{net, parse::Lease},
    util::durable::DurableFile,
};

/// The kernel's bit for an IPv6 address that stays (`IFA_F_PERMANENT`), and the one for an address that it changes all the time (`IFA_F_TEMPORARY`).
const STAYS: u32 = 0x80;
const CHANGES: u32 = 0x01;

/// Where in `folder` the answer to this question lies.
#[must_use]
pub fn file(folder: &Path, what: Asked) -> PathBuf {
    folder.join(match what {
        Asked::Addresses => "addresses",
        Asked::Routes => "routes",
        Asked::Routes6 => "routes6",
    })
}

/// The answers to the three questions.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Answers {
    addresses: String,
    routes: String,
    routes6: String,
}

impl Answers {
    /// What init set up from the settings in the ISO.
    #[must_use]
    pub fn here(node: &NodeJson, leases: &[(String, Lease)]) -> Answers {
        let names: Vec<(Mac, String)> = net::interfaces()
            .into_iter()
            .filter_map(|name| {
                let path = Path::new(net::NET_CLASS).join(&name).join("address");
                let mac = std::fs::read_to_string(path).ok()?;
                Some((Mac::try_from(mac.trim().to_string()).ok()?, name))
            })
            .collect();
        // a kernel without IPv6 has no such file
        let six = std::fs::read_to_string("/proc/net/if_inet6").unwrap_or_default();
        Answers::of(node, leases, &names, &six)
    }

    /// `six` is the kernel's list of IPv6 addresses. A network can give one that is not in the settings.
    fn of(
        node: &NodeJson,
        leases: &[(String, Lease)],
        names: &[(Mac, String)],
        six: &str,
    ) -> Answers {
        let mut answers = Answers::default();
        for card in &node.net {
            let Some((_, name)) = names.iter().find(|(mac, _)| *mac == card.card) else {
                continue;
            };
            for fixed in &card.fixed {
                if let IpAddr::V4(ip) = fixed.addr.ip() {
                    answers.address(name, IpAddr::V4(ip), fixed.addr.network().into(), "");
                }
                if let Some(router) = fixed.gw {
                    answers.router(name, router);
                }
            }
        }
        for (name, lease) in leases {
            let length = u32::from(lease.mask).leading_ones();
            answers.address(name, IpAddr::V4(lease.addr), length, " dynamic");
            if let Some(router) = lease.router {
                answers.router(name, IpAddr::V4(router));
            }
        }
        for line in six.lines() {
            if let Some((name, ip, length, by)) = address6(line) {
                answers.address(name, IpAddr::V6(ip), length, by);
            }
        }
        answers
    }

    fn address(&mut self, card: &str, ip: IpAddr, length: u32, by: &str) {
        let kind = if ip.is_ipv4() { "inet" } else { "inet6" };
        self.addresses.push_str(&format!(
            "1: {card} {kind} {ip}/{length} scope global{by}\n"
        ));
    }

    fn router(&mut self, card: &str, router: IpAddr) {
        let routes = if router.is_ipv4() {
            &mut self.routes
        } else {
            &mut self.routes6
        };
        routes.push_str(&format!("default via {router} dev {card}\n"));
    }

    /// Writes them into `folder`.
    ///
    /// # Errors
    ///
    /// The folder cannot be written.
    pub fn write(&self, folder: &Path) -> io::Result<()> {
        for (what, text) in [
            (Asked::Addresses, &self.addresses),
            (Asked::Routes, &self.routes),
            (Asked::Routes6, &self.routes6),
        ] {
            DurableFile::secret(file(folder, what)).replace(text.as_bytes())?;
        }
        Ok(())
    }
}

/// One line of the kernel's list: the address without its colons, the number of the card, the length of the network, the scope (`00`: it counts
/// everywhere), the flags, and the name of the card.
///
/// ```text
/// 20010db8000000000000000000000007 02 40 00 80     eth0
/// ```
fn address6(line: &str) -> Option<(&str, Ipv6Addr, u32, &'static str)> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    let [ip, _, length, "00", flags, name] = fields[..] else {
        return None;
    };
    let ip = u128::from_str_radix(ip, 16).ok()?;
    let length = u32::from_str_radix(length, 16).ok()?;
    let flags = u32::from_str_radix(flags, 16).ok()?;
    if flags & CHANGES != 0 {
        return None;
    }
    let by = if flags & STAYS == 0 { " dynamic" } else { "" };
    Some((name, Ipv6Addr::from(ip), length, by))
}

/// Whether this server has an address that another computer can reach.
#[must_use]
pub fn has_address(node: &NodeJson, leases: &[(String, Lease)]) -> bool {
    !leases.is_empty() || node.net.iter().any(|card| !card.fixed.is_empty())
}

#[cfg(test)]
#[path = "network_test.rs"]
mod tests;
