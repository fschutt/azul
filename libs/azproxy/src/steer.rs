//! The name of a network in DNS: one name (`main.pages.example.org`, or the name of the one site of a small network) that has an
//! address record for each server of the network, so a browser that finds one address dead tries the next. The owner names it once
//! with `azproxy install --network NAME --dns NAME`; it is kept on the owner's computer ([`crate::home::NetworkNotes::dns_file`]), and after every change of the
//! members (`install --network`, `remove`) the records the name must have are printed as one line, or, with `--token -`, written at
//! Cloudflare and the line says what changed.
//!
//! The owner runs no DNS server: the records are ordinary records at the DNS host of the zone.

use std::net::IpAddr;

use azdrive_cli::tools::exit::Failure;

use crate::{args::Parsed, serverlist::ServerList};

/// The first line of the file that names the DNS name of a network.
pub const DNS_HEADER: &str = "azproxy-dns 1";
/// The time to live of the records that are written: five minutes, so a server that leaves is out of the caches soon.
pub const TTL_SECONDS: u32 = 300;
/// The Cloudflare dashboard URL for creating scoped API tokens.
pub const CLOUDFLARE_TOKENS_URL: &str = "https://dash.cloudflare.com/profile/api-tokens";

/// The DNS provider detected from a zone's authoritative NS records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DnsProvider {
    Cloudflare,
    Other,
}

impl DnsProvider {
    /// Human-readable name of the provider.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            DnsProvider::Cloudflare => "Cloudflare",
            DnsProvider::Other => "Other / unknown",
        }
    }
}

/// Detects the DNS provider from authoritative NS hostnames (case-insensitive, trailing dots ignored).
#[must_use]
pub fn detect_dns_provider(ns_hosts: &[String]) -> DnsProvider {
    if ns_hosts.iter().any(|host| host.trim().trim_end_matches('.').to_ascii_lowercase().ends_with(".ns.cloudflare.com")) {
        DnsProvider::Cloudflare
    } else {
        DnsProvider::Other
    }
}

/// Best-effort zone name derived from a host name for guidance text (for example `main.pages.example.org` -> `example.org`).
fn zone_hint(host: &str) -> &str {
    let trimmed = host.trim().trim_end_matches('.');
    let mut parts = trimmed.rsplit('.');
    let (Some(tld), Some(sld)) = (parts.next(), parts.next()) else { return trimmed };
    let offset = trimmed.len().saturating_sub(tld.len() + 1 + sld.len());
    &trimmed[offset..]
}

/// Checks whether the currently resolved addresses already match every wanted server address.
#[must_use]
pub fn dns_matches(current: &[IpAddr], wanted: &[(IpAddr, String)]) -> bool {
    let mut have: Vec<IpAddr> = current.to_vec();
    have.sort();
    have.dedup();
    let mut need: Vec<IpAddr> = wanted.iter().map(|(addr, _)| *addr).collect();
    need.sort();
    need.dedup();
    have == need
}

/// Builds provider-aware guidance when DNS needs adjusting and no valid token is available.
#[must_use]
pub fn dns_token_guidance(provider: DnsProvider, host: &str, wanted_ips: &[String], reason: &str) -> String {
    let zone = zone_hint(host);
    let records = if wanted_ips.is_empty() {
        "none (the network has no server addresses)".to_string()
    } else {
        wanted_ips
            .iter()
            .map(|ip| match ip.parse::<IpAddr>() {
                Ok(addr) => format!("{} {addr}", kind(addr)),
                Err(_) => ip.clone(),
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut text = String::new();
    text.push_str(&format!("DNS adjustment needed for {host}: {reason}\n"));
    text.push_str(&format!("  Provider detected: {}\n", provider.label()));
    text.push_str(&format!("  Records wanted:    {records} (TTL {TTL_SECONDS}, proxied: false, so traffic reaches the mesh directly without proxying)\n"));
    match provider {
        DnsProvider::Cloudflare => {
            text.push_str(&format!("  Token permissions: Zone -> DNS -> Edit scoped to {zone} only (no Global API Key, no other permissions)\n"));
            text.push_str(&format!("  Create token at:   {CLOUDFLARE_TOKENS_URL}\n"));
            text.push_str(&format!("  Re-run command:    azproxy dns sync --to {host} --token - < cf.token   (add --replace if non-azproxy records stand in the way)\n"));
        }
        DnsProvider::Other => {
            text.push_str(&format!("  How to apply:      update the records above manually at your DNS provider for {zone} (automated sync currently supports Cloudflare)\n"));
            text.push_str(&format!("  If on Cloudflare:  create a token with Zone -> DNS -> Edit scoped to {zone} only at {CLOUDFLARE_TOKENS_URL}, then run:\n"));
            text.push_str(&format!("                     azproxy dns sync --to {host} --token - < cf.token   (add --replace if non-azproxy records stand in the way)\n"));
        }
    }
    text
}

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

/// The addresses the name must have: every address of every server of the list, with the name of its server, in the order of the list.
#[must_use]
pub fn wanted(list: &ServerList) -> Vec<(IpAddr, String)> {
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

/// The line that names the records `name` must have when nothing writes them (no `--token`):
/// `DNS: NAME wants A 203.0.113.10 (fra1), AAAA 2001:db8::10 (fra1); not proxied, TTL 300; not written (no --token)`.
#[must_use]
pub fn records_line(name: &str, wanted: &[(IpAddr, String)]) -> String {
    if wanted.is_empty() {
        return format!("DNS: {name} wants no address record (the network has no server with an address); not written (no --token)\n");
    }
    let each: Vec<String> = wanted.iter().map(|(address, server)| format!("{} {address} ({server})", kind(*address))).collect();
    format!("DNS: {name} wants {}; not proxied, TTL {TTL_SECONDS}; not written (no --token)\n", each.join(", "))
}

/// Writes the records of a name at the DNS host and returns the line that says what changed ([`write_records`] with a token).
pub type Writer<'a> = &'a mut dyn FnMut(&str, &[(IpAddr, String)]) -> Result<String, Failure>;

/// A server of the network as `status` saw it: its name, its addresses and whether it answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub name: String,
    /// The login of its record (`root@203.0.113.10`), for the command that brings it back into the name.
    pub login: String,
    pub addresses: Vec<IpAddr>,
    pub answered: bool,
}

/// The line `DNS: ...` of `status --network` when the name of the network has an address that is dead (it belongs to no server of the
/// network, or to a server that did not answer) or lacks one (a server that answered has none of its addresses in the name), with the
/// one command that fixes it. `None` when the name has an address of every server that answered and no other.
#[must_use]
pub fn status_line(name: &str, network: &str, found: &[IpAddr], servers: &[Seen]) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut fixes: Vec<String> = Vec::new();
    if found.is_empty() {
        parts.push("has no address".to_string());
    }
    let lacking: Vec<&Seen> = servers.iter().filter(|server| server.answered && !server.addresses.is_empty() && !server.addresses.iter().any(|address| found.contains(address))).collect();
    for server in &lacking {
        let each: Vec<String> = server.addresses.iter().map(|address| format!("{} {address}", kind(*address))).collect();
        parts.push(format!("lacks {} of {}", each.join(" and "), server.name));
    }
    let mut strangers: Vec<IpAddr> = Vec::new();
    for address in found {
        match servers.iter().find(|server| server.addresses.contains(address)) {
            Some(server) if !server.answered => {
                parts.push(format!("has {address} of {}, which did not answer", server.name));
                fixes.push(format!("azproxy remove {} --forget --yes --token - < TOKEN-FILE", server.name));
            }
            Some(_) => {}
            None => strangers.push(*address),
        }
    }
    if !strangers.is_empty() {
        let each: Vec<String> = strangers.iter().map(ToString::to_string).collect();
        parts.push(format!("has {}, which {} no server of {network}", each.join(", "), if strangers.len() == 1 { "is" } else { "are" }));
    }
    if parts.is_empty() {
        return None;
    }
    // A server that answered writes the records of the whole network again; the token comes on the standard input only.
    if found.is_empty() || !lacking.is_empty() || !strangers.is_empty() {
        if let Some(server) = servers.iter().find(|server| server.answered) {
            fixes.push(format!("azproxy install {} --network {network} --token - < TOKEN-FILE", server.login));
        }
    }
    let fix = if fixes.is_empty() { String::new() } else { format!(". Fix: {}", fixes.join(" ; ")) };
    Some(format!("DNS: {name} {}{fix}\n", parts.join("; ")))
}

#[cfg(feature = "install")]
pub use kept_name::{after_change, name_of, save_name};

/// The name on the computer of the owner.
#[cfg(feature = "install")]
mod kept_name {
    use std::io::Write;

    use azdrive_cli::tools::{exit::Failure, perm};

    use super::{records_line, wanted, DnsAsk, Writer, DNS_HEADER};
    use crate::{
        home::Home,
        serverlist::{self, ServerList},
        strict::Lines,
    };

    /// Keeps `name` as the DNS name of `network`.
    ///
    /// # Errors
    ///
    /// An IO failure (74); (78) without a server list of the network.
    pub fn save_name(home: &Home, network: &str, name: &str) -> Result<(), Failure> {
        let notes = home.notes_of(&serverlist::origin_of(home, network)?);
        notes.write(&notes.dns_file(), format!("{DNS_HEADER}\nname {name}\n").as_bytes())
    }

    /// The DNS name of `network`, when one was given. None is known while the server list of the network is damaged.
    ///
    /// # Errors
    ///
    /// A config failure (78) for a file that is not exactly this shape.
    pub fn name_of(home: &Home, network: &str) -> Result<Option<String>, Failure> {
        let Some(list) = serverlist::saved(home, network)?.list() else { return Ok(None) };
        let path = home.notes_of(&list.origin).dns_file();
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

    /// After the members of `network` changed: keeps the name that `ask` gives, and prints the records the name of the network must have
    /// (`list` is the list that was signed now; `None` for a network that has no server left). With `write` the records are written at the
    /// DNS host and the line says what changed.
    ///
    /// # Errors
    ///
    /// A failure of the name file (74, 78), of the DNS host, or of the output.
    pub fn after_change(home: &Home, network: &str, list: Option<&ServerList>, ask: &DnsAsk, write: Option<Writer<'_>>, out: &mut dyn Write) -> Result<(), Failure> {
        if let Some(name) = &ask.name {
            save_name(home, network, name)?;
        }
        let Some(name) = name_of(home, network)? else { return Ok(()) };
        let wanted = list.map(wanted).unwrap_or_default();
        let line = match write {
            Some(write) => write(&name, &wanted)?,
            None => records_line(&name, &wanted),
        };
        out.write_all(line.as_bytes()).map_err(|error| Failure::io("the output", &error))
    }
}

#[cfg(feature = "install")]
pub use cloudflare_part::{compute_plan, lookup_ns_hosts, plan_records, read_token, write_records, write_records_with, DnsPlan, Wrote, TOKEN_MAX};

/// The records at the DNS host, through its API: Cloudflare, with a token that comes on the standard input (`--token -`) and lives in
/// memory only. Only the name of the network is touched, and of its records only the ones azproxy wrote (the comment `azlin`): a
/// record that somebody else made stays, and is named.
#[cfg(feature = "install")]
mod cloudflare_part {
    use std::net::IpAddr;

    use azdrive_cli::tools::exit::{self, Failure};
    use azul_storage::Transport;
    use azworkspace_core::{
        cloudflare::{CfRecord, Change, Cloudflare, Endpoints, InTheWay},
        dns::{DnsLookup, Kind, MicroDns},
        dns_records::{Expected, Need, Role, State},
        limits::Limits as WorkspaceLimits,
        stalwart_plan::Secret,
        words::Words,
    };

    use super::TTL_SECONDS;

    /// Looks up authoritative NS hostnames for `host`, walking up parent domain labels until found.
    #[must_use]
    pub fn lookup_ns_hosts(host: &str) -> Vec<String> {
        let dns = MicroDns::default();
        let mut current = host.trim().trim_end_matches('.').to_ascii_lowercase();
        while current.contains('.') {
            if let Ok(found) = dns.lookup(&current, Kind::Ns) {
                if !found.is_empty() {
                    return found;
                }
            }
            let Some((_, parent)) = current.split_once('.') else { break };
            current = parent.to_string();
        }
        Vec::new()
    }

    /// The most bytes of a token on the standard input.
    pub const TOKEN_MAX: usize = 4096;

    /// The token from the bytes of the standard input: one line of printable characters with no space. The bytes are wiped.
    ///
    /// # Errors
    ///
    /// A usage failure (64) for nothing, more than [`TOKEN_MAX`] bytes, or text that is no token. The words never hold the token.
    pub fn read_token(mut bytes: Vec<u8>) -> Result<Secret, Failure> {
        let result = (|| {
            if bytes.len() > TOKEN_MAX {
                return Err(Failure::usage(format!("--token -: the standard input has more than {TOKEN_MAX} bytes; it holds the token of the DNS host and nothing else")));
            }
            let text = std::str::from_utf8(&bytes).map_err(|_| Failure::usage("--token -: the standard input is not text"))?.trim();
            if text.is_empty() {
                return Err(Failure::usage("--token -: the standard input is empty: give the file of the token, --token - < FILE"));
            }
            if !text.bytes().all(|byte| byte.is_ascii_graphic()) {
                return Err(Failure::usage("--token -: the standard input is not one token (one line of letters, digits and signs, no space)"));
            }
            Ok(Secret::new(text))
        })();
        zeroize::Zeroize::zeroize(&mut bytes);
        result
    }

    /// What a dry-run (`azproxy dns plan`) found at the DNS host without changing anything.
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub struct DnsPlan {
        pub name: String,
        pub zone: String,
        pub ttl: u32,
        pub proxied: bool,
        /// Records that need adding (for example `A 203.0.113.10`).
        pub add: Vec<String>,
        /// Records already configured cleanly (skipped).
        pub keep: Vec<String>,
        /// Stale azproxy records that will be removed on sync.
        pub remove_ours: Vec<String>,
        /// Existing non-azproxy records standing in the way (warning; kept unless `--replace`).
        pub foreign: Vec<String>,
        /// Wanted records blocked because a non-azproxy record holds the name (unless `--replace`).
        pub blocked: Vec<String>,
    }

    impl DnsPlan {
        /// Human-readable dry-run report.
        #[must_use]
        pub fn lines(&self) -> String {
            let mut text = format!("DNS plan: {} (zone {}, TTL {}, proxied: {})\n", self.name, self.zone, self.ttl, self.proxied);
            for item in &self.keep {
                text.push_str(&format!("  skip    {item} (already correct)\n"));
            }
            for item in &self.add {
                text.push_str(&format!("  add     {item} (TTL {}, proxied: {})\n", self.ttl, self.proxied));
            }
            for item in &self.remove_ours {
                text.push_str(&format!("  remove  {item} (stale azproxy record)\n"));
            }
            for item in &self.blocked {
                text.push_str(&format!("  warning cannot add {item}: existing non-azproxy record stands in the way (pass --replace to overwrite)\n"));
            }
            for item in &self.foreign {
                text.push_str(&format!("  warning existing non-azproxy record {item} (kept unless --replace)\n"));
            }
            if self.add.is_empty() && self.remove_ours.is_empty() && self.blocked.is_empty() && self.foreign.is_empty() {
                if self.keep.is_empty() {
                    text.push_str("  no address records wanted\n");
                } else {
                    text.push_str("  nothing to change\n");
                }
            }
            text
        }

        /// JSON form of the dry-run plan.
        #[must_use]
        pub fn to_json(&self) -> serde_json::Value {
            serde_json::json!({
                "name": self.name,
                "zone": self.zone,
                "ttl": self.ttl,
                "proxied": self.proxied,
                "add": self.add,
                "keep": self.keep,
                "remove_ours": self.remove_ours,
                "foreign": self.foreign,
                "blocked": self.blocked,
            })
        }
    }

    /// Computes a [`DnsPlan`] from the wanted records, the zone's existing records, and Cloudflare's plan output.
    /// Pure helper shared by [`plan_records`] and [`write_records_with`].
    #[must_use]
    pub fn compute_plan(zone: &str, name: &str, wanted: &[(IpAddr, String)], expected: &[Expected], records: &[CfRecord], plan: &[Change]) -> DnsPlan {
        let label = |record: &Expected| format!("{} {}", record.kind.label(), record.value);
        let mut out = DnsPlan { name: name.to_string(), zone: zone.to_string(), ttl: TTL_SECONDS, proxied: false, ..DnsPlan::default() };
        let mut replaced_ids: Vec<&str> = Vec::new();
        for (change, record) in plan.iter().zip(expected) {
            match change {
                Change::Keep(_) => out.keep.push(label(record)),
                Change::Create(_) => out.add.push(label(record)),
                Change::Replace(_, ids) => {
                    out.add.push(label(record));
                    replaced_ids.extend(ids.iter().map(String::as_str));
                }
                Change::Conflict(..) | Change::Held(_) => out.blocked.push(label(record)),
            }
        }
        let is_wanted = |content: &str| content.trim().parse::<IpAddr>().is_ok_and(|have| wanted.iter().any(|(address, _)| *address == have));
        let shown = |record: &&CfRecord| format!("{} {}", record.kind, record.content.trim());
        for record in records.iter().filter(|record| record.name == name && (record.kind == "A" || record.kind == "AAAA") && !is_wanted(&record.content)) {
            if record.is_ours() {
                if !replaced_ids.contains(&record.id.as_str()) {
                    out.remove_ours.push(shown(&record));
                }
            } else {
                out.foreign.push(shown(&record));
            }
        }
        out
    }

    /// What was done to the records of the name.
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub struct Wrote {
        pub name: String,
        pub zone: String,
        /// `A 203.0.113.10` of each record made now.
        pub created: Vec<String>,
        /// Records that were right already.
        pub kept: Vec<String>,
        /// Records of azproxy whose address is no server of the network any more: deleted.
        pub deleted: Vec<String>,
        /// Records of the name that azproxy did not write: left as they are (unless `--replace`).
        pub foreign: Vec<String>,
        /// Records not made, because a record that azproxy did not write holds the name (unless `--replace`).
        pub blocked: Vec<String>,
        /// Old records replaced or deleted when `--replace` is given, for easy rollback.
        pub replaced_old: Vec<String>,
    }

    impl Wrote {
        /// The line that says what changed.
        #[must_use]
        pub fn line(&self) -> String {
            let mut parts = Vec::new();
            for (word, list) in [("made", &self.created), ("kept", &self.kept), ("deleted", &self.deleted)] {
                if !list.is_empty() {
                    parts.push(format!("{word} {}", list.join(", ")));
                }
            }
            if !self.replaced_old.is_empty() {
                parts.push(format!("replaced old {} (rollback: restore these records)", self.replaced_old.join(", ")));
            }
            if !self.blocked.is_empty() {
                parts.push(format!("not made {}, because the name holds a record that azproxy did not write (pass --replace to overwrite)", self.blocked.join(", ")));
            }
            if !self.foreign.is_empty() {
                parts.push(format!("left as they are, because azproxy did not write them: {} (pass --replace to remove)", self.foreign.join(", ")));
            }
            if parts.is_empty() {
                parts.push("no address record".to_string());
            }
            format!("DNS: {} in the zone {} at Cloudflare: {}\n", self.name, self.zone, parts.join("; "))
        }

        /// JSON form of the sync result.
        #[must_use]
        pub fn to_json(&self) -> serde_json::Value {
            serde_json::json!({
                "name": self.name,
                "zone": self.zone,
                "created": self.created,
                "kept": self.kept,
                "deleted": self.deleted,
                "foreign": self.foreign,
                "blocked": self.blocked,
                "replaced_old": self.replaced_old,
            })
        }
    }

    fn failure(words: &Words, name: &str) -> Failure {
        let zone = super::zone_hint(name);
        let hint = format!("Create a token with Zone -> DNS -> Edit scoped to {zone} only (no Global API Key, no other permissions) at {}", super::CLOUDFLARE_TOKENS_URL);
        let (code, status, why) = match words.key.as_str() {
            "azworkspace-cf-token-denied" => ("dns-token-denied", exit::DENIED, format!("Cloudflare refused the token for the records of {name}. {hint}")),
            "azworkspace-cf-token-inactive" => ("dns-token-denied", exit::DENIED, format!("the token is not active at Cloudflare (expired or disabled). {hint}")),
            "azworkspace-cf-unreachable" => ("dns-unreachable", exit::TRY_LATER, "Cloudflare did not answer; the records may or may not be written: run the same command again".to_string()),
            "azworkspace-cf-rate-limited" => ("dns-rate-limited", exit::TRY_LATER, format!("Cloudflare asks to wait {} seconds", words.get("seconds").unwrap_or("?"))),
            _ => ("dns-failed", exit::FAILED, format!("Cloudflare said: {words}")),
        };
        Failure::new(status, code, why)
    }

    fn expected_for(zone_name: &str, name: &str, wanted: &[(IpAddr, String)]) -> Vec<Expected> {
        let relative = name.strip_suffix(zone_name).map(|rest| rest.trim_end_matches('.')).filter(|rest| !rest.is_empty()).unwrap_or("@").to_string();
        wanted
            .iter()
            .map(|(address, _)| Expected { role: Role::Address, name: relative.clone(), fqdn: name.to_string(), kind: if address.is_ipv4() { Kind::A } else { Kind::Aaaa }, value: address.to_string(), need: Need::Required, ttl: TTL_SECONDS, state: State::Waiting })
            .collect()
    }

    /// Dry-run plan for the address records of `name`: reads the zone at Cloudflare and reports what would be kept, added, removed,
    /// or blocked by non-azproxy records, without modifying anything.
    ///
    /// # Errors
    ///
    /// A failure when no zone of the token holds the name, the token is refused, or Cloudflare cannot be reached.
    pub fn plan_records(transport: &dyn Transport, endpoints: Endpoints, token: Secret, name: &str, wanted: &[(IpAddr, String)]) -> Result<DnsPlan, Failure> {
        let cloudflare = Cloudflare::new(transport, token, endpoints, WorkspaceLimits::default());
        let zone = cloudflare.find_zone(name).map_err(|words| failure(&words, name))?.ok_or_else(|| Failure::new(exit::REFUSED, "dns-no-zone", format!("no zone that this token sees at Cloudflare holds {name}")))?;
        let expected = expected_for(zone.name.as_str(), name, wanted);
        let records = cloudflare.records(&zone.id).map_err(|words| failure(&words, name))?;
        let plan = cloudflare.plan(&expected, &records);
        Ok(compute_plan(&zone.name, name, wanted, &expected, &records, &plan))
    }

    /// Writes the address records of `name`: one for each address of `wanted`, not proxied, TTL [`TTL_SECONDS`]; deletes the records of
    /// azproxy at that name whose address is not wanted. Leaves foreign records untouched (see [`write_records_with`] to replace them).
    ///
    /// # Errors
    ///
    /// A failure when no zone of the token holds the name, the token is refused, or Cloudflare cannot be reached.
    pub fn write_records(transport: &dyn Transport, endpoints: Endpoints, token: Secret, name: &str, wanted: &[(IpAddr, String)]) -> Result<Wrote, Failure> {
        write_records_with(transport, endpoints, token, name, wanted, false)
    }

    /// Writes the address records of `name`, optionally replacing/removing existing non-azproxy records when `replace` is `true`
    /// and recording every replaced old record in [`Wrote::replaced_old`] for rollback.
    ///
    /// # Errors
    ///
    /// A failure when no zone of the token holds the name, the token is refused, or Cloudflare cannot be reached.
    pub fn write_records_with(transport: &dyn Transport, endpoints: Endpoints, token: Secret, name: &str, wanted: &[(IpAddr, String)], replace: bool) -> Result<Wrote, Failure> {
        let cloudflare = Cloudflare::new(transport, token, endpoints, WorkspaceLimits::default());
        let zone = cloudflare.find_zone(name).map_err(|words| failure(&words, name))?.ok_or_else(|| Failure::new(exit::REFUSED, "dns-no-zone", format!("no zone that this token sees at Cloudflare holds {name}")))?;
        let expected = expected_for(zone.name.as_str(), name, wanted);
        let records = cloudflare.records(&zone.id).map_err(|words| failure(&words, name))?;
        let plan = cloudflare.plan(&expected, &records);
        let planned = compute_plan(&zone.name, name, wanted, &expected, &records, &plan);
        let mut out = Wrote { name: name.to_string(), zone: zone.name.clone(), kept: planned.keep.clone(), created: planned.add.clone(), ..Wrote::default() };
        let mut replaced_by_apply: Vec<String> = Vec::new();
        for (change, wanted_item) in plan.iter().zip(&expected) {
            match change {
                Change::Replace(_, ids) => replaced_by_apply.extend(ids.iter().cloned()),
                Change::Conflict(_, ids) if replace => {
                    let created_label = format!("{} {}", wanted_item.kind.label(), wanted_item.value);
                    if !out.created.contains(&created_label) {
                        out.created.push(created_label);
                    }
                    for id in ids {
                        if let Some(old) = records.iter().find(|r| r.id == *id) {
                            let shown = format!("{} {}", old.kind, old.content.trim());
                            if !out.replaced_old.contains(&shown) {
                                out.replaced_old.push(shown);
                            }
                        }
                    }
                    replaced_by_apply.extend(ids.iter().cloned());
                }
                Change::Keep(_) | Change::Create(_) | Change::Conflict(..) | Change::Held(_) => {}
            }
        }
        let in_the_way = if replace { InTheWay::Replace } else { InTheWay::Leave };
        cloudflare.apply(&zone.id, &expected, in_the_way).map_err(|words| failure(&words, name))?;
        let is_wanted = |content: &str| content.trim().parse::<IpAddr>().is_ok_and(|have| wanted.iter().any(|(address, _)| *address == have));
        let here: Vec<&CfRecord> = records.iter().filter(|record| record.name == name && (record.kind == "A" || record.kind == "AAAA") && !is_wanted(&record.content)).collect();
        let mut stale: Vec<String> = here.iter().filter(|record| record.is_ours() && !replaced_by_apply.contains(&record.id)).map(|record| record.id.clone()).collect();
        let shown = |record: &&CfRecord| format!("{} {}", record.kind, record.content.trim());
        out.deleted = here.iter().filter(|record| record.is_ours()).map(shown).collect();
        if replace {
            for record in here.iter().filter(|record| !record.is_ours() && !replaced_by_apply.contains(&record.id)) {
                stale.push(record.id.clone());
                let text = shown(record);
                if !out.replaced_old.contains(&text) {
                    out.replaced_old.push(text);
                }
            }
        } else {
            out.blocked = planned.blocked;
            out.foreign = planned.foreign;
        }
        if !stale.is_empty() {
            cloudflare.delete_records(&zone.id, &stale).map_err(|words| failure(&words, name))?;
        }
        Ok(out)
    }
}

#[cfg(test)]
#[path = "steer_test.rs"]
mod tests;
