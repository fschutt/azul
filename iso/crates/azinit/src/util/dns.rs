//! The node's own DNS resolver.
//!
//! s3d resolves every name it dials through this, not through musl's `getaddrinfo`: Turso, the
//! token server, the release mirror and iroh's relays. `getaddrinfo` asks only `/etc/resolv.conf`'s
//! servers and keeps nothing. When the provider's recursive resolvers fail, every Turso poll would fail,
//! and after 24 h the block would refuse writes. This resolver asks, in order:
//!
//! 1. the primary tier: node.toml `dns` (else the system's `/etc/resolv.conf`), plain DNS;
//! 2. the encrypted fallback: Quad9 and Cloudflare over DNS-over-TLS and DNS-over-HTTPS;
//! 3. the plain fallback: Quad9 and Cloudflare over UDP, the last resort.
//!
//! node.toml `dns_fallback` replaces tiers 2 and 3 (`["off"]`: none). The tiers are resolvers of
//! `n0-dns-resolver`, the crate iroh uses, with DoT and DoH compiled in.
//!
//! A good answer is kept at least [`MIN_TTL_SECS`] (nothing is asked again before that). When every
//! tier fails, it is served stale for up to [`SERVE_STALE_SECS`] (RFC 8767). The last good answers
//! are written to `<first data disk>/dns-cache.json` ([`CACHE_FILE`]) and read back at boot, so a
//! node that restarts during an outage still finds Turso.
//!
//! An NXDOMAIN normally drops the stale answer, from the cache and from [`CACHE_FILE`] (RFC 8767).
//! Names in the operator's own zones ([`NodeResolver::set_own_zones`]: the block domain with every
//! node and block name, and the failover domain) are the exception. An NXDOMAIN there means a
//! broken zone, not a decision, so the stale answer is still served. Such a name is listed in
//! `/admin/status` `dns.stale_names` until a tier answers again, or until the operator says it is
//! really gone (`azctl dns forget`, [`NodeResolver::forget`]).

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::trust::TrustPolicy;
use azlin_proto::units::UnixSecs;

/// The file on the first data disk that keeps the last good answers across restarts.
pub const CACHE_FILE: &str = "dns-cache.json";
/// A good answer is used this long without asking again, whatever TTL it came with.
pub const MIN_TTL_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(300);
/// How long a last good answer is served when every resolver fails.
pub const SERVE_STALE_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(7 * 86_400);
/// After every tier failed for a name, its stale answer is served without asking for this long.
pub const STALE_RETRY_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(30);
/// The most names the cache (and [`CACHE_FILE`]) keeps; the oldest answer goes first. A node dials a
/// handful of names; the cap bounds the file and the memory whatever asks.
pub const MAX_NAMES: usize = 256;
/// The longest [`CACHE_FILE`] that is read at boot (a full cache is about 30 KiB).
const MAX_CACHE_FILE_BYTES: u64 = 1024 * 1024;
/// The file is rewritten when an answer changes, else at most this often.
const PERSIST_EVERY_SECS: i64 = 3600;

/// What a tier answers.
pub type Answer<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// Why a tier gave no address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TierError {
    /// The name does not exist (NXDOMAIN): an answer, not an outage.
    NxDomain,
    /// Anything else: SERVFAIL, a refusal, a timeout, no route, a name without addresses.
    Failed(String),
}

impl fmt::Display for TierError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TierError::NxDomain => f.write_str("NXDOMAIN (the name does not exist)"),
            TierError::Failed(e) => f.write_str(e),
        }
    }
}

/// What a tier answers for a name's addresses.
pub type IpAnswer<'a> = Pin<Box<dyn Future<Output = Result<Vec<IpAddr>, TierError>> + Send + 'a>>;

/// One tier of nameservers: the real ones are `n0-dns-resolver` resolvers, the tests' are fakes.
pub trait Upstream: Send + Sync {
    /// `primary`, `encrypted fallback`, `plain fallback`: in the log and in `/admin/status`.
    fn label(&self) -> &str;
    /// The addresses of `host` (IPv4 first).
    fn lookup_ip<'a>(&'a self, host: &'a str) -> IpAnswer<'a>;
    /// The TXT records of `host` (iroh's address lookup), each a list of character strings.
    fn lookup_txt<'a>(&'a self, host: &'a str) -> Answer<'a, Vec<Vec<Box<[u8]>>>> {
        let _ = host;
        Box::pin(async { Err("this tier answers no TXT lookups".to_string()) })
    }
}

/// A last good answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The addresses, IPv4 first.
    pub addrs: Vec<IpAddr>,
    /// When a tier last gave this answer (unix seconds).
    pub at: i64,
    /// Read from [`CACHE_FILE`] at boot and not answered since: asked for before it is used.
    #[serde(skip)]
    pub seeded: bool,
}

/// [`CACHE_FILE`]'s shape.
#[derive(Debug, Default, Serialize, Deserialize)]
struct CacheFile {
    /// The last good answers, by normalized name.
    #[serde(default)]
    names: BTreeMap<String, Entry>,
    /// The forget requests applied (`dns_forget:<name>` -> the request's time), so a restart
    /// does not apply one again ([`NodeResolver::forget_request`]).
    #[serde(default)]
    forgotten: BTreeMap<String, i64>,
}

/// What [`CACHE_FILE`] holds once read.
#[derive(Default)]
struct Loaded {
    /// The last good answers, seeded.
    names: BTreeMap<String, Entry>,
    /// The forget requests applied before (name -> the request's time).
    forgotten: BTreeMap<String, i64>,
}

/// [`NodeResolver::with_options`]'s knobs; the defaults are the production values.
#[derive(Clone)]
pub struct Options {
    /// A good answer is used this long without asking again ([`MIN_TTL_SECS`] in production).
    pub min_ttl_secs: i64,
    /// A last good answer is served this long when every tier fails ([`SERVE_STALE_SECS`] in
    /// production).
    pub serve_stale_secs: i64,
    /// How long one tier may take before the next one is asked.
    pub tier_timeout: Duration,
    /// Unix seconds (the tests' clock).
    pub clock: Arc<dyn Fn() -> i64 + Send + Sync>,
}

impl Default for Options {
    fn default() -> Self {
        let clock: Arc<dyn Fn() -> i64 + Send + Sync> = Arc::new(crate::util::now);
        Options {
            min_ttl_secs: MIN_TTL_SECS.to_i64(),
            serve_stale_secs: SERVE_STALE_SECS.to_i64(),
            tier_timeout: Duration::from_secs(5),
            clock,
        }
    }
}

/// How a nameserver is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proto {
    /// Plain DNS over UDP.
    Udp,
    /// Plain DNS over TCP.
    Tcp,
    /// DNS-over-TLS (RFC 7858).
    Tls,
    /// DNS-over-HTTPS (RFC 8484).
    Https,
}

impl Proto {
    pub fn port(self) -> u16 {
        match self {
            Proto::Udp | Proto::Tcp => 53,
            Proto::Tls => 853,
            Proto::Https => 443,
        }
    }
    pub fn encrypted(self) -> bool {
        matches!(self, Proto::Tls | Proto::Https)
    }
}

/// One nameserver: always an address (a resolver named by a name would need a resolver).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    /// How it is reached.
    pub proto: Proto,
    /// Its address and port.
    pub addr: SocketAddr,
    /// The name the TLS certificate is checked against (DoT, DoH); none: the address.
    pub tls_name: Option<String>,
}

/// A node.toml `dns` / `dns_fallback` entry: `9.9.9.9`, `127.0.0.1:5353`, `udp://`, `tcp://`,
/// `tls://9.9.9.9#dns.quad9.net`, `https://1.1.1.1#cloudflare-dns.com`.
pub fn parse_server(s: &str) -> Result<Server, String> {
    let s = s.trim();
    let (proto, rest) = match s.split_once("://") {
        Some(("udp", r)) => (Proto::Udp, r),
        Some(("tcp", r)) => (Proto::Tcp, r),
        Some(("tls", r)) => (Proto::Tls, r),
        Some(("https", r)) => (Proto::Https, r),
        Some((other, _)) => {
            return Err(format!(
                "{s}: unknown scheme {other}:// (udp, tcp, tls or https)"
            ))
        }
        None => (Proto::Udp, s),
    };
    let (addr, tls_name) = match rest.split_once('#') {
        Some((a, n)) => (a, Some(n.trim().to_string()).filter(|n| !n.is_empty())),
        None => (rest, None),
    };
    let addr = addr.trim().trim_end_matches('/');
    let addr = if let Ok(sa) = addr.parse::<SocketAddr>() {
        sa
    } else if let Ok(ip) = addr
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
    {
        SocketAddr::new(ip, proto.port())
    } else {
        return Err(format!(
            "{s}: not an IP address (a resolver is named by its address)"
        ));
    };
    Ok(Server {
        proto,
        addr,
        tls_name,
    })
}

/// node.toml `dns_fallback` as the encrypted and the plain fallback tier: none named = Quad9 and
/// Cloudflare ([`default_fallback`]), `["off"]` = none.
pub fn fallback_servers(configured: &[String]) -> Result<(Vec<Server>, Vec<Server>), String> {
    let given: Vec<&str> = configured
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if given.iter().any(|s| s.eq_ignore_ascii_case("off")) {
        return Ok((Vec::new(), Vec::new()));
    }
    if given.is_empty() {
        return Ok(default_fallback());
    }
    let mut encrypted = Vec::new();
    let mut plain = Vec::new();
    for s in given {
        let server = parse_server(s)?;
        if server.proto.encrypted() {
            encrypted.push(server);
        } else {
            plain.push(server);
        }
    }
    Ok((encrypted, plain))
}

/// What the encrypted fallback tier's TLS trusts: the default servers (Quad9 and Cloudflare) are
/// known, so their CAs' roots only ([`TrustPolicy::public_dns`]); servers the operator names are
/// not, so the public set. A `dns_fallback` that does not parse means the default servers.
pub fn fallback_policy(configured: &[String]) -> TrustPolicy {
    let default = match fallback_servers(configured) {
        Ok(servers) => servers == default_fallback(),
        Err(_) => true,
    };
    if !default {
        return TrustPolicy::WebPki;
    }
    TrustPolicy::public_dns().unwrap_or_else(|e| {
        log::error!(target: "azlin::dns", "the DNS fallback's trusted roots do not load ({e}): its DoT and DoH are not trusted");
        TrustPolicy::Pinned(Vec::new())
    })
}

/// The public resolvers of the default fallback: Quad9 first (no logging, Swiss), then Cloudflare.
/// Each with the name its certificate carries.
const PUBLIC: [(&str, [Ipv4Addr; 2]); 2] = [
    (
        "dns.quad9.net",
        [Ipv4Addr::new(9, 9, 9, 9), Ipv4Addr::new(149, 112, 112, 112)],
    ),
    (
        "cloudflare-dns.com",
        [Ipv4Addr::new(1, 1, 1, 1), Ipv4Addr::new(1, 0, 0, 1)],
    ),
];

/// Quad9 and Cloudflare: DoT and DoH first, plain UDP last. IPv4 only, because the nodes reach the
/// internet over IPv4 (they listen on IPv4 only).
pub fn default_fallback() -> (Vec<Server>, Vec<Server>) {
    let server = |proto: Proto, ip: Ipv4Addr, name: Option<&str>| Server {
        proto,
        addr: SocketAddr::new(IpAddr::V4(ip), proto.port()),
        tls_name: name.map(String::from),
    };
    let mut encrypted = Vec::new();
    // The first round: each provider's first address over DoT, then over DoH. The second
    // addresses over DoT come after that.
    for (name, [first, _]) in PUBLIC {
        encrypted.push(server(Proto::Tls, first, Some(name)));
    }
    for (name, [first, _]) in PUBLIC {
        encrypted.push(server(Proto::Https, first, Some(name)));
    }
    for (name, [_, second]) in PUBLIC {
        encrypted.push(server(Proto::Tls, second, Some(name)));
    }
    let mut plain = Vec::new();
    for (_, [first, _]) in PUBLIC {
        plain.push(server(Proto::Udp, first, None));
    }
    for (_, [_, second]) in PUBLIC {
        plain.push(server(Proto::Udp, second, None));
    }
    (encrypted, plain)
}

/// One tier on `n0-dns-resolver`.
struct N0Tier {
    /// [`Upstream::label`].
    label: String,
    /// The n0 resolver with this tier's servers.
    resolver: n0_dns_resolver::DnsResolver,
}

impl N0Tier {
    /// `servers`, or the system's configuration (`/etc/resolv.conf`) when `system`; DoT and DoH
    /// trust what `trust` names.
    fn new(
        label: &str,
        servers: &[Server],
        system: bool,
        min_ttl_secs: i64,
        trust: &TrustPolicy,
    ) -> N0Tier {
        let mut b = n0_dns_resolver::DnsResolver::builder()
            .nameservers(servers.iter().map(to_n0))
            .cache_min_ttl(Duration::from_secs(min_ttl_secs.max(0) as u64));
        if system {
            b = b.use_system_config();
        }
        if let Some(tls) = tls_client_config(trust) {
            b = b.tls_client_config(tls);
        }
        N0Tier {
            label: label.to_string(),
            resolver: b.build(),
        }
    }
}

fn to_n0(s: &Server) -> n0_dns_resolver::Nameserver {
    use n0_dns_resolver::{DnsProtocol, Nameserver};
    let proto = match s.proto {
        Proto::Udp => DnsProtocol::Udp,
        Proto::Tcp => DnsProtocol::Tcp,
        Proto::Tls => DnsProtocol::Tls,
        Proto::Https => DnsProtocol::Https,
    };
    match &s.tls_name {
        Some(name) if s.proto.encrypted() => {
            Nameserver::with_server_name(s.addr, proto, name.clone())
        }
        _ => Nameserver::new(s.addr, proto),
    }
}

/// The TLS of DoT and DoH: the roots `trust` names, with the node's crypto provider (aws-lc-rs).
/// Pinned roots (the default servers') report a certificate under none of them as a `tls_pin`
/// event (ENTERPRISE27 n08): the encrypted tier is then off, and the event says why.
pub(crate) fn tls_client_config(trust: &TrustPolicy) -> Option<rustls::ClientConfig> {
    let roots = Arc::new(super::trust::roots_for(trust));
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let builder = match rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
    {
        Ok(b) => b,
        Err(e) => {
            log::warn!(target: "azlin::dns", "no TLS for DNS-over-TLS/HTTPS: {e}");
            return None;
        }
    };
    if !matches!(trust, TrustPolicy::Pinned(_)) {
        return Some(builder.with_root_certificates(roots).with_no_client_auth());
    }
    let webpki =
        rustls::client::WebPkiServerVerifier::builder_with_provider(roots, provider).build();
    match webpki {
        Ok(inner) => {
            let verifier = Arc::new(super::trust::PinReporting {
                end: super::trust::Pinned::PublicDns,
                inner,
            });
            Some(
                builder
                    .dangerous()
                    .with_custom_certificate_verifier(verifier)
                    .with_no_client_auth(),
            )
        }
        Err(e) => {
            log::warn!(target: "azlin::dns", "no TLS for DNS-over-TLS/HTTPS: {e}");
            None
        }
    }
}

impl Upstream for N0Tier {
    fn label(&self) -> &str {
        &self.label
    }

    fn lookup_ip<'a>(&'a self, host: &'a str) -> IpAnswer<'a> {
        Box::pin(async move {
            let (v4, v6) = tokio::join!(
                self.resolver.lookup_ipv4(host),
                self.resolver.lookup_ipv6(host)
            );
            combine_families(v4.map_err(tier_error), v6.map_err(tier_error))
        })
    }

    fn lookup_txt<'a>(&'a self, host: &'a str) -> Answer<'a, Vec<Vec<Box<[u8]>>>> {
        Box::pin(async move {
            let records = self
                .resolver
                .lookup_txt(host)
                .await
                .map_err(|e| e.to_string())?;
            Ok(records
                .into_iter()
                .map(|r| r.into_boxed_slices().into_vec())
                .collect())
        })
    }
}

/// A resolver error as a tier's: NXDOMAIN apart from every other failure.
fn tier_error(e: n0_dns_resolver::Error) -> TierError {
    match e {
        n0_dns_resolver::Error::NxDomain { .. } => TierError::NxDomain,
        other => TierError::Failed(other.to_string()),
    }
}

/// A name's addresses from its A and AAAA lookups: IPv4 first, and only IPv4 when there is any (the
/// nodes reach the internet over IPv4); an NXDOMAIN of either family when neither has an address
/// (the name does not exist, whatever the type).
pub fn combine_families(
    v4: Result<Vec<Ipv4Addr>, TierError>,
    v6: Result<Vec<std::net::Ipv6Addr>, TierError>,
) -> Result<Vec<IpAddr>, TierError> {
    match (v4, v6) {
        (Ok(a), _) if !a.is_empty() => Ok(a.into_iter().map(IpAddr::V4).collect()),
        (_, Ok(a)) if !a.is_empty() => Ok(a.into_iter().map(IpAddr::V6).collect()),
        (Err(TierError::NxDomain), _) | (_, Err(TierError::NxDomain)) => Err(TierError::NxDomain),
        (Err(e), _) | (Ok(_), Err(e)) => Err(e),
        (Ok(_), Ok(_)) => Err(TierError::Failed("no address".to_string())),
    }
}

/// Why a name is served from a stale answer.
#[derive(Debug, Clone, PartialEq, Eq)]
struct StaleMark {
    /// When its first stale answer was served (unix seconds).
    since: i64,
    /// A tier said NXDOMAIN (a name of the operator's zones: kept until `dns forget`).
    nxdomain: bool,
    /// What the tiers said last.
    error: String,
}

/// A name served stale (`/admin/status` `dns.stale_names`, `azctl dns stale`): the admin
/// document's type.
pub use azlin_proto::admin_doc::StaleName;

/// The most own zones kept ([`NodeResolver::set_own_zones`]).
pub const MAX_OWN_ZONES: usize = 16;

/// Whether `host` (normalized) is one of `zones` or a name under one, on whole labels.
fn own_in(zones: &[String], host: &str) -> bool {
    zones.iter().any(|z| {
        host == z
            || host
                .strip_suffix(z.as_str())
                .is_some_and(|rest| rest.ends_with('.'))
    })
}

/// The cache and what the resolver remembers about each name.
#[derive(Default)]
struct State {
    /// The last good answers by normalized name, at most [`MAX_NAMES`].
    names: BTreeMap<String, Entry>,
    /// When every tier last failed for a name. For [`STALE_RETRY_SECS`] after that its stale
    /// answer is served without asking, so an outage does not mean a slow lookup every time. At
    /// most [`MAX_NAMES`] entries.
    failed_at: BTreeMap<String, i64>,
    /// When [`CACHE_FILE`] was last written.
    persisted_at: i64,
    /// The names whose last lookup was served stale (bounded like `names`: only cached names).
    stale: BTreeMap<String, StaleMark>,
    /// The operator's own zones: an NXDOMAIN under them keeps the stale answer.
    own_zones: Vec<String>,
    /// The forget requests applied: name -> the request's time (kept in [`CACHE_FILE`]).
    forgotten: BTreeMap<String, i64>,
}

struct Inner {
    /// The tiers, asked in order.
    tiers: Vec<Box<dyn Upstream>>,
    /// How many lookups each tier answered, in tier order, for `/admin/status`.
    answered_by: Vec<AtomicU64>,
    /// The cache and its marks.
    state: Mutex<State>,
    /// Where [`CACHE_FILE`] is. None: nothing is kept across restarts.
    path: Option<PathBuf>,
    /// The knobs (production values outside the tests).
    opts: Options,
    /// Lookups of names (not of addresses or localhost), for `/admin/status`.
    lookups: AtomicU64,
    /// Lookups answered from the cache inside the minimum TTL.
    cached: AtomicU64,
    /// Lookups answered with a stale answer.
    stale: AtomicU64,
    /// Lookups that failed.
    failed: AtomicU64,
    /// What the tiers said when every one of them last failed, for `/admin/status`.
    last_error: Mutex<Option<String>>,
    /// Since when a fallback tier answers and the primary does not (unix seconds; 0 while the
    /// primary answers). The heartbeat reports it for the watcher's `dns-fallback` alert.
    fallback_since: AtomicI64,
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        // A panic while holding the lock leaves plain data behind: keep using it.
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// The node's resolver; clones share one cache.
#[derive(Clone)]
pub struct NodeResolver {
    /// Shared by every clone.
    inner: Arc<Inner>,
}

impl fmt::Debug for NodeResolver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let tiers: Vec<&str> = self.inner.tiers.iter().map(|t| t.label()).collect();
        f.debug_struct("NodeResolver")
            .field("tiers", &tiers)
            .finish()
    }
}

/// `host` as the cache keys it: lower case, no trailing dot, no IPv6 brackets.
fn normalize(host: &str) -> String {
    host.trim()
        .trim_end_matches('.')
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase()
}

/// The last good answers in `path` younger than `stale_for`, each marked as seeded, and the forget
/// requests applied within the same window.
fn load(path: &Path, now: i64, stale_for: i64) -> Loaded {
    let too_big = std::fs::metadata(path)
        .map(|m| m.len() > MAX_CACHE_FILE_BYTES)
        .unwrap_or(false);
    if too_big {
        log::warn!(target: "azlin::dns", "{}: larger than {MAX_CACHE_FILE_BYTES} bytes; starting with an empty cache", path.display());
        return Loaded::default();
    }
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Loaded::default(),
        Err(e) => {
            log::warn!(target: "azlin::dns", "{}: {e}; starting with an empty cache", path.display());
            return Loaded::default();
        }
    };
    match serde_json::from_slice::<CacheFile>(&bytes) {
        Ok(f) => Loaded {
            names: newest(
                f.names
                    .into_iter()
                    .filter(|(_, e)| !e.addrs.is_empty() && now.saturating_sub(e.at) <= stale_for),
                |e| e.at,
            )
            .into_iter()
            .map(|(name, mut e)| {
                e.seeded = true;
                (normalize(&name), e)
            })
            .collect(),
            forgotten: newest(
                f.forgotten
                    .into_iter()
                    .filter(|(_, at)| now.saturating_sub(*at) <= stale_for),
                |at| *at,
            )
            .into_iter()
            .map(|(name, at)| (normalize(&name), at))
            .collect(),
        },
        Err(e) => {
            log::warn!(target: "azlin::dns", "{}: {e}; starting with an empty cache", path.display());
            Loaded::default()
        }
    }
}

/// The newest [`MAX_NAMES`] of `items` by `at`, oldest first (so of two that normalize to one
/// name the newer is kept). The cache evicts its oldest past the bound; a restart keeps the same
/// ones, not the alphabetically first (TESTREVIEW27 dns.rs:52).
fn newest<T>(items: impl Iterator<Item = (String, T)>, at: impl Fn(&T) -> i64) -> Vec<(String, T)> {
    let mut v: Vec<(String, T)> = items.collect();
    v.sort_by_key(|(name, t)| (std::cmp::Reverse(at(t)), name.clone()));
    v.truncate(MAX_NAMES);
    v.reverse();
    v
}

/// Writes `names` and `forgotten` to `path` through a temporary file, so a crash leaves the old
/// file or the new one.
fn save(
    path: &Path,
    names: &BTreeMap<String, Entry>,
    forgotten: &BTreeMap<String, i64>,
) -> Result<(), String> {
    let file = CacheFile {
        names: names.clone(),
        forgotten: forgotten.clone(),
    };
    let bytes = serde_json::to_vec(&file).map_err(|e| e.to_string())?;
    crate::util::durable::DurableFile::new(path)
        .replace(&bytes)
        .map_err(|e| format!("{}: {e}", path.display()))
}

impl NodeResolver {
    /// The node's resolver from node.toml: `dns` the primary tier (none: the system's
    /// configuration), `dns_fallback` the fallback tiers ([`fallback_servers`]), the last good
    /// answers in `cache` (the first data disk's [`CACHE_FILE`]). `min_ttl_secs`: the dev knob.
    pub fn for_node(
        dns: &[String],
        fallback: &[String],
        cache: Option<PathBuf>,
        min_ttl_secs: Option<i64>,
    ) -> NodeResolver {
        let mut opts = Options::default();
        if let Some(t) = min_ttl_secs {
            opts.min_ttl_secs = t.max(0);
        }
        let mut primary = Vec::new();
        for s in dns {
            match parse_server(s) {
                Ok(server) => primary.push(server),
                Err(e) => log::warn!(target: "azlin::dns", "node.toml dns: {e}; skipped"),
            }
        }
        let (encrypted, plain) = match fallback_servers(fallback) {
            Ok(f) => f,
            Err(e) => {
                log::warn!(target: "azlin::dns", "node.toml dns_fallback: {e}; Quad9 and Cloudflare instead");
                default_fallback()
            }
        };
        // the primary's servers are the operator's (or the system's): their CA is not known
        let mut tiers: Vec<Box<dyn Upstream>> = vec![Box::new(N0Tier::new(
            "primary",
            &primary,
            primary.is_empty(),
            opts.min_ttl_secs,
            &TrustPolicy::WebPki,
        ))];
        if !encrypted.is_empty() {
            tiers.push(Box::new(N0Tier::new(
                "encrypted fallback",
                &encrypted,
                false,
                opts.min_ttl_secs,
                &fallback_policy(fallback),
            )));
        }
        if !plain.is_empty() {
            tiers.push(Box::new(N0Tier::new(
                "plain fallback",
                &plain,
                false,
                opts.min_ttl_secs,
                &TrustPolicy::WebPki,
            )));
        }
        NodeResolver::with_options(tiers, cache, opts)
    }

    /// A resolver over `tiers` (asked in order), its last good answers kept in `path` and read
    /// from it now.
    pub fn with_options(
        tiers: Vec<Box<dyn Upstream>>,
        path: Option<PathBuf>,
        opts: Options,
    ) -> NodeResolver {
        let answered_by = tiers.iter().map(|_| AtomicU64::new(0)).collect();
        let now = (opts.clock)();
        let Loaded { names, forgotten } = path
            .as_deref()
            .map(|p| load(p, now, opts.serve_stale_secs))
            .unwrap_or_default();
        if !names.is_empty() {
            log::info!(target: "azlin::dns", "{} last good answer(s) from {CACHE_FILE}", names.len());
        }
        NodeResolver {
            inner: Arc::new(Inner {
                tiers,
                answered_by,
                state: Mutex::new(State {
                    names,
                    forgotten,
                    persisted_at: now,
                    ..State::default()
                }),
                path,
                opts,
                lookups: AtomicU64::new(0),
                cached: AtomicU64::new(0),
                stale: AtomicU64::new(0),
                failed: AtomicU64::new(0),
                last_error: Mutex::new(None),
                fallback_since: AtomicI64::new(0),
            }),
        }
    }

    /// The addresses of `host`: from the cache inside the minimum TTL, else the first tier that
    /// answers, else the last good answer up to [`SERVE_STALE_SECS`] old.
    pub async fn lookup(&self, host: &str) -> Result<Vec<IpAddr>, String> {
        let i = &self.inner;
        let host = normalize(host);
        if let Ok(ip) = host.parse::<IpAddr>() {
            return Ok(vec![ip]);
        }
        if host == "localhost" || host.ends_with(".localhost") {
            return Ok(vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]);
        }
        i.lookups.fetch_add(1, Ordering::Relaxed);
        let now = (i.opts.clock)();
        let (cached, failed_at) = {
            let st = i.state();
            (
                st.names.get(&host).cloned(),
                st.failed_at.get(&host).copied(),
            )
        };
        if let Some(e) = &cached {
            let age = now.saturating_sub(e.at);
            if !e.seeded && age < i.opts.min_ttl_secs {
                i.cached.fetch_add(1, Ordering::Relaxed);
                return Ok(e.addrs.clone());
            }
            let failed_recently =
                failed_at.is_some_and(|f| now.saturating_sub(f) < STALE_RETRY_SECS.to_i64());
            if failed_recently && age <= i.opts.serve_stale_secs {
                i.stale.fetch_add(1, Ordering::Relaxed);
                return Ok(e.addrs.clone());
            }
        }
        let mut errors = Vec::new();
        let mut nxdomain = false;
        for (index, (tier, count)) in i.tiers.iter().zip(&i.answered_by).enumerate() {
            match tokio::time::timeout(i.opts.tier_timeout, tier.lookup_ip(&host)).await {
                Ok(Ok(addrs)) if !addrs.is_empty() => {
                    count.fetch_add(1, Ordering::Relaxed);
                    // the primary (tier 0) answering ends a fallback stretch; a fallback's answer
                    // starts one unless it runs already
                    if index == 0 {
                        i.fallback_since.store(0, Ordering::Relaxed);
                    } else if i.fallback_since.load(Ordering::Relaxed) == 0 {
                        i.fallback_since.store(now.max(1), Ordering::Relaxed);
                    }
                    if !errors.is_empty() {
                        log::warn!(target: "azlin::dns", "{host}: answered by the {} ({})", tier.label(), errors.join("; "));
                    }
                    self.remember(&host, &addrs, now);
                    return Ok(addrs);
                }
                Ok(Ok(_)) => errors.push(format!("{}: no address", tier.label())),
                Ok(Err(e)) => {
                    nxdomain |= e == TierError::NxDomain;
                    errors.push(format!("{}: {e}", tier.label()))
                }
                Err(_) => errors.push(format!(
                    "{}: no answer within {} ms",
                    tier.label(),
                    i.opts.tier_timeout.as_millis()
                )),
            }
        }
        let error = if errors.is_empty() {
            format!("{host}: no resolver configured")
        } else {
            format!("{host}: {}", errors.join("; "))
        };
        *i.last_error.lock().unwrap_or_else(|p| p.into_inner()) = Some(error.clone());
        {
            let mut st = i.state();
            st.failed_at.insert(host.clone(), now);
            // Bounded like the answers: a name nobody resolved for a while goes first.
            while st.failed_at.len() > MAX_NAMES {
                let oldest = st
                    .failed_at
                    .iter()
                    .min_by_key(|(_, at)| **at)
                    .map(|(n, _)| n.clone());
                match oldest {
                    Some(n) => st.failed_at.remove(&n),
                    None => break,
                };
            }
        }
        if let Some(e) = cached {
            let age = now.saturating_sub(e.at);
            if nxdomain && !self.is_own(&host) {
                // RFC 8767: an NXDOMAIN is an answer. Only the operator's own names keep theirs.
                self.drop_name(&host);
                i.failed.fetch_add(1, Ordering::Relaxed);
                log::warn!(target: "azlin::dns", "{error}: {host} is not in the operator's zones, its last good answer from {age} s ago is dropped (RFC 8767)");
                return Err(error);
            }
            if age <= i.opts.serve_stale_secs {
                i.stale.fetch_add(1, Ordering::Relaxed);
                self.mark_stale(&host, now, nxdomain, &error);
                log::warn!(target: "azlin::dns", "every resolver failed ({error}); serving the answer from {age} s ago");
                return Ok(e.addrs);
            }
        }
        i.failed.fetch_add(1, Ordering::Relaxed);
        log::warn!(target: "azlin::dns", "{error}");
        Err(error)
    }

    /// `host` served stale now: since its first stale answer; an NXDOMAIN once seen stays noted.
    fn mark_stale(&self, host: &str, now: i64, nxdomain: bool, error: &str) {
        let mut st = self.inner.state();
        let (since, seen) = st
            .stale
            .get(host)
            .map(|m| (m.since, m.nxdomain))
            .unwrap_or((now, false));
        st.stale.insert(
            host.to_string(),
            StaleMark {
                since,
                nxdomain: nxdomain || seen,
                error: error.chars().take(300).collect(),
            },
        );
        // only cached names are marked, and the cache holds MAX_NAMES: this bound never bites
        while st.stale.len() > MAX_NAMES {
            let oldest = st
                .stale
                .iter()
                .min_by_key(|(_, m)| m.since)
                .map(|(n, _)| n.clone());
            match oldest {
                Some(n) => st.stale.remove(&n),
                None => break,
            };
        }
    }

    /// Drops `host` (normalized) from the cache and writes [`CACHE_FILE`] without it; whether it
    /// was cached.
    fn drop_name(&self, host: &str) -> bool {
        self.drop_name_for(host, None)
    }

    /// [`NodeResolver::drop_name`], noting the forget request of `at` when given (bounded: the
    /// oldest goes first past [`MAX_NAMES`]).
    fn drop_name_for(&self, host: &str, at: Option<i64>) -> bool {
        let i = &self.inner;
        let (had, names, forgotten) = {
            let mut st = i.state();
            st.failed_at.remove(host);
            st.stale.remove(host);
            let had = st.names.remove(host).is_some();
            if let Some(at) = at {
                st.forgotten.insert(host.to_string(), at);
                while st.forgotten.len() > MAX_NAMES {
                    let oldest = st
                        .forgotten
                        .iter()
                        .min_by_key(|(_, at)| **at)
                        .map(|(n, _)| n.clone());
                    match oldest {
                        Some(n) => st.forgotten.remove(&n),
                        None => break,
                    };
                }
            }
            st.persisted_at = (i.opts.clock)();
            (had, st.names.clone(), st.forgotten.clone())
        };
        if let Some(p) = &i.path {
            if let Err(e) = save(p, &names, &forgotten) {
                log::warn!(target: "azlin::dns", "{CACHE_FILE}: {e}");
            }
        }
        had
    }

    /// Keeps a good answer, and writes [`CACHE_FILE`] when it changed (else at most hourly).
    fn remember(&self, host: &str, addrs: &[IpAddr], now: i64) {
        let i = &self.inner;
        let snapshot = {
            let mut st = i.state();
            st.failed_at.remove(host);
            st.stale.remove(host);
            let changed = st.names.get(host).map(|e| e.addrs != addrs).unwrap_or(true);
            st.names.insert(
                host.to_string(),
                Entry {
                    addrs: addrs.to_vec(),
                    at: now,
                    seeded: false,
                },
            );
            while st.names.len() > MAX_NAMES {
                let oldest = st
                    .names
                    .iter()
                    .min_by_key(|(_, e)| e.at)
                    .map(|(n, _)| n.clone());
                match oldest {
                    Some(n) => {
                        st.stale.remove(&n);
                        st.names.remove(&n)
                    }
                    None => break,
                };
            }
            if i.path.is_none()
                || !(changed || now.saturating_sub(st.persisted_at) >= PERSIST_EVERY_SECS)
            {
                return;
            }
            st.persisted_at = now;
            (st.names.clone(), st.forgotten.clone())
        };
        if let Some(p) = &i.path {
            if let Err(e) = save(p, &snapshot.0, &snapshot.1) {
                log::warn!(target: "azlin::dns", "{CACHE_FILE}: {e}");
            }
        }
    }

    /// The TXT records of `host` from the first tier that answers (iroh's address lookup; not
    /// cached here, `n0-dns-resolver` caches them by their TTL).
    pub async fn lookup_txt(&self, host: &str) -> Result<Vec<Vec<Box<[u8]>>>, String> {
        let i = &self.inner;
        let host = normalize(host);
        let mut errors = Vec::new();
        for tier in &i.tiers {
            match tokio::time::timeout(i.opts.tier_timeout, tier.lookup_txt(&host)).await {
                Ok(Ok(records)) => return Ok(records),
                Ok(Err(e)) => errors.push(format!("{}: {e}", tier.label())),
                Err(_) => errors.push(format!("{}: no answer", tier.label())),
            }
        }
        Err(format!("{host} TXT: {}", errors.join("; ")))
    }

    /// The operator's own zones (s3d sets them on every control poll: the block domain, the
    /// failover domain): an NXDOMAIN for a name in one of them keeps its stale answer; every other
    /// name loses it (RFC 8767). At most [`MAX_OWN_ZONES`], lower case, no trailing dot.
    pub fn set_own_zones(&self, zones: Vec<String>) {
        let mut own: Vec<String> = Vec::new();
        for z in zones {
            let z = normalize(&z);
            if !z.is_empty() && !own.contains(&z) && own.len() < MAX_OWN_ZONES {
                own.push(z);
            }
        }
        self.inner.state().own_zones = own;
    }

    /// Whether `host` is in one of the operator's own zones.
    pub fn is_own(&self, host: &str) -> bool {
        let host = normalize(host);
        own_in(&self.inner.state().own_zones, &host)
    }

    /// The operator's word that `host` really does not exist any more (`azctl dns forget`): its
    /// last good answer leaves the cache and [`CACHE_FILE`] now; the next lookup asks the tiers.
    /// Whether the name was cached. Logged as a `dns_forget` event (it reaches Turso).
    pub fn forget(&self, host: &str) -> bool {
        let host = normalize(host);
        let had = self.drop_name(&host);
        if had {
            log::warn!(target: "azlin::dns_forget", "{host}: its last good answer is forgotten on the operator's word (azctl dns forget); the resolvers decide from now on");
        } else {
            log::warn!(target: "azlin::dns_forget", "{host}: asked to forget it (azctl dns forget), it was not cached");
        }
        had
    }

    /// A forget request of the operator (`node_config` `dns_forget:<name>`, made at `at`): applied
    /// once - the request's time is kept with the cache in [`CACHE_FILE`], so a poll or a restart
    /// that sees it again does nothing. `Some(was cached)` when applied now, none when it was
    /// applied before.
    pub fn forget_request(&self, host: &str, at: i64) -> Option<bool> {
        let host = normalize(host);
        let applied = self.inner.state().forgotten.get(&host).copied();
        if applied.is_some_and(|done| done >= at) {
            return None;
        }
        let had = self.drop_name_for(&host, Some(at));
        log::warn!(target: "azlin::dns_forget", "{host}: forgotten on the operator's word (azctl dns forget, asked at {at}){}", if had { "" } else { "; it was not cached" });
        Some(had)
    }

    /// The names served stale now, oldest first.
    pub fn stale_names(&self) -> Vec<StaleName> {
        let st = self.inner.state();
        let mut out: Vec<StaleName> = st
            .stale
            .iter()
            .filter_map(|(name, m)| {
                let e = st.names.get(name)?;
                Some(StaleName {
                    name: name.clone(),
                    addrs: e.addrs.clone(),
                    answered_at: UnixSecs::new(e.at),
                    stale_since: m.since,
                    nxdomain: m.nxdomain,
                    own: own_in(&st.own_zones, name),
                    error: m.error.clone(),
                })
            })
            .collect();
        out.sort_by_key(|s| s.stale_since);
        out
    }

    /// Since when only a fallback tier answers this node: set by a fallback's answer, cleared by
    /// the primary's next answer (the watcher's `dns-fallback` alert).
    pub fn fallback_since(&self) -> Option<i64> {
        let v = self.inner.fallback_since.load(Ordering::Relaxed);
        (v > 0).then_some(v)
    }

    /// Since when the node serves a name from a stale answer: the oldest of [`Self::stale_names`]
    /// (the watcher's `dns-stale` alert).
    pub fn oldest_stale_since(&self) -> Option<i64> {
        self.stale_names().iter().map(|s| s.stale_since).min()
    }

    /// `/admin/status.dns`.
    pub fn status(&self) -> azlin_proto::admin_doc::DnsStatus {
        let i = &self.inner;
        let answered_by = i
            .tiers
            .iter()
            .zip(&i.answered_by)
            .map(|(t, n)| (t.label().to_string(), n.load(Ordering::Relaxed)))
            .collect();
        let stale_names = self.stale_names();
        // one guard: a second `i.state()` in this literal waited on the first for good
        let (own_zones, names) = {
            let st = i.state();
            (st.own_zones.clone(), st.names.len() as u64)
        };
        azlin_proto::admin_doc::DnsStatus {
            stale_names,
            own_zones,
            tiers: i.tiers.iter().map(|t| t.label().to_string()).collect(),
            lookups: i.lookups.load(Ordering::Relaxed),
            cached: i.cached.load(Ordering::Relaxed),
            stale: i.stale.load(Ordering::Relaxed),
            failed: i.failed.load(Ordering::Relaxed),
            answered_by,
            names,
            last_error: i
                .last_error
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone(),
        }
    }
}

/// reqwest asks the node's resolver (`util::http::build_client_with`): port 0 is the URL's port.
impl reqwest::dns::Resolve for NodeResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let this = self.clone();
        let host = name.as_str().to_string();
        Box::pin(async move {
            type BoxError = Box<dyn std::error::Error + Send + Sync>;
            let addrs = this
                .lookup(&host)
                .await
                .map_err(|e| -> BoxError { e.into() })?;
            let addrs: reqwest::dns::Addrs =
                Box::new(addrs.into_iter().map(|ip| SocketAddr::new(ip, 0)));
            Ok::<reqwest::dns::Addrs, BoxError>(addrs)
        })
    }
}

/// iroh asks the node's resolver too (relay names, n0's address lookup): the same tiers, the same
/// cache.
#[cfg(feature = "iroh")]
mod for_iroh {
    use std::future::Future;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use std::pin::Pin;

    use iroh::dns::{BoxIter, DnsError, Resolver, TxtRecordData};

    use super::NodeResolver;

    type Lookup<T> = Pin<Box<dyn Future<Output = Result<BoxIter<T>, DnsError>> + Send + 'static>>;

    fn dns_error(e: String) -> DnsError {
        DnsError::from(n0_error::AnyError::from(e))
    }

    #[derive(Debug, Clone)]
    struct ForIroh(NodeResolver);

    impl Resolver for ForIroh {
        fn lookup_ipv4(&self, host: String) -> Lookup<Ipv4Addr> {
            let r = self.0.clone();
            Box::pin(async move {
                let addrs = r.lookup(&host).await.map_err(dns_error)?;
                let v4: Vec<Ipv4Addr> = addrs
                    .into_iter()
                    .filter_map(|a| match a {
                        IpAddr::V4(v) => Some(v),
                        IpAddr::V6(_) => None,
                    })
                    .collect();
                let it: BoxIter<Ipv4Addr> = Box::new(v4.into_iter());
                Ok(it)
            })
        }

        fn lookup_ipv6(&self, host: String) -> Lookup<Ipv6Addr> {
            let r = self.0.clone();
            Box::pin(async move {
                let addrs = r.lookup(&host).await.map_err(dns_error)?;
                let v6: Vec<Ipv6Addr> = addrs
                    .into_iter()
                    .filter_map(|a| match a {
                        IpAddr::V6(v) => Some(v),
                        IpAddr::V4(_) => None,
                    })
                    .collect();
                let it: BoxIter<Ipv6Addr> = Box::new(v6.into_iter());
                Ok(it)
            })
        }

        fn lookup_txt(&self, host: String) -> Lookup<TxtRecordData> {
            let r = self.0.clone();
            Box::pin(async move {
                let records = r.lookup_txt(&host).await.map_err(dns_error)?;
                let out: Vec<TxtRecordData> =
                    records.into_iter().map(TxtRecordData::from).collect();
                let it: BoxIter<TxtRecordData> = Box::new(out.into_iter());
                Ok(it)
            })
        }

        /// Nothing: the node's cache is its insurance against an outage, a network change keeps it.
        fn clear_cache(&self) {}

        fn reset(&self) -> Box<dyn Resolver> {
            Box::new(self.clone())
        }
    }

    impl NodeResolver {
        /// This resolver as iroh's (`iroh::endpoint::Builder::dns_resolver`).
        pub fn for_iroh(&self) -> iroh::dns::DnsResolver {
            iroh::dns::DnsResolver::custom(ForIroh(self.clone()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicI64, AtomicUsize};

    /// What a fake tier does.
    #[derive(Clone)]
    enum Mode {
        /// Answers with these addresses.
        Answer(Vec<IpAddr>),
        /// Fails like a SERVFAIL.
        Fail,
        /// The name does not exist.
        NxDomain,
        /// A black hole: never answers.
        Hang,
    }

    struct Fake {
        /// The tier's label.
        label: &'static str,
        /// What it does now, shared with its [`Tier`] handle.
        mode: Arc<Mutex<Mode>>,
        /// How often it was asked, shared with its [`Tier`] handle.
        calls: Arc<AtomicUsize>,
    }

    impl Upstream for Fake {
        fn label(&self) -> &str {
            self.label
        }
        fn lookup_ip<'a>(&'a self, _host: &'a str) -> IpAnswer<'a> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let mode = self.mode.lock().unwrap().clone();
            Box::pin(async move {
                match mode {
                    Mode::Answer(a) => Ok(a),
                    Mode::Fail => Err(TierError::Failed("SERVFAIL".to_string())),
                    Mode::NxDomain => Err(TierError::NxDomain),
                    Mode::Hang => std::future::pending::<Result<Vec<IpAddr>, TierError>>().await,
                }
            })
        }
    }

    /// The test's handle on a fake tier.
    struct Tier {
        /// What the fake tier does now.
        mode: Arc<Mutex<Mode>>,
        /// How often the fake tier was asked.
        calls: Arc<AtomicUsize>,
    }

    impl Tier {
        fn set(&self, m: Mode) {
            *self.mode.lock().unwrap() = m;
        }
        fn calls(&self) -> usize {
            self.calls.load(Ordering::SeqCst)
        }
    }

    fn tier(label: &'static str, mode: Mode) -> (Box<dyn Upstream>, Tier) {
        let mode = Arc::new(Mutex::new(mode));
        let calls = Arc::new(AtomicUsize::new(0));
        let fake = Fake {
            label,
            mode: mode.clone(),
            calls: calls.clone(),
        };
        (Box::new(fake), Tier { mode, calls })
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn strings(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    struct Clock(Arc<AtomicI64>);

    impl Clock {
        fn at(&self, t: i64) {
            self.0.store(t, Ordering::SeqCst);
        }
    }

    fn resolver(
        tiers: Vec<Box<dyn Upstream>>,
        path: Option<PathBuf>,
        t0: i64,
    ) -> (NodeResolver, Clock) {
        let now = Arc::new(AtomicI64::new(t0));
        let n = now.clone();
        let opts = Options {
            tier_timeout: Duration::from_millis(100),
            clock: Arc::new(move || n.load(Ordering::SeqCst)),
            ..Options::default()
        };
        (NodeResolver::with_options(tiers, path, opts), Clock(now))
    }

    #[tokio::test]
    async fn a_failing_primary_hands_the_lookup_to_the_fallback() {
        let (p, primary) = tier("primary", Mode::Fail);
        let (f, fallback) = tier("encrypted fallback", Mode::Answer(vec![ip("10.0.0.7")]));
        let (r, _) = resolver(vec![p, f], None, 1_000);
        assert_eq!(r.lookup("turso.example").await, Ok(vec![ip("10.0.0.7")]));
        assert_eq!((primary.calls(), fallback.calls()), (1, 1));
        assert_eq!(r.status().answered_by.get("encrypted fallback"), Some(&1));
    }

    #[tokio::test]
    async fn a_primary_that_never_answers_times_out_and_the_next_tier_answers() {
        let (p, _) = tier("primary", Mode::Hang);
        let (e, _) = tier("encrypted fallback", Mode::Fail);
        let (u, plain) = tier("plain fallback", Mode::Answer(vec![ip("10.0.0.7")]));
        let (r, _) = resolver(vec![p, e, u], None, 1_000);
        assert_eq!(r.lookup("turso.example").await, Ok(vec![ip("10.0.0.7")]));
        assert_eq!(plain.calls(), 1);
        assert_eq!(r.status().answered_by.get("plain fallback"), Some(&1));
    }

    #[tokio::test]
    async fn a_working_primary_answers_and_no_fallback_is_asked() {
        let (p, _) = tier("primary", Mode::Answer(vec![ip("10.0.0.7")]));
        let (f, fallback) = tier("encrypted fallback", Mode::Answer(vec![ip("10.0.0.8")]));
        let (r, _) = resolver(vec![p, f], None, 1_000);
        assert_eq!(r.lookup("turso.example").await, Ok(vec![ip("10.0.0.7")]));
        assert_eq!(fallback.calls(), 0);
    }

    #[tokio::test]
    async fn an_answer_is_kept_for_the_minimum_ttl_then_asked_for_again() {
        let (p, primary) = tier("primary", Mode::Answer(vec![ip("10.0.0.7")]));
        let (r, clock) = resolver(vec![p], None, 1_000);
        r.lookup("turso.example").await.unwrap();
        clock.at(1_000 + MIN_TTL_SECS.to_i64() - 1);
        r.lookup("turso.example").await.unwrap();
        assert_eq!(
            primary.calls(),
            1,
            "inside the minimum TTL the cache answers"
        );
        assert_eq!(r.status().cached, 1);
        clock.at(1_000 + MIN_TTL_SECS.to_i64());
        r.lookup("turso.example").await.unwrap();
        assert_eq!(primary.calls(), 2);
    }

    #[tokio::test]
    async fn every_resolver_down_serves_the_last_good_answer_for_seven_days_then_fails() {
        let (p, primary) = tier("primary", Mode::Answer(vec![ip("10.0.0.7")]));
        let (f, _) = tier("plain fallback", Mode::Fail);
        let (r, clock) = resolver(vec![p, f], None, 1_000);
        r.lookup("turso.example").await.unwrap();
        primary.set(Mode::Hang);
        clock.at(1_000 + 3_600);
        assert_eq!(r.lookup("turso.example").await, Ok(vec![ip("10.0.0.7")]));
        assert_eq!(r.status().stale, 1);
        clock.at(1_000 + SERVE_STALE_SECS.to_i64());
        assert_eq!(
            r.lookup("turso.example").await,
            Ok(vec![ip("10.0.0.7")]),
            "still inside the seven days"
        );
        clock.at(1_000 + SERVE_STALE_SECS.to_i64() + 1);
        assert!(
            r.lookup("turso.example").await.is_err(),
            "past seven days the stale answer is gone"
        );
        assert_eq!(r.status().failed, 1);
    }

    #[tokio::test]
    async fn a_name_never_answered_fails_when_every_resolver_is_down() {
        let (p, _) = tier("primary", Mode::Fail);
        let (r, _) = resolver(vec![p], None, 1_000);
        let e = r.lookup("turso.example").await.unwrap_err();
        assert!(e.contains("turso.example") && e.contains("primary"), "{e}");
        assert!(r
            .status()
            .last_error
            .unwrap_or_default()
            .contains("turso.example"));
    }

    #[tokio::test]
    async fn during_an_outage_the_tiers_are_asked_again_only_every_half_minute() {
        let (p, primary) = tier("primary", Mode::Answer(vec![ip("10.0.0.7")]));
        let (r, clock) = resolver(vec![p], None, 1_000);
        r.lookup("turso.example").await.unwrap();
        primary.set(Mode::Fail);
        clock.at(1_400);
        r.lookup("turso.example").await.unwrap();
        assert_eq!(primary.calls(), 2);
        clock.at(1_401);
        r.lookup("turso.example").await.unwrap();
        assert_eq!(
            primary.calls(),
            2,
            "the stale answer without asking right after a failure"
        );
        clock.at(1_400 + STALE_RETRY_SECS.to_i64());
        r.lookup("turso.example").await.unwrap();
        assert_eq!(primary.calls(), 3);
    }

    #[tokio::test]
    async fn the_last_good_answers_are_kept_in_dns_cache_json_and_seed_the_next_boot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CACHE_FILE);
        {
            let (p, _) = tier("primary", Mode::Answer(vec![ip("10.0.0.7")]));
            let (r, _) = resolver(vec![p], Some(path.clone()), 1_000);
            r.lookup("Turso.Example.").await.unwrap();
        }
        assert!(
            path.exists(),
            "the answer is written to the first data disk"
        );
        // the next boot, a day later, during an outage
        let (p, primary) = tier("primary", Mode::Fail);
        let (r, _) = resolver(vec![p], Some(path.clone()), 1_000 + 86_400);
        assert_eq!(r.lookup("turso.example").await, Ok(vec![ip("10.0.0.7")]));
        assert_eq!(
            primary.calls(),
            1,
            "a seeded answer is asked for again before it is used"
        );
        assert_eq!(r.status().stale, 1);
    }

    #[tokio::test]
    async fn a_seeded_answer_gives_way_to_a_live_one_at_boot() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CACHE_FILE);
        std::fs::write(
            &path,
            r#"{"names":{"turso.example":{"addrs":["10.0.0.7"],"at":1000}}}"#,
        )
        .unwrap();
        let (p, primary) = tier("primary", Mode::Answer(vec![ip("10.0.0.8")]));
        let (r, _) = resolver(vec![p], Some(path), 1_010);
        assert_eq!(r.lookup("turso.example").await, Ok(vec![ip("10.0.0.8")]));
        assert_eq!(primary.calls(), 1);
    }

    #[tokio::test]
    async fn a_cache_file_past_the_serve_stale_window_seeds_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CACHE_FILE);
        std::fs::write(
            &path,
            r#"{"names":{"turso.example":{"addrs":["10.0.0.7"],"at":1000}}}"#,
        )
        .unwrap();
        let (p, _) = tier("primary", Mode::Fail);
        let (r, _) = resolver(vec![p], Some(path), 1_000 + SERVE_STALE_SECS.to_i64() + 1);
        assert!(r.lookup("turso.example").await.is_err());
    }

    #[tokio::test]
    async fn a_broken_cache_file_is_ignored_and_written_anew() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CACHE_FILE);
        std::fs::write(&path, "not json").unwrap();
        let (p, _) = tier("primary", Mode::Answer(vec![ip("10.0.0.7")]));
        let (r, _) = resolver(vec![p], Some(path.clone()), 1_000);
        assert_eq!(r.lookup("turso.example").await, Ok(vec![ip("10.0.0.7")]));
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(v["names"]["turso.example"]["addrs"][0], "10.0.0.7");
    }

    #[tokio::test]
    async fn an_ip_literal_or_localhost_is_never_sent_to_a_resolver() {
        let (p, primary) = tier("primary", Mode::Fail);
        let (r, _) = resolver(vec![p], None, 1_000);
        assert_eq!(r.lookup("127.0.0.1").await, Ok(vec![ip("127.0.0.1")]));
        assert_eq!(r.lookup("[::1]").await, Ok(vec![ip("::1")]));
        assert_eq!(r.lookup("localhost").await, Ok(vec![ip("127.0.0.1")]));
        assert_eq!(primary.calls(), 0);
    }

    /// TESTREVIEW27 (dns.rs:52): the cache holds MAX_NAMES; past it the oldest answer goes, and a
    /// restart keeps the newest MAX_NAMES of the file, not the alphabetically first (which were
    /// the oldest here, so the old load threw the newest answers away).
    #[test]
    fn the_cache_keeps_the_newest_max_names_across_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CACHE_FILE);
        let now = crate::util::now();
        let base = now - 10_000;
        let name = |i: usize| format!("n{i:03}.azlin.test");
        let addr = vec![ip("192.0.2.1")];
        let names: BTreeMap<String, Entry> = (0..MAX_NAMES + 10)
            .map(|i| {
                let e = Entry {
                    addrs: addr.clone(),
                    at: base + i as i64,
                    seeded: false,
                };
                (name(i), e)
            })
            .collect();
        let forgotten: BTreeMap<String, i64> = (0..MAX_NAMES + 10)
            .map(|i| (name(i), base + i as i64))
            .collect();
        save(&path, &names, &forgotten).unwrap();
        let loaded = load(&path, now, SERVE_STALE_SECS.to_i64());
        assert_eq!(loaded.names.len(), MAX_NAMES);
        assert!(
            loaded.names.contains_key(&name(MAX_NAMES + 9)),
            "the newest kept"
        );
        assert!(loaded.names.contains_key(&name(10)));
        assert!(!loaded.names.contains_key(&name(9)), "the oldest go first");
        assert!(!loaded.names.contains_key(&name(0)));
        assert!(loaded.names.values().all(|e| e.seeded));
        assert_eq!(loaded.forgotten.len(), MAX_NAMES);
        assert!(loaded.forgotten.contains_key(&name(MAX_NAMES + 9)));
        assert!(!loaded.forgotten.contains_key(&name(0)));
        // while running, past the bound the oldest answer goes, whatever its name
        let r = NodeResolver::with_options(Vec::new(), None, Options::default());
        for i in 0..MAX_NAMES {
            r.remember(&name(MAX_NAMES - i), &addr, base + i as i64);
        }
        r.remember("aaa.azlin.test", &addr, base + MAX_NAMES as i64);
        let held: Vec<String> = r.inner.state().names.keys().cloned().collect();
        assert_eq!(held.len(), MAX_NAMES);
        assert!(held.contains(&"aaa.azlin.test".to_string()));
        assert!(
            !held.contains(&name(MAX_NAMES)),
            "the oldest answer was kept: {held:?}"
        );
        assert!(held.contains(&name(1)), "the newest of the first ones went");
    }

    fn cached_names(path: &Path) -> Vec<String> {
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        v["names"]
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    }

    #[tokio::test]
    async fn an_nxdomain_drops_the_stale_answer_of_a_name_outside_the_operators_zones() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CACHE_FILE);
        let (p, primary) = tier("primary", Mode::Answer(vec![ip("10.0.0.7")]));
        let (f, _) = tier("plain fallback", Mode::Hang);
        let (r, clock) = resolver(vec![p, f], Some(path.clone()), 1_000);
        r.set_own_zones(strings(&["s3.azlin.io", "azlin-dns-failover.com"]));
        r.lookup("db-org.turso.io").await.unwrap();
        primary.set(Mode::NxDomain);
        clock.at(1_000 + 3_600);
        assert!(
            r.lookup("db-org.turso.io").await.is_err(),
            "RFC 8767: an NXDOMAIN is an answer, the stale one is not served over it"
        );
        assert_eq!(
            r.status().names,
            0,
            "the stale answer is gone from the cache"
        );
        assert!(
            !cached_names(&path).contains(&"db-org.turso.io".to_string()),
            "and from dns-cache.json"
        );
        assert!(r.stale_names().is_empty());
    }

    #[tokio::test]
    async fn an_nxdomain_for_a_node_or_block_name_keeps_serving_its_stale_answer_and_lists_it() {
        let (p, primary) = tier("primary", Mode::Answer(vec![ip("203.0.113.12")]));
        let (r, clock) = resolver(vec![p], None, 1_000);
        r.set_own_zones(strings(&["S3.Azlin.io.", "azlin-dns-failover.com"]));
        assert!(r.is_own("n3.s3.azlin.io") && r.is_own("b1.s3.azlin.io"));
        assert!(r.is_own("n3.azlin-dns-failover.com"));
        assert!(!r.is_own("db-org.turso.io") && !r.is_own("evils3.azlin.io"));
        r.lookup("n3.s3.azlin.io").await.unwrap();
        primary.set(Mode::NxDomain);
        clock.at(1_000 + 3_600);
        assert_eq!(
            r.lookup("n3.s3.azlin.io").await,
            Ok(vec![ip("203.0.113.12")]),
            "an NXDOMAIN in the operator's zone is a broken zone: the node keeps its peer"
        );
        let stale = r.stale_names();
        assert_eq!(stale.len(), 1);
        let s = &stale[0];
        assert_eq!(s.name, "n3.s3.azlin.io");
        assert_eq!(
            (s.nxdomain, s.own, s.answered_at, s.stale_since),
            (true, true, UnixSecs::new(1_000), 4_600)
        );
        assert_eq!(
            r.status().stale_names.first().map(|n| n.name.as_str()),
            Some("n3.s3.azlin.io")
        );
    }

    #[tokio::test]
    async fn an_outage_serves_any_name_stale_and_a_fresh_answer_takes_it_off_the_list() {
        let (p, primary) = tier("primary", Mode::Answer(vec![ip("10.0.0.7")]));
        let (r, clock) = resolver(vec![p], None, 1_000);
        r.lookup("db-org.turso.io").await.unwrap();
        primary.set(Mode::Fail);
        clock.at(2_000);
        assert_eq!(r.lookup("db-org.turso.io").await, Ok(vec![ip("10.0.0.7")]));
        let stale = r.stale_names();
        assert_eq!(stale.len(), 1);
        assert!(!stale[0].nxdomain && !stale[0].own);
        assert!(stale[0].error.contains("SERVFAIL"), "{:?}", stale[0]);
        primary.set(Mode::Answer(vec![ip("10.0.0.8")]));
        clock.at(2_000 + STALE_RETRY_SECS.to_i64());
        assert_eq!(r.lookup("db-org.turso.io").await, Ok(vec![ip("10.0.0.8")]));
        assert!(r.stale_names().is_empty(), "answered again: not stale");
    }

    #[tokio::test]
    async fn the_fallback_counts_from_its_first_answer_until_the_primary_answers_again() {
        let (p, primary) = tier("primary", Mode::Fail);
        let (f, _) = tier("encrypted fallback", Mode::Answer(vec![ip("10.0.0.7")]));
        let (r, clock) = resolver(vec![p, f], None, 1_000);
        assert_eq!(r.fallback_since(), None);
        r.lookup("a.example").await.unwrap();
        assert_eq!(r.fallback_since(), Some(1_000));
        clock.at(2_000);
        r.lookup("b.example").await.unwrap();
        assert_eq!(r.fallback_since(), Some(1_000), "still only the fallback");
        primary.set(Mode::Answer(vec![ip("10.0.0.8")]));
        clock.at(3_000);
        r.lookup("c.example").await.unwrap();
        assert_eq!(r.fallback_since(), None, "the primary answers again");
    }

    #[tokio::test]
    async fn the_oldest_stale_name_says_since_when_the_node_serves_stale_answers() {
        let (p, primary) = tier("primary", Mode::Answer(vec![ip("10.0.0.7")]));
        let (r, clock) = resolver(vec![p], None, 1_000);
        r.lookup("a.example").await.unwrap();
        r.lookup("b.example").await.unwrap();
        assert_eq!(r.oldest_stale_since(), None);
        primary.set(Mode::Fail);
        clock.at(2_000);
        r.lookup("a.example").await.unwrap();
        clock.at(2_500);
        r.lookup("b.example").await.unwrap();
        assert_eq!(r.oldest_stale_since(), Some(2_000));
    }

    #[tokio::test]
    async fn the_operator_forgets_a_name_from_the_cache_and_dns_cache_json() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CACHE_FILE);
        let (p, primary) = tier("primary", Mode::Answer(vec![ip("203.0.113.12")]));
        let (r, clock) = resolver(vec![p], Some(path.clone()), 1_000);
        r.set_own_zones(strings(&["s3.azlin.io"]));
        r.lookup("n3.s3.azlin.io").await.unwrap();
        r.lookup("n4.s3.azlin.io").await.unwrap();
        primary.set(Mode::NxDomain);
        clock.at(1_000 + 3_600);
        r.lookup("n3.s3.azlin.io").await.unwrap();
        assert!(r.forget("N3.S3.azlin.io."), "the name was cached");
        assert!(!r.forget("n3.s3.azlin.io"), "a second time: nothing left");
        assert!(r.stale_names().is_empty());
        assert_eq!(
            cached_names(&path),
            vec!["n4.s3.azlin.io".to_string()],
            "the file at once"
        );
        clock.at(1_000 + 3_600 + STALE_RETRY_SECS.to_i64());
        assert!(
            r.lookup("n3.s3.azlin.io").await.is_err(),
            "the tiers decide again"
        );
    }

    #[tokio::test]
    async fn a_forget_request_is_applied_once_even_across_a_restart_and_a_newer_one_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CACHE_FILE);
        let (p, _) = tier("primary", Mode::Answer(vec![ip("203.0.113.12")]));
        let (r, clock) = resolver(vec![p], Some(path.clone()), 1_000);
        r.lookup("n3.s3.azlin.io").await.unwrap();
        assert_eq!(
            r.forget_request("n3.s3.azlin.io", 900),
            Some(true),
            "applied, it was cached"
        );
        assert_eq!(
            r.forget_request("n3.s3.azlin.io", 900),
            None,
            "the next poll sees it again"
        );
        clock.at(1_000 + MIN_TTL_SECS.to_i64());
        r.lookup("n3.s3.azlin.io").await.unwrap();
        drop(r);
        // the node restarts: the request is still in node_config, the answer is cached again
        let (p, primary) = tier("primary", Mode::Fail);
        let (r, _) = resolver(vec![p], Some(path.clone()), 2_000);
        assert_eq!(
            r.forget_request("n3.s3.azlin.io", 900),
            None,
            "applied before the restart"
        );
        assert_eq!(
            r.lookup("n3.s3.azlin.io").await,
            Ok(vec![ip("203.0.113.12")]),
            "the answer cached after the request stays"
        );
        assert_eq!(primary.calls(), 1);
        assert_eq!(
            r.forget_request("n3.s3.azlin.io", 1_900),
            Some(true),
            "a newer request applies"
        );
    }

    #[test]
    fn a_name_without_addresses_in_either_family_is_nxdomain_when_one_family_says_so() {
        let v4 = || Ok(vec![Ipv4Addr::new(10, 0, 0, 7)]);
        let none4 = || Ok::<Vec<Ipv4Addr>, TierError>(Vec::new());
        let none6 = || Ok::<Vec<std::net::Ipv6Addr>, TierError>(Vec::new());
        let nx6 = || Err::<Vec<std::net::Ipv6Addr>, TierError>(TierError::NxDomain);
        assert_eq!(combine_families(v4(), nx6()), Ok(vec![ip("10.0.0.7")]));
        assert_eq!(
            combine_families(Err(TierError::NxDomain), nx6()),
            Err(TierError::NxDomain)
        );
        assert_eq!(combine_families(none4(), nx6()), Err(TierError::NxDomain));
        assert_eq!(
            combine_families(Err(TierError::Failed("timeout".into())), nx6()),
            Err(TierError::NxDomain),
            "one family's NXDOMAIN says the name does not exist"
        );
        assert_eq!(
            combine_families(Err(TierError::Failed("timeout".into())), none6()),
            Err(TierError::Failed("timeout".into()))
        );
        assert!(matches!(
            combine_families(none4(), none6()),
            Err(TierError::Failed(_))
        ));
    }

    #[test]
    fn a_nameserver_is_named_by_address_with_an_optional_scheme_port_and_tls_name() {
        assert_eq!(
            parse_server("185.12.64.1"),
            Ok(Server {
                proto: Proto::Udp,
                addr: "185.12.64.1:53".parse().unwrap(),
                tls_name: None
            })
        );
        assert_eq!(
            parse_server("127.0.0.1:5353").unwrap().addr,
            "127.0.0.1:5353".parse().unwrap()
        );
        assert_eq!(
            parse_server("tls://9.9.9.9#dns.quad9.net"),
            Ok(Server {
                proto: Proto::Tls,
                addr: "9.9.9.9:853".parse().unwrap(),
                tls_name: Some("dns.quad9.net".into())
            })
        );
        assert_eq!(
            parse_server("https://1.1.1.1#cloudflare-dns.com")
                .unwrap()
                .addr
                .port(),
            443
        );
        assert_eq!(
            parse_server("2620:fe::fe").unwrap().addr,
            "[2620:fe::fe]:53".parse().unwrap()
        );
        assert!(
            parse_server("dns.quad9.net").is_err(),
            "a resolver named by a name would need a resolver"
        );
        assert!(parse_server("quic://9.9.9.9").is_err());
    }

    #[test]
    fn the_default_fallback_is_quad9_and_cloudflare_encrypted_first_and_plain_udp_last() {
        let (enc, plain) = fallback_servers(&[]).unwrap();
        assert!(enc
            .iter()
            .all(|s| s.proto.encrypted() && s.tls_name.is_some()));
        assert!(enc.iter().any(|s| s.proto == Proto::Tls));
        assert!(enc.iter().any(|s| s.proto == Proto::Https));
        assert!(plain.iter().all(|s| s.proto == Proto::Udp));
        for list in [&enc, &plain] {
            let ips: Vec<String> = list.iter().map(|s| s.addr.ip().to_string()).collect();
            assert!(
                ips.contains(&"9.9.9.9".to_string()) && ips.contains(&"1.1.1.1".to_string()),
                "{ips:?}"
            );
        }
        assert_eq!(enc[0].addr.ip().to_string(), "9.9.9.9");
        assert_eq!(default_fallback(), (enc, plain));
    }

    #[test]
    fn a_configured_fallback_replaces_the_default_and_off_turns_it_off() {
        let (enc, plain) = fallback_servers(&strings(&[
            "udp://127.0.0.1:5353",
            "tls://9.9.9.9#dns.quad9.net",
        ]))
        .unwrap();
        assert_eq!((enc.len(), plain.len()), (1, 1));
        assert_eq!(plain[0].addr, "127.0.0.1:5353".parse().unwrap());
        let (enc, plain) = fallback_servers(&strings(&["off"])).unwrap();
        assert!(enc.is_empty() && plain.is_empty());
        assert!(fallback_servers(&strings(&["nonsense"])).is_err());
    }

    /// The default fallback's far ends are known, so its TLS trusts their CAs only; servers the
    /// operator names (a fallback or the primary tier) are unknown and keep the public set.
    #[test]
    fn the_encrypted_fallback_pins_its_providers_roots_only_when_it_is_the_default() {
        use crate::util::trust::TrustPolicy;
        assert_eq!(fallback_policy(&[]), TrustPolicy::public_dns().unwrap());
        assert_eq!(
            fallback_policy(&strings(&["tls://9.9.9.9#dns.quad9.net"])),
            TrustPolicy::WebPki
        );
        // a broken entry falls back to the default servers, and with them to their roots
        assert_eq!(
            fallback_policy(&strings(&["nonsense"])),
            TrustPolicy::public_dns().unwrap()
        );
    }
}
