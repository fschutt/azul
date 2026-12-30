//! What the door of a run sends on to the internet (`door.rs`).
//!
//! The name is looked up here and not in the guest, and only a public address is used: a name that leads into the network of this machine leads
//! nowhere. TLS is checked as everywhere in azci: with the roots of the web without what is blocked on this machine, and with a post-quantum key exchange unless the owner of the machine
//! has approved the older one for that host. No redirect is followed: the guest asks for the next address, and the door looks at that too.

use std::{
    io::Read,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    time::Duration,
};

use azlin_tls::{
    agents::{connector, Agents},
    trust::Trust,
    ClientTls,
};
use ureq::{
    http,
    unversioned::{
        resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver},
        transport::NextTimeout,
    },
    SendBody,
};

/// A request that leaves.
pub struct Sending<'a> {
    pub host: &'a str,
    pub port: u16,
    pub method: &'a str,
    pub target: &'a str,
    pub headers: &'a [(String, String)],
    /// `None`: it has no body.
    pub body: Option<&'a mut dyn Read>,
}

/// What came back. The body is read while it comes.
pub struct Came {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Box<dyn Read>,
}

/// The internet, or what a test puts in its place.
pub trait World: Send + Sync {
    fn send(&self, call: Sending<'_>) -> Result<Came, String>;
}

/// Whether the door leads a job to this address: one of the internet that is not of this machine or its network. Every way out asks this one question, the
/// requests that azci sends for a job and the connections that it only passes on.
pub fn is_outside(address: IpAddr) -> bool {
    outside(address, is_of_this_network)
}

fn outside(address: IpAddr, is_ours: impl Fn(IpAddr) -> bool) -> bool {
    is_public(address) && !is_ours(address)
}

/// Whether a public address is one of this machine or of a network that it stands in: what listens there does not expect the internet. A router
/// keeps that away from the devices of a house, and a job stands behind it.
fn is_of_this_network(address: IpAddr) -> bool {
    let read = |file: &str| std::fs::read_to_string(file).unwrap_or_default();
    // `::ffff:203.0.113.5` is 203.0.113.5 in the writing of IPv6
    match address.to_canonical() {
        IpAddr::V4(v4) => in_a_route(v4, &read("/proc/net/route")) || std::net::UdpSocket::bind((v4, 0)).is_ok(),
        IpAddr::V6(v6) => in_a_prefix(v6, &read("/proc/net/if_inet6")) || std::net::UdpSocket::bind((v6, 0)).is_ok(),
    }
}

/// Lines of /proc/net/if_inet6: the address in 32 hex digits, the number of the interface, the length of its prefix, ...
fn in_a_prefix(address: std::net::Ipv6Addr, lines: &str) -> bool {
    lines.lines().any(|line| {
        let words: Vec<&str> = line.split_whitespace().collect();
        let (Some(Ok(own)), Some(Ok(length))) = (words.first().map(|word| u128::from_str_radix(word, 16)), words.get(2).map(|word| u32::from_str_radix(word, 16))) else { return false };
        // a prefix that is no network of devices (a tunnel says 0) names the address alone
        let shift = 128 - if (1..=128).contains(&length) { length } else { 128 };
        own >> shift == u128::from(address) >> shift
    })
}

/// Lines of /proc/net/route: the interface, the network, its gateway (none for one that this machine stands in), four numbers, the mask.
fn in_a_route(address: std::net::Ipv4Addr, lines: &str) -> bool {
    lines.lines().skip(1).any(|line| {
        let words: Vec<&str> = line.split_whitespace().collect();
        let number = |at: usize| words.get(at).and_then(|word| u32::from_str_radix(word, 16).ok()).map(u32::swap_bytes);
        matches!((number(1), number(2), number(7)), (Some(network), Some(0), Some(mask)) if mask != 0 && u32::from(address) & mask == network)
    })
}

/// Whether an address is one of the internet: not of this machine, of a home or office network, of a carrier or of nothing.
fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => is_public_4(v4),
        IpAddr::V6(v6) => {
            let part = v6.segments();
            let inner = |high: u16, low: u16| is_public_4(Ipv4Addr::from((u32::from(high) << 16) | u32::from(low)));
            match part {
                // an older address inside of a new one
                [0, 0, 0, 0, 0, 0xffff, high, low] | [0x64, 0xff9b, 0, 0, 0, 0, high, low] => inner(high, low),
                [0x2002, high, low, ..] => inner(high, low),
                // of the documents, of tunnels, of names that are keys
                [0x2001, 0xdb8, ..] | [0x3fff, 0..=0xfff, ..] => false,
                [0x2001, second, ..] if second < 0x200 => false,
                _ => part[0] & 0xe000 == 0x2000 && v6 != Ipv6Addr::UNSPECIFIED,
            }
        }
    }
}

/// Addresses that look like ones of the internet and lead to the platform below a rented machine: the settings and the keys of that machine, or the
/// inner services of the provider. The other ones of that kind are in the ranges of [`is_public_4`]: 169.254.0.0/16 (AWS, Google, Azure, Oracle and most
/// others), 100.100.100.200 (Alibaba), and for IPv6 fd00:ec2::254 (AWS), fd20:ce::254 (Google), fd00:c1::a9fe:a9fe (Oracle), fd00:42::42 (Scaleway).
static OF_A_CLOUD: [(Ipv4Addr, u32); 3] = [
    // Azure, "a virtual public IP address": learn.microsoft.com/azure/virtual-network/what-is-ip-address-168-63-129-16
    (Ipv4Addr::new(168, 63, 129, 16), 32),
    // IBM Cloud, the service endpoints: cloud.ibm.com/docs/vpc?topic=vpc-service-endpoints-for-vpc
    (Ipv4Addr::new(161, 26, 0, 0), 16),
    (Ipv4Addr::new(166, 8, 0, 0), 14),
];

fn is_public_4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    let is_of = |(network, length): &(Ipv4Addr, u32)| (u32::from(address) ^ u32::from(*network)) >> (32 - length) == 0;
    !(OF_A_CLOUD.iter().any(is_of)
        || address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_multicast()
        || address.is_documentation()
        || a == 0
        || a >= 240
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 88 && c == 99)
        || (a == 198 && (18..20).contains(&b)))
}

/// The names of the internet with their addresses outside of this network only ([`is_outside`]). The connection goes to the addresses that were looked at, so a name that has
/// another address a moment later gains nothing.
#[derive(Debug, Default)]
struct PublicOnly(DefaultResolver);

impl Resolver for PublicOnly {
    fn resolve(&self, uri: &http::Uri, config: &ureq::config::Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = self.0.resolve(uri, config, timeout)?;
        let mut kept = self.empty();
        found.iter().filter(|address| is_outside(address.ip())).for_each(|address| kept.push(*address));
        if kept.is_empty() {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(kept)
    }
}

/// GitHub's servers offer no hybrid key exchange (looked at on 22 December 2026).
static GITHUB: [&str; 8] = [
    "github.com", "api.github.com", "uploads.github.com", "codeload.github.com", "raw.githubusercontent.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com", "github-releases.githubusercontent.com",
];
static GITHUB_REASON: &str = "the servers of GitHub offer no hybrid key exchange";
static APPROVED_REASON: &str = "the owner of the machine approved it in azci.json";

pub struct Web(Agents);

impl Web {
    /// `classical` are the hosts that the owner has approved an older key exchange for.
    pub fn new(classical: &[String]) -> Result<Web, String> {
        let mut policy = ClientTls::strict();
        let approved = classical.iter().map(|host| (host.as_str(), APPROVED_REASON));
        for (host, reason) in GITHUB.iter().map(|host| (*host, GITHUB_REASON)).chain(approved.filter(|(host, _)| !GITHUB.contains(host))) {
            policy = policy.allowing(host, reason, "azci", azlin_tls::unix_now()).map_err(|why| format!("{host} cannot be allowed a classical key exchange: {why:?}"))?;
        }
        Ok(Web(Agents::trusting(&Trust::public_of_this_person(), policy, |tls| {
            // a proxy in the environment of azci would look the name up itself
            let config = ureq::Agent::config_builder()
                .tls_config(tls)
                .https_only(true)
                .http_status_as_error(false)
                .max_redirects(0)
                .proxy(None)
                .allow_non_standard_methods(true)
                .user_agent("")
                .accept("")
                .accept_encoding("")
                .timeout_resolve(Some(Duration::from_secs(20)))
                .timeout_connect(Some(Duration::from_secs(30)))
                .timeout_recv_response(Some(Duration::from_secs(600)))
                .build();
            ureq::Agent::with_parts(config, connector(64), PublicOnly::default())
        })))
    }
}

impl World for Web {
    fn send(&self, call: Sending<'_>) -> Result<Came, String> {
        let port = if call.port == 443 { String::new() } else { format!(":{}", call.port) };
        let url = format!("https://{}{port}{}", call.host, call.target);
        let mut request = http::Request::builder().method(call.method).uri(&url);
        for (name, value) in call.headers {
            request = request.header(name, value);
        }
        // the address can hold a secret: no message shows it
        let bad = |_: http::Error| format!("the request to {} cannot be sent as it is", call.host);
        let agent = self.0.for_url(&format!("https://{}/", call.host));
        let answer = match call.body {
            Some(mut body) => agent.run(request.body(SendBody::from_reader(&mut body)).map_err(bad)?),
            None => agent.run(request.body(SendBody::none()).map_err(bad)?),
        };
        let answer = answer.map_err(|why| self.0.describe(&format!("https://{}/", call.host), &why))?;
        let headers = answer.headers().iter().filter_map(|(name, value)| Some((name.as_str().to_string(), value.to_str().ok()?.to_string()))).collect();
        Ok(Came { status: answer.status().as_u16(), headers, body: Box::new(answer.into_body().into_with_config().limit(u64::MAX).reader()) })
    }
}

/// For what azci fetches itself from a git server. The whole answer has a time and a size.
impl crate::git_wire::Web for Web {
    fn open(&self, call: &crate::git_wire::Call<'_>) -> Result<crate::git_wire::Opened, String> {
        let agent = self.0.for_url(call.url);
        let answer = match call.method {
            crate::git_wire::Method::Get => call.headers.iter().fold(agent.get(call.url), |request, (name, value)| request.header(*name, value)).config().timeout_global(Some(call.time)).build().call(),
            crate::git_wire::Method::Post(body) => call.headers.iter().fold(agent.post(call.url), |request, (name, value)| request.header(*name, value)).config().timeout_global(Some(call.time)).build().send(body),
        };
        let answer = answer.map_err(|why| self.0.describe(call.url, &why))?;
        let headers = answer.headers().iter().filter_map(|(name, value)| Some((name.as_str().to_ascii_lowercase(), value.to_str().ok()?.to_string()))).collect();
        Ok(crate::git_wire::Opened { status: answer.status().as_u16(), headers, body: Box::new(answer.into_body().into_with_config().limit(call.most).reader()) })
    }
}

#[cfg(test)]
#[path = "door_out_test.rs"]
mod tests;
