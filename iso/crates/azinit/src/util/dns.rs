//! The node's own DNS resolver (PLAN §4.8 "DNS").
//!
//! s3d resolves every name it dials through this, not through musl's `getaddrinfo`: Turso, the token
//! server, the release mirror and iroh's relays. `getaddrinfo` asks only `/etc/resolv.conf`'s servers
//! and keeps nothing: when Hetzner's recursive resolvers fail, every Turso poll fails, and after 24 h
//! the block refuses writes. This resolver asks, in order:
//!
//! 1. the primary tier: node.toml `dns` (else the system's `/etc/resolv.conf`), plain DNS;
//! 2. the encrypted fallback: Quad9 and Cloudflare over DNS-over-TLS and DNS-over-HTTPS;
//! 3. the plain fallback: Quad9 and Cloudflare over UDP, the last resort.
//!
//! node.toml `dns_fallback` replaces tiers 2 and 3 (`["off"]`: none).
//!
//! A good answer is kept at least [`MIN_TTL_SECS`] (nothing is asked again before that) and served
//! stale for up to [`SERVE_STALE_SECS`] when every tier fails (RFC 8767). The last good answers are
//! written to `<first data disk>/dns-cache.json` ([`CACHE_FILE`]) and read back at boot, so a node
//! that restarts during an outage still finds Turso.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

/// The file on the first data disk that keeps the last good answers across restarts.
pub const CACHE_FILE: &str = "dns-cache.json";
/// A good answer is used this long without asking again, whatever TTL it came with.
pub const MIN_TTL_SECS: i64 = 300;
/// How long a last good answer is served when every resolver fails.
pub const SERVE_STALE_SECS: i64 = 7 * 86_400;
/// After every tier failed for a name, its stale answer is served without asking for this long.
pub const STALE_RETRY_SECS: i64 = 30;

/// What a tier answers.
pub type Answer<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// One tier of nameservers: the real ones are `n0-dns-resolver` resolvers, the tests' are fakes.
pub trait Upstream: Send + Sync {
    /// `primary`, `encrypted fallback`, `plain fallback`: in the log and in `/admin/status`.
    fn label(&self) -> &str;
    /// The addresses of `host` (IPv4 first).
    fn lookup_ip<'a>(&'a self, host: &'a str) -> Answer<'a, Vec<IpAddr>>;
    /// The TXT records of `host` (iroh's address lookup), each a list of character strings.
    fn lookup_txt<'a>(&'a self, host: &'a str) -> Answer<'a, Vec<Vec<Box<[u8]>>>> {
        let _ = host;
        Box::pin(async { Err("this tier answers no TXT lookups".to_string()) })
    }
}

/// A last good answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub addrs: Vec<IpAddr>,
    /// When a tier last gave this answer (unix seconds).
    pub at: i64,
    /// Read from [`CACHE_FILE`] at boot and not answered since: asked for before it is used.
    #[serde(skip)]
    pub seeded: bool,
}

/// [`NodeResolver::with_options`]'s knobs; the defaults are the production values.
#[derive(Clone)]
pub struct Options {
    pub min_ttl_secs: i64,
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
            min_ttl_secs: MIN_TTL_SECS,
            serve_stale_secs: SERVE_STALE_SECS,
            tier_timeout: Duration::from_secs(5),
            clock,
        }
    }
}

/// How a nameserver is reached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proto {
    Udp,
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
    pub proto: Proto,
    pub addr: SocketAddr,
    /// The name the TLS certificate is checked against (DoT, DoH); none: the address.
    pub tls_name: Option<String>,
}

/// A node.toml `dns` / `dns_fallback` entry: `9.9.9.9`, `127.0.0.1:5353`, `udp://`, `tcp://`,
/// `tls://9.9.9.9#dns.quad9.net`, `https://1.1.1.1#cloudflare-dns.com`.
pub fn parse_server(s: &str) -> Result<Server, String> {
    let _ = s;
    Err("not built yet".into())
}

/// node.toml `dns_fallback` as the encrypted and the plain fallback tier: none named = Quad9 and
/// Cloudflare ([`default_fallback`]), `["off"]` = none.
pub fn fallback_servers(configured: &[String]) -> Result<(Vec<Server>, Vec<Server>), String> {
    let _ = configured;
    Err("not built yet".into())
}

/// Quad9 and Cloudflare: DoT and DoH first, plain UDP last.
pub fn default_fallback() -> (Vec<Server>, Vec<Server>) {
    (Vec::new(), Vec::new())
}

#[derive(Default)]
struct State {
    names: BTreeMap<String, Entry>,
    failed_at: BTreeMap<String, i64>,
}

struct Inner {
    tiers: Vec<Box<dyn Upstream>>,
    answered_by: Vec<AtomicU64>,
    state: Mutex<State>,
    path: Option<PathBuf>,
    opts: Options,
    lookups: AtomicU64,
    cached: AtomicU64,
    stale: AtomicU64,
    failed: AtomicU64,
    last_error: Mutex<Option<String>>,
}

/// The node's resolver; clones share one cache.
#[derive(Clone)]
pub struct NodeResolver {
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

impl NodeResolver {
    /// A resolver over `tiers` (asked in order), its last good answers kept in `path`.
    pub fn with_options(
        tiers: Vec<Box<dyn Upstream>>,
        path: Option<PathBuf>,
        opts: Options,
    ) -> NodeResolver {
        let answered_by = tiers.iter().map(|_| AtomicU64::new(0)).collect();
        NodeResolver {
            inner: Arc::new(Inner {
                tiers,
                answered_by,
                state: Mutex::new(State::default()),
                path,
                opts,
                lookups: AtomicU64::new(0),
                cached: AtomicU64::new(0),
                stale: AtomicU64::new(0),
                failed: AtomicU64::new(0),
                last_error: Mutex::new(None),
            }),
        }
    }

    /// The addresses of `host`: from the cache inside the minimum TTL, else the first tier that
    /// answers, else the last good answer up to [`SERVE_STALE_SECS`] old.
    pub async fn lookup(&self, host: &str) -> Result<Vec<IpAddr>, String> {
        let _ = host;
        Err("not built yet".into())
    }

    /// `/admin/status.dns`.
    pub fn status(&self) -> serde_json::Value {
        let i = &self.inner;
        let mut by = serde_json::Map::new();
        for (t, n) in i.tiers.iter().zip(&i.answered_by) {
            by.insert(t.label().to_string(), json!(n.load(Ordering::Relaxed)));
        }
        json!({
            "tiers": i.tiers.iter().map(|t| t.label()).collect::<Vec<_>>(),
            "lookups": i.lookups.load(Ordering::Relaxed),
            "cached": i.cached.load(Ordering::Relaxed),
            "stale": i.stale.load(Ordering::Relaxed),
            "failed": i.failed.load(Ordering::Relaxed),
            "answered_by": by,
            "names": i.state.lock().unwrap_or_else(|p| p.into_inner()).names.len(),
            "last_error": i.last_error.lock().unwrap_or_else(|p| p.into_inner()).clone(),
        })
    }
}

#[allow(dead_code)]
fn localhost() -> IpAddr {
    IpAddr::V4(Ipv4Addr::LOCALHOST)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicI64, AtomicUsize};

    /// What a fake tier does.
    #[derive(Clone)]
    enum Mode {
        Answer(Vec<IpAddr>),
        Fail,
        /// A black hole: never answers.
        Hang,
    }

    struct Fake {
        label: &'static str,
        mode: Arc<Mutex<Mode>>,
        calls: Arc<AtomicUsize>,
    }

    impl Upstream for Fake {
        fn label(&self) -> &str {
            self.label
        }
        fn lookup_ip<'a>(&'a self, _host: &'a str) -> Answer<'a, Vec<IpAddr>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let mode = self.mode.lock().unwrap().clone();
            Box::pin(async move {
                match mode {
                    Mode::Answer(a) => Ok(a),
                    Mode::Fail => Err("SERVFAIL".to_string()),
                    Mode::Hang => std::future::pending::<Result<Vec<IpAddr>, String>>().await,
                }
            })
        }
    }

    /// The test's handle on a fake tier.
    struct Tier {
        mode: Arc<Mutex<Mode>>,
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
        assert_eq!(r.status()["answered_by"]["encrypted fallback"], 1);
    }

    #[tokio::test]
    async fn a_primary_that_never_answers_times_out_and_the_next_tier_answers() {
        let (p, _) = tier("primary", Mode::Hang);
        let (e, _) = tier("encrypted fallback", Mode::Fail);
        let (u, plain) = tier("plain fallback", Mode::Answer(vec![ip("10.0.0.7")]));
        let (r, _) = resolver(vec![p, e, u], None, 1_000);
        assert_eq!(r.lookup("turso.example").await, Ok(vec![ip("10.0.0.7")]));
        assert_eq!(plain.calls(), 1);
        assert_eq!(r.status()["answered_by"]["plain fallback"], 1);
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
        clock.at(1_000 + MIN_TTL_SECS - 1);
        r.lookup("turso.example").await.unwrap();
        assert_eq!(
            primary.calls(),
            1,
            "inside the minimum TTL the cache answers"
        );
        assert_eq!(r.status()["cached"], 1);
        clock.at(1_000 + MIN_TTL_SECS);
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
        assert_eq!(r.status()["stale"], 1);
        clock.at(1_000 + SERVE_STALE_SECS);
        assert_eq!(
            r.lookup("turso.example").await,
            Ok(vec![ip("10.0.0.7")]),
            "still inside the seven days"
        );
        clock.at(1_000 + SERVE_STALE_SECS + 1);
        assert!(
            r.lookup("turso.example").await.is_err(),
            "past seven days the stale answer is gone"
        );
        assert_eq!(r.status()["failed"], 1);
    }

    #[tokio::test]
    async fn a_name_never_answered_fails_when_every_resolver_is_down() {
        let (p, _) = tier("primary", Mode::Fail);
        let (r, _) = resolver(vec![p], None, 1_000);
        let e = r.lookup("turso.example").await.unwrap_err();
        assert!(e.contains("turso.example") && e.contains("primary"), "{e}");
        assert!(r.status()["last_error"]
            .as_str()
            .unwrap()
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
        clock.at(1_400 + STALE_RETRY_SECS);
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
        assert_eq!(r.status()["stale"], 1);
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
        let (r, _) = resolver(vec![p], Some(path), 1_000 + SERVE_STALE_SECS + 1);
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
}
