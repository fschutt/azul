//! The outside world of "Let Cloudflare look after the DNS": the Cloudflare account, the old name
//! servers, the registry that says which name servers a domain has, the clock, and the file the
//! saved state of a move is kept in.
//!
//! A run for users has the real name servers (`MicroNet`), the real clock, the web of the window and
//! a file in the folder of the workspace. A `--sample` run and the scenes have the stand-ins below:
//! the account of the testbeds (the zone calls of Cloudflare's API, written from its public
//! documentation), name servers that answer from a table in memory, a registry the scene changes the
//! way the user does at the seller, a clock that only counts, and a saved state in memory. Nothing
//! here reaches a real server, a real registrar or a real Cloudflare account.
//!
//! Where the sample differs from the real service:
//!
//! - the old name servers hold a few lines of one made-up shop (`shop.example`); the questions go to
//!   a table, not to a socket, and the table answers in the form the DNS client of the app reads;
//! - Cloudflare's own scan of a new zone is a list the scene gives; the real one finds what it finds;
//! - the activation check answers at once and the zone becomes active only when the registry names
//!   exactly the two servers of the zone; the real one also runs by itself every few hours;
//! - DNSSEC is a count the scene sets; the real registry holds the real key lines.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

use azul_storage::transport::{HttpCall, HttpReply, Transport};
use azworkspace_core::{
    dns::{DnsLookup, Kind, StaticDns},
    move_dns::{ExtraLookup, MoveNet, MoveSession, CLOUDFLARE_NS_SUFFIX},
    timing::{CountingPace, Pace, SystemPace},
    words::{Outcome, Words},
    zone_net::{MicroNet, ServerEntry, ZoneNet},
};
use azworkspace_testbeds::{
    cloudflare_account::{CloudflareAccount, Rights},
    cloudflare_sim::ZoneInfo,
    move_dns_sim::NAME_SERVER_PAIRS,
    net::VirtualNet,
};

/// The domain of the sample move: a shop whose names are at GoDaddy (the same name servers that the
/// discovery of the sample run finds).
pub(crate) const SAMPLE_DOMAIN: &str = crate::ws_fakes::CASE_NO_TEMPLATE;

/// The old name servers of the sample domain.
pub(crate) static OLD_SERVERS: [&str; 2] = ["ns01.domaincontrol.com", "ns02.domaincontrol.com"];

/// The longest a saved state is read, in bytes. A move holds at most a few thousand lines.
const SESSION_FILE_MAX: u64 = 8 * 1024 * 1024;

/// What the old name servers say, and what the registry says about DNSSEC.
#[derive(Default)]
struct Old {
    dns: StaticDns,
    caa: BTreeMap<String, Vec<String>>,
    srv: BTreeSet<String>,
    ds: BTreeMap<String, usize>,
    /// The old servers do not answer.
    silent: bool,
}

/// Whose servers a question goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    /// The name servers of the old provider.
    Old,
    /// Cloudflare's name servers.
    Cloudflare,
    /// A public resolver: it answers with what the registry says now.
    Public,
}

/// The address a name server answers at in the sample world: a documentation range per group.
fn address_of(host: &str) -> SocketAddr {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let flat: Vec<&str> = NAME_SERVER_PAIRS.iter().flatten().copied().collect();
    let octets = match flat.iter().position(|known| *known == host) {
        Some(at) if host.ends_with(CLOUDFLARE_NS_SUFFIX) => [198, 51, 100, u8::try_from(at + 1).unwrap_or(1)],
        _ if host.ends_with(CLOUDFLARE_NS_SUFFIX) => [198, 51, 100, 200],
        _ => {
            let sum = host.bytes().fold(0_usize, |sum, byte| sum.wrapping_mul(31).wrapping_add(usize::from(byte)));
            [192, 0, 2, u8::try_from(10 + sum % 200).unwrap_or(10)]
        }
    };
    SocketAddr::new(IpAddr::V4(Ipv4Addr::from(octets)), 53)
}

/// The address of the public resolver of the sample world.
fn public_address() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 53)), 53)
}

fn group_of(addresses: &[SocketAddr]) -> Group {
    match addresses.first().map(SocketAddr::ip) {
        Some(IpAddr::V4(ip)) => match ip.octets() {
            [198, 51, 100, _] => Group::Cloudflare,
            [203, 0, 113, _] => Group::Public,
            _ => Group::Old,
        },
        _ => Group::Old,
    }
}

fn plain(name: &str) -> String {
    name.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// The sample world of a move. Clones share the same state.
#[derive(Clone)]
pub(crate) struct MoveWorld {
    account: CloudflareAccount,
    net: VirtualNet,
    old: Arc<Mutex<Old>>,
}

impl Default for MoveWorld {
    fn default() -> MoveWorld {
        MoveWorld::new()
    }
}

impl MoveWorld {
    /// The account with one key (`SAMPLE_CF_TOKEN`), the registry with the old name servers of the
    /// sample domain, and the old servers with its lines.
    pub(crate) fn new() -> MoveWorld {
        let account = CloudflareAccount::new();
        account.add_token(crate::ws_fakes::SAMPLE_CF_TOKEN, Rights::ALL);
        let net = VirtualNet::new();
        account.install(&net);
        let world = MoveWorld { account, net, old: Arc::new(Mutex::new(Old::default())) };
        world.fill();
        world
    }

    fn with<T>(&self, f: impl FnOnce(&mut Old) -> T) -> T {
        let mut guard = self.old.lock().unwrap_or_else(PoisonError::into_inner);
        f(&mut guard)
    }

    /// The registry and the old servers of the sample domains.
    fn fill(&self) {
        let registry = self.account.desk.delegations();
        registry.set(SAMPLE_DOMAIN, &OLD_SERVERS);
        registry.set(crate::ws_fakes::CASE_CONNECT, &["anna.ns.cloudflare.com", "bob.ns.cloudflare.com"]);
        registry.set(crate::ws_fakes::CASE_UNKNOWN, &["ns1.smalldns.example", "ns2.smalldns.example"]);
        registry.set(crate::ws_fakes::CASE_OWN_NS, &["ns1.ownns.example", "ns2.ownns.example"]);
        let shop = SAMPLE_DOMAIN;
        self.with(|old| {
            let dns = std::mem::take(&mut old.dns)
                .with(shop, Kind::A, &["203.0.113.80"])
                .with(shop, Kind::Mx, &["10 mail.shop.example"])
                .with(shop, Kind::Txt, &["v=spf1 mx -all"])
                .with(&format!("www.{shop}"), Kind::Cname, &[shop])
                .with(&format!("mail.{shop}"), Kind::A, &["203.0.113.7"])
                .with(&format!("_dmarc.{shop}"), Kind::Txt, &["v=DMARC1; p=none; rua=mailto:postmaster@shop.example"])
                .with(&format!("default._domainkey.{shop}"), Kind::Txt, &["v=DKIM1; k=rsa; p=MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA2Kj3Qm7"]);
            old.dns = dns;
            old.caa.insert(shop.to_string(), vec!["0 issue \"letsencrypt.org\"".to_string()]);
            old.srv.insert(format!("_imaps._tcp.{shop}"));
        });
        // what Cloudflare's own scan finds when the zone is made: the web address (the same as the
        // old line) and a mail address that is another than the old one
        self.account.desk.quick_scan(shop, &[("A", shop, "203.0.113.80", None), ("A", &format!("mail.{shop}"), "203.0.113.9", None)]);
    }

    /// The account of the sample world.
    pub(crate) fn account(&self) -> &CloudflareAccount {
        &self.account
    }

    /// What the user does at the seller: the registry names `hosts` for `domain` from now on.
    pub(crate) fn delegate(&self, domain: &str, hosts: &[&str]) {
        self.account.desk.delegations().set(domain, hosts);
    }

    /// The user changed the name servers of `domain` to the two of its zone at Cloudflare.
    pub(crate) fn switch_to_cloudflare(&self, domain: &str) -> bool {
        match self.account.dns.zone_info(domain) {
            Some(zone) => {
                let hosts: Vec<&str> = zone.name_servers.iter().map(String::as_str).collect();
                self.delegate(domain, &hosts);
                true
            }
            None => false,
        }
    }

    /// The registry holds `count` key lines (DS) for `domain`: DNSSEC is on.
    pub(crate) fn set_ds(&self, domain: &str, count: usize) {
        self.with(|old| old.ds.insert(plain(domain), count));
    }

    /// The old servers answer no question (their owner turned them off, or the line is down).
    #[cfg(test)]
    pub(crate) fn silence_old(&self, silent: bool) {
        self.with(|old| old.silent = silent);
    }

    /// The zone of `name` at the account: the longest name up the tree that is a zone.
    fn zone_of(&self, name: &str) -> Option<ZoneInfo> {
        let mut rest = plain(name);
        loop {
            if let Some(zone) = self.account.dns.zone_info(&rest) {
                return Some(zone);
            }
            rest = rest.split_once('.')?.1.to_string();
        }
    }

    /// The lines of `kind` at `name` in the zone at Cloudflare, as a name server answers them.
    fn at_cloudflare(&self, name: &str, kind: &str) -> Vec<String> {
        let Some(zone) = self.zone_of(name) else { return Vec::new() };
        let name = plain(name);
        self.account
            .dns
            .records(&zone.id)
            .into_iter()
            .filter(|(found_kind, found_name, ..)| found_kind == kind && plain(found_name) == name)
            .map(|(_, _, content, priority, _)| match (kind, priority) {
                ("MX" | "SRV", Some(priority)) => format!("{priority} {content}"),
                ("TXT", _) => content.trim_matches('"').to_string(),
                _ => content,
            })
            .collect()
    }

    /// Whom a question to `group` about `name` goes to.
    fn group_for(&self, group: Group, name: &str) -> Group {
        if group != Group::Public {
            return group;
        }
        let at_cloudflare = self.zone_of(name).is_some_and(|zone| {
            let mut named = self.account.desk.delegations().get(&zone.name);
            let mut own = zone.name_servers;
            named.sort();
            own.sort();
            !named.is_empty() && named == own
        });
        if at_cloudflare {
            Group::Cloudflare
        } else {
            Group::Old
        }
    }
}

impl Transport for MoveWorld {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.net.send(call)
    }
}

/// One question asked of a group of servers.
struct Asking {
    world: MoveWorld,
    group: Group,
}

fn silent_words() -> Words {
    Words::new("azworkspace-dns-unreachable").arg("server", "stand-in")
}

impl DnsLookup for Asking {
    fn lookup(&self, name: &str, kind: Kind) -> Outcome<Vec<String>> {
        match self.world.group_for(self.group, name) {
            Group::Cloudflare => Ok(self.world.at_cloudflare(name, kind.label())),
            _ => {
                let old = self.world.old.lock().unwrap_or_else(PoisonError::into_inner);
                if old.silent {
                    return Err(silent_words());
                }
                old.dns.lookup(name, kind)
            }
        }
    }
}

impl ExtraLookup for Asking {
    fn caa(&self, name: &str) -> Outcome<Vec<String>> {
        match self.world.group_for(self.group, name) {
            Group::Cloudflare => Ok(self.world.at_cloudflare(name, "CAA")),
            _ => {
                let old = self.world.old.lock().unwrap_or_else(PoisonError::into_inner);
                if old.silent {
                    return Err(silent_words());
                }
                Ok(old.caa.get(&plain(name)).cloned().unwrap_or_default())
            }
        }
    }

    fn count(&self, name: &str, type_code: u16) -> Outcome<usize> {
        let name = plain(name);
        match type_code {
            // the key lines are at the registry, whoever is asked
            azworkspace_core::move_dns::DS_TYPE => Ok(self.world.with(|old| old.ds.get(&name).copied().unwrap_or(0))),
            _ => match self.world.group_for(self.group, &name) {
                Group::Cloudflare => Ok(self.world.at_cloudflare(&name, "SRV").len()),
                _ => {
                    let old = self.world.old.lock().unwrap_or_else(PoisonError::into_inner);
                    if old.silent {
                        return Err(silent_words());
                    }
                    Ok(usize::from(old.srv.contains(&name)))
                }
            },
        }
    }
}

impl ZoneNet for MoveWorld {
    fn name_servers(&self, zone: &str) -> Outcome<Vec<ServerEntry>> {
        let hosts = self.account.desk.delegations().get(zone);
        if hosts.is_empty() {
            return Err(Words::new("azworkspace-zone-not-delegated").arg("zone", zone));
        }
        Ok(hosts.into_iter().map(|host| ServerEntry { addresses: vec![address_of(&host)], host }).collect())
    }

    fn ask(&self, addresses: &[SocketAddr], _recursion: bool) -> Box<dyn DnsLookup> {
        Box::new(Asking { world: self.clone(), group: group_of(addresses) })
    }

    fn public_servers(&self) -> Vec<ServerEntry> {
        let address = public_address();
        vec![ServerEntry { host: address.ip().to_string(), addresses: vec![address] }]
    }
}

impl MoveNet for MoveWorld {
    fn ask_more(&self, addresses: &[SocketAddr], _recursion: bool) -> Box<dyn ExtraLookup> {
        Box::new(Asking { world: self.clone(), group: group_of(addresses) })
    }

    fn resolve_servers(&self, hosts: &[String]) -> Vec<ServerEntry> {
        hosts.iter().map(|host| ServerEntry { host: host.clone(), addresses: vec![address_of(host)] }).collect()
    }
}

/// The saved states in memory: the bytes of each, by the name of its domain.
type Memory = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

/// Where the saved state of a move is kept: a file per domain in the folder of the workspace, or
/// (a sample run) the memory of this process.
#[derive(Clone, Default)]
pub(crate) struct Sessions {
    memory: Option<Memory>,
}

/// The file of the saved state of `domain`.
fn file_of(dir: &Path, domain: &str) -> Outcome<PathBuf> {
    let fine = !domain.is_empty() && domain.len() <= 253 && domain.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'));
    if !fine || domain.starts_with('.') {
        return Err(Words::new("azworkspace-move-session-write"));
    }
    Ok(dir.join(format!("move-{domain}.json")))
}

impl Sessions {
    /// Files in the folder of the workspace.
    pub(crate) fn files() -> Sessions {
        Sessions { memory: None }
    }

    /// The memory of this process.
    pub(crate) fn in_memory() -> Sessions {
        Sessions { memory: Some(Arc::new(Mutex::new(BTreeMap::new()))) }
    }

    /// Keeps the state of a move.
    ///
    /// # Errors
    ///
    /// `azworkspace-move-session-write`.
    pub(crate) fn save(&self, dir: &Path, session: &MoveSession) -> Outcome<()> {
        let bytes = session.to_bytes()?;
        match &self.memory {
            Some(memory) => {
                memory.lock().unwrap_or_else(PoisonError::into_inner).insert(session.domain.clone(), bytes);
                Ok(())
            }
            None => {
                let path = file_of(dir, &session.domain)?;
                let part = path.with_extension("json.part");
                std::fs::write(&part, &bytes).and_then(|()| std::fs::rename(&part, &path)).map_err(|_| Words::new("azworkspace-move-session-write"))
            }
        }
    }

    /// The saved state of `domain`, when there is one.
    ///
    /// # Errors
    ///
    /// `azworkspace-move-session-unreadable`: the file is too big or not a saved state.
    pub(crate) fn load(&self, dir: &Path, domain: &str) -> Outcome<Option<MoveSession>> {
        let unreadable = || Words::new("azworkspace-move-session-unreadable");
        let bytes = match &self.memory {
            Some(memory) => memory.lock().unwrap_or_else(PoisonError::into_inner).get(domain).cloned(),
            None => {
                let path = file_of(dir, domain).map_err(|_| unreadable())?;
                match std::fs::metadata(&path) {
                    Err(_) => None,
                    Ok(meta) if meta.len() > SESSION_FILE_MAX => return Err(unreadable()),
                    Ok(_) => Some(std::fs::read(&path).map_err(|_| unreadable())?),
                }
            }
        };
        bytes.map(|bytes| MoveSession::from_bytes(&bytes)).transpose()
    }
}

/// What a move touches besides the web of the window: the name servers, the clock, the saved state.
#[derive(Clone)]
pub(crate) struct MoveServices {
    pub(crate) net: Arc<dyn MoveNet>,
    pub(crate) pace: Arc<dyn Pace>,
    /// The web of the account in a sample run; `None`: the web of the window.
    pub(crate) http: Option<Arc<dyn Transport>>,
    pub(crate) sessions: Sessions,
    /// The sample world; `None` in a run for users.
    pub(crate) world: Option<MoveWorld>,
}

impl MoveServices {
    /// The real world: the name servers of the net, the real clock, files.
    pub(crate) fn real() -> MoveServices {
        MoveServices { net: Arc::new(MicroNet::default()), pace: Arc::new(SystemPace), http: None, sessions: Sessions::files(), world: None }
    }

    /// The stand-ins: `world`, a clock that only counts, a saved state in memory.
    pub(crate) fn sample(world: MoveWorld) -> MoveServices {
        let now = i64::try_from(azul_appkit::update::unix_now()).unwrap_or(0);
        let pace: Arc<dyn Pace> = Arc::new(CountingPace::at(now));
        world.account.desk.set_clock(pace.clone());
        MoveServices { net: Arc::new(world.clone()), pace, http: Some(Arc::new(world.clone())), sessions: Sessions::in_memory(), world: Some(world) }
    }
}

#[cfg(test)]
#[path = "ws_move_fakes_test.rs"]
mod tests;
