//! The name of a network in DNS: one name (`main.pages.example.org`, or the name of the one site of a small network) that has an
//! address record for each server of the network, so a browser that finds one address dead tries the next. The owner names it once
//! with `azproxy install --network NAME --dns NAME`; it is kept on the owner's computer (`dns/NETWORK`), and after every change of the
//! members (`install --network`, `remove`) the records the name must have are printed as one line.
//!
//! The owner runs no DNS server: the records are ordinary records at the DNS host of the zone.

use std::{io::Write, net::IpAddr, path::PathBuf};

use azdrive_cli::tools::{exit::Failure, perm};

use crate::{
    args::Parsed,
    home::Home,
    proxylist::ProxyList,
    strict::Lines,
};

/// The first line of the file that names the DNS name of a network.
pub const DNS_HEADER: &str = "azproxy-dns 1";
/// The time to live of the records that are written: five minutes, so a server that leaves is out of the caches soon.
pub const TTL_SECONDS: u32 = 300;

/// What `install` was asked about DNS.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DnsAsk {
    /// The name that gets an address record for each server of the network.
    pub name: Option<String>,
}

impl DnsAsk {
    /// Reads `--dns NAME`.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for a text that is no host name.
    pub fn read(parsed: &Parsed) -> Result<DnsAsk, Failure> {
        let name = parsed.value("dns").map(|name| name.trim_end_matches('.').to_ascii_lowercase());
        if let Some(name) = &name {
            if !crate::store::valid_site_name(name) || !name.contains('.') {
                return Err(Failure::usage(format!("--dns: {name:?} is no host name: lower case letters, digits, - and ., with at least one dot (for example main.pages.example.org)")));
            }
        }
        Ok(DnsAsk { name })
    }
}

fn file(home: &Home, network: &str) -> PathBuf {
    home.dir().join("dns").join(network)
}

/// Keeps `name` as the DNS name of `network`.
///
/// # Errors
///
/// An IO failure (74).
pub fn save_name(home: &Home, network: &str, name: &str) -> Result<(), Failure> {
    let path = file(home, network);
    if let Some(parent) = path.parent() {
        perm::make_private_dir(parent)?;
    }
    perm::write_file(&path, format!("{DNS_HEADER}\nname {name}\n").as_bytes(), 0o600, true)
}

/// The DNS name of `network`, when one was given.
///
/// # Errors
///
/// A config failure (78) for a file that is not exactly this shape.
pub fn name_of(home: &Home, network: &str) -> Result<Option<String>, Failure> {
    let path = file(home, network);
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = perm::read_capped(&path, crate::strict::MAX_BYTES as u64)?;
    let text = String::from_utf8(bytes).map_err(|_| Failure::config("dns-damaged", format!("{} is not text", path.display())))?;
    let mut lines = Lines::new("a DNS name file", &text, DNS_HEADER)?;
    let name = lines.line("name")?.to_string();
    lines.end()?;
    if !crate::store::valid_site_name(&name) {
        return Err(Failure::config("dns-damaged", format!("{}: {name:?} is no host name", path.display())));
    }
    Ok(Some(name))
}

/// The addresses the name must have: every address of every server of the list, with the name of its server, in the order of the list.
#[must_use]
pub fn wanted(list: &ProxyList) -> Vec<(IpAddr, String)> {
    list.members.iter().flat_map(|member| member.addresses.iter().map(|address| (*address, member.name.clone()))).collect()
}

/// `A` or `AAAA`.
#[must_use]
pub fn kind(address: IpAddr) -> &'static str {
    if address.is_ipv4() {
        "A"
    } else {
        "AAAA"
    }
}

/// The line that names the records of `name`: `DNS: NAME has A 203.0.113.10 (fra1), AAAA 2001:db8::10 (fra1); not proxied, TTL 300`.
#[must_use]
pub fn records_line(name: &str, wanted: &[(IpAddr, String)]) -> String {
    if wanted.is_empty() {
        return format!("DNS: {name} has no address record: the network has no server with an address\n");
    }
    let each: Vec<String> = wanted.iter().map(|(address, server)| format!("{} {address} ({server})", kind(*address))).collect();
    format!("DNS: {name} has {}; not proxied, TTL {TTL_SECONDS}\n", each.join(", "))
}

/// After the members of `network` changed: keeps the name that `ask` gives, and prints the records the name of the network must have
/// (`list` is the list that was signed now; `None` for a network that has no server left).
///
/// # Errors
///
/// A failure of the name file (74, 78) or of the output.
pub fn after_change(home: &Home, network: &str, list: Option<&ProxyList>, ask: &DnsAsk, out: &mut dyn Write) -> Result<(), Failure> {
    if let Some(name) = &ask.name {
        save_name(home, network, name)?;
    }
    let Some(name) = name_of(home, network)? else { return Ok(()) };
    let wanted = list.map(wanted).unwrap_or_default();
    out.write_all(records_line(&name, &wanted).as_bytes()).map_err(|error| Failure::io("the output", &error))
}

#[cfg(test)]
#[path = "steer_test.rs"]
mod tests;
