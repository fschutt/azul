//! `azproxy check --site HOST`: does the site stand as it should, on every server of its network?
//!
//! One line for each finding, in this order: the DNS of the name, each server (does it hold the site, which version is live, what it
//! reports as a problem), whether the servers serve the same version, the certificate on each server, the publisher each server pinned
//! against the key of this computer, and the last deploy from this computer. A line starts with `ok` or `blocked`; a blocked line
//! names what to type. The last line is the verdict: `ok`, or the blockers by name. Nothing is changed.

use std::net::IpAddr;

use crate::sitelist::SiteInfo;

/// A server of the network, with the addresses its record names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Server {
    pub name: String,
    pub addresses: Vec<IpAddr>,
}

/// Result of a direct HTTPS reachability check from this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reachability {
    /// HTTP status code received over HTTPS, if any.
    pub status: Option<u16>,
    /// Whether the TLS handshake succeeded with a trusted certificate.
    pub tls_ok: bool,
    /// Short TLS description (`trusted`, `self-signed`, or an error message).
    pub tls_note: String,
    /// Whether the response included `Vary: Cookie`.
    pub vary_cookie: bool,
    /// Whether the response included a `Set-Cookie` header.
    pub set_cookie: bool,
}

/// What the check looks at.
#[derive(Debug)]
pub struct Facts<'a> {
    pub host: &'a str,
    pub network: &'a str,
    pub servers: &'a [Server],
    /// The addresses the name has here, or why it has none.
    pub dns: Result<Vec<IpAddr>, String>,
    /// For each server: its row of the site (`None`: it does not hold the site), or why it could not be asked.
    pub rows: &'a [(String, Result<Option<SiteInfo>, String>)],
    /// The newest build of the site this computer made: its version and root (hexadecimal).
    pub built: Option<(u64, String)>,
    /// The publisher key of this computer, in hexadecimal; `None`: the key most servers pinned is the measure.
    pub publisher: Option<String>,
    /// Optional direct HTTPS reachability check from this computer.
    pub reachability: Option<Result<Reachability, String>>,
}

/// How a finding stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Ok,
    Blocked,
}

/// One line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub mark: Mark,
    /// The short name of what is looked at (`dns`, a server's name, `versions`, ...): the verdict names the blockers by it.
    pub what: String,
    pub text: String,
}

fn ok(what: impl Into<String>, text: impl Into<String>) -> Finding {
    Finding { mark: Mark::Ok, what: what.into(), text: text.into() }
}

fn blocked(what: impl Into<String>, text: impl Into<String>) -> Finding {
    Finding { mark: Mark::Blocked, what: what.into(), text: text.into() }
}

fn list(addresses: &[IpAddr]) -> String {
    addresses.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
}

fn short(root: &str) -> &str {
    root.get(..12).unwrap_or(root)
}

/// The record that points `host` at `address`.
fn record(host: &str, address: IpAddr) -> String {
    let kind = if address.is_ipv4() { "A" } else { "AAAA" };
    format!("{kind} {host} {address}")
}

/// The findings, in the order they are printed.
#[must_use]
pub fn findings(facts: &Facts<'_>) -> Vec<Finding> {
    let mut found = Vec::new();
    let (host, network) = (facts.host, facts.network);
    let deploy = format!("azproxy deploy --site {host} --network {network}");
    found.push(dns_finding(facts));
    let mut live: Vec<(&str, u64, &str)> = Vec::new();
    for (name, row) in facts.rows {
        match row {
            Err(why) => found.push(blocked(name.as_str(), format!("{name} could not be asked ({why}): start it, or see azproxy status --long {name}"))),
            Ok(None) => found.push(blocked(name.as_str(), format!("{name} does not hold {host}: {deploy}"))),
            Ok(Some(info)) => match (&info.live, &info.problem) {
                (_, Some(problem)) => found.push(blocked(name.as_str(), format!("{name}: {problem}: azproxy status --long {name} --site {host}"))),
                (None, None) => found.push(blocked(name.as_str(), format!("{name} holds {host} and nothing of it is live: azproxy deploy --percent 100 --site {host} --network {network}"))),
                (Some(version), None) => {
                    live.push((name.as_str(), version.version, version.root.as_str()));
                    found.push(ok(name.as_str(), format!("{name} serves version {} (root {})", version.version, short(&version.root))));
                }
            },
        }
    }
    let mut roots: Vec<&str> = live.iter().map(|(_, _, root)| *root).collect();
    roots.sort_unstable();
    roots.dedup();
    if roots.len() > 1 {
        let each = live.iter().map(|(name, version, _)| format!("{name} {version}")).collect::<Vec<_>>().join(", ");
        found.push(blocked("versions", format!("the servers serve different versions ({each}): {deploy} sends the newest to each")));
    } else if live.len() > 1 {
        found.push(ok("versions", format!("{} servers serve the same version", live.len())));
    }
    for (name, row) in facts.rows {
        let Ok(Some(info)) = row else { continue };
        let what = format!("certificate {name}");
        match &info.certificate {
            None => found.push(blocked(what, format!("{name} serves no HTTPS: azproxy install --server {name} --public"))),
            Some(certificate) if certificate.ended || certificate.missing() || certificate.failing => {
                let state = if certificate.ended { "has ended".to_string() } else if certificate.state == "none" { "is missing".to_string() } else if certificate.missing() { "is self-signed, made by the server until there is one".to_string() } else { format!("is {}, and its renewal fails", certificate.state) };
                found.push(blocked(what, format!("the certificate of {host} on {name} {state}: azproxy cert --site {host} --network {network} --acme")));
            }
            Some(certificate) => found.push(ok(what, format!("the certificate of {host} on {name} is {}, {} days left", certificate.state, certificate.days_left))),
        }
    }
    let pinned: Vec<&str> = facts.rows.iter().filter_map(|(_, row)| row.as_ref().ok()?.as_ref()?.publisher.as_deref()).collect();
    let most = pinned.iter().copied().max_by_key(|key| pinned.iter().filter(|other| *other == key).count());
    let (measure, whose) = match (&facts.publisher, most) {
        (Some(own), _) => (Some(own.as_str()), "the key of this computer"),
        (None, most) => (most, "the key the other servers pinned"),
    };
    if let Some(measure) = measure {
        for (name, row) in facts.rows {
            let Ok(Some(info)) = row else { continue };
            match &info.publisher {
                Some(pinned) if pinned != measure => found.push(blocked(
                    format!("publisher {name}"),
                    format!("{name} pinned {host} to another publisher ({}), not {whose} ({}): azproxy site remove {host} --proxy {name} --yes, then {deploy}", short(pinned), short(measure)),
                )),
                Some(_) => found.push(ok(format!("publisher {name}"), format!("{name} pinned {host} to {whose}"))),
                None => {}
            }
        }
    }
    match &facts.built {
        None => found.push(ok("last deploy", format!("this computer has built no version of {host}"))),
        Some((version, root)) if live.iter().any(|(_, _, served)| served == root) => found.push(ok("last deploy", format!("version {version}, the last build of this computer, is live"))),
        Some((version, _)) if !live.is_empty() => found.push(blocked("last deploy", format!("version {version}, the last build of this computer, is live on no server: {deploy}"))),
        Some(_) => {}
    }
    if let Some(reach) = &facts.reachability {
        match reach {
            Ok(info) if info.tls_ok => {
                let status = info.status.map_or_else(|| "no HTTP status".to_string(), |code| format!("HTTP {code}"));
                found.push(ok("https", format!("https://{host} answered {status} (TLS {})", info.tls_note)));
            }
            Ok(info) => {
                found.push(blocked("https", format!("https://{host} TLS problem ({}): azproxy cert --site {host} --network {network} --acme", info.tls_note)));
            }
            Err(why) => {
                found.push(blocked("https", format!("https://{host} is not reachable from this computer ({why}): check DNS, port 443, and local/hoster firewall")));
            }
        }
    }
    let active_rollout = facts
        .rows
        .iter()
        .find_map(|(_, row)| row.as_ref().ok()?.as_ref()?.rollout.as_ref())
        .filter(|rollout| rollout.percent > 0 && rollout.percent < 100);
    if let Some(rollout) = active_rollout {
        match &facts.reachability {
            Some(Ok(info)) if info.vary_cookie && info.set_cookie => {
                found.push(ok("rollout", format!("A/B rollout ({}%) active on {host}: Vary: Cookie and Set-Cookie present", rollout.percent)));
            }
            Some(Ok(info)) if info.vary_cookie => {
                found.push(ok("rollout", format!("A/B rollout ({}%) active on {host}: Vary: Cookie present, no Set-Cookie returned", rollout.percent)));
            }
            Some(Ok(_)) => {
                found.push(blocked("rollout", format!("A/B rollout ({}%) active on {host}: Vary: Cookie header missing (caches may mix versions): check proxy headers", rollout.percent)));
            }
            _ => {
                found.push(ok("rollout", format!("A/B rollout ({}%) active on {host}", rollout.percent)));
            }
        }
    }
    found
}

fn dns_finding(facts: &Facts<'_>) -> Finding {
    let host = facts.host;
    let first = facts.servers.iter().find_map(|server| server.addresses.first().map(|address| (server.name.as_str(), *address)));
    let set = |words: &str| first.map_or_else(|| format!("{words}: no server of {} has an address to point at", facts.network), |(name, address)| format!("{words}: set {} (the address of {name})", record(host, address)));
    match &facts.dns {
        Err(why) => blocked("dns", set(&format!("{host} has no address ({why})"))),
        Ok(addresses) if addresses.is_empty() => blocked("dns", set(&format!("{host} has no address"))),
        Ok(addresses) => {
            let ours = |address: &IpAddr| facts.servers.iter().find(|server| server.addresses.contains(address)).map(|server| server.name.as_str());
            let foreign: Vec<IpAddr> = addresses.iter().copied().filter(|address| ours(address).is_none()).collect();
            if !foreign.is_empty() {
                return blocked("dns", set(&format!("{host} has {}, which is no server of {}", list(&foreign), facts.network)));
            }
            let named: Vec<&str> = addresses.iter().filter_map(ours).collect();
            ok("dns", format!("{host} has {}: {}", list(addresses), named.join(", ")))
        }
    }
}

/// The lines and the verdict, and whether nothing blocks.
#[must_use]
pub fn render(host: &str, network: &str, servers: &[Server], found: &[Finding]) -> (String, bool) {
    let names = servers.iter().map(|server| server.name.as_str()).collect::<Vec<_>>().join(", ");
    let mut text = format!("check {host} (network {network}: {names})\nurl: https://{host}\n");
    for finding in found {
        let word = match finding.mark {
            Mark::Ok => "ok     ",
            Mark::Blocked => "blocked",
        };
        text.push_str(&format!("{word} {}\n", finding.text));
    }
    let blockers: Vec<&str> = found.iter().filter(|finding| finding.mark == Mark::Blocked).map(|finding| finding.what.as_str()).collect();
    if blockers.is_empty() {
        text.push_str(&format!("verdict: ok, {host} stands on every server of {network}\n"));
    } else {
        text.push_str(&format!("verdict: {} blocked: {}\n", blockers.len(), blockers.join(", ")));
    }
    (text, blockers.is_empty())
}

#[cfg(test)]
#[path = "check_test.rs"]
mod tests;
