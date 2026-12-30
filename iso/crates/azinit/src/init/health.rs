//! Watches s3d's `/health` endpoint. ONE background thread asks every [`PROBE_EVERY`] and keeps
//! what it saw: the newest [`Observation`] and when s3d last answered ([`observed`]). Its answers
//! move the boot status between "s3d started" and "serving", and the upgrade code uses
//! [`healthy_for`] to decide when a new release has run well long enough to keep. The liveness
//! judge, which restarts a hung s3d (`liveness.rs`), reads the same observations on its own
//! cycle: before (REVIEW28 X-AR4-1) it asked the port itself, every 30 s, through the same
//! function, so "serving" and "hung" were two answers to one question that could disagree for 25 s
//! and nothing owned the answer. The admin port speaks TLS only, with the node's identity key as
//! its certificate: the request goes through that TLS, pinned to the key of this node's seed
//! (REVIEW28 B7-1: the plain-HTTP request init sent before got a TLS alert, and a healthy s3d was
//! killed every 2 to 3 minutes). The probe runs inside [`guard_sync`](crate::util::panics::guard_sync):
//! rustls runs on a thread of PID 1, and a panic there must not reach init's global hook.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use azlin_proto::units::Secs;

use super::status;

/// How often the probe asks the port.
pub const PROBE_EVERY: Duration = Duration::from_secs(5);

/// /health failures in a row before a serving node counts as not serving any more. One slow answer
/// should not flip the status.
const FAILS_TO_DROP: u32 = 3;

/// When /health started answering 200 without a failure since. None while s3d is not healthy.
static HEALTHY_SINCE: Mutex<Option<Instant>> = Mutex::new(None);

/// The door for `azlin/1`, a program beside the store ([`super::children`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Door {
    /// node.toml has no `[native]`.
    NotAskedFor,
    Down,
    ServesSince(Instant),
}

/// How the door was when the main loop looked last.
static DOOR: Mutex<Door> = Mutex::new(Door::NotAskedFor);

pub fn set_door(now: Door) {
    *DOOR.lock().unwrap_or_else(|p| p.into_inner()) = now;
}

/// What one probe saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observation {
    /// The HTTP status of the answer; none when the port gave no HTTP answer (3 s to connect, 5 s
    /// per read or write).
    pub status: Option<u16>,
    /// When the probe finished, on init's monotonic clock ([`super::liveness::mono`]).
    pub at: Secs,
}

/// What the probe thread has seen so far.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Observed {
    /// The newest observation; none before the first probe ended.
    pub latest: Option<Observation>,
    /// When a probe last got an HTTP answer (any status: a 503 "not ready" is alive).
    pub last_answer: Option<Secs>,
}

impl Observed {
    /// Takes `o` in: the newest, and the last answer when it was one.
    pub fn take(&mut self, o: Observation) {
        self.latest = Some(o);
        if o.status.is_some() {
            self.last_answer = Some(o.at);
        }
    }
}

/// The probe thread's record, read by the liveness judge.
static OBSERVED: Mutex<Observed> = Mutex::new(Observed {
    latest: None,
    last_answer: None,
});

/// What the probe saw so far.
pub fn observed() -> Observed {
    *OBSERVED.lock().unwrap_or_else(|p| p.into_inner())
}

/// Where and as whom init asks: s3d's admin port, whose TLS certificate carries the node's own
/// identity key.
#[derive(Debug, Clone, Copy)]
pub struct Probe {
    pub addr: std::net::SocketAddr,
    /// The node's identity PUBLIC key (the verifying half of its seed): the key the admin
    /// certificate must carry. It is no secret, so it is no `Secret`.
    pub public_key: [u8; 32],
}

impl Probe {
    /// The probe of `n`: its admin port (on `bind` when node.toml names an address, else
    /// 127.0.0.1: a node bound to one address does not listen on loopback) and the key of its seed.
    pub fn of(n: &azlin_proto::node_toml::NodeToml) -> Probe {
        let ip = n
            .bind
            .as_deref()
            .and_then(|b| b.parse::<std::net::IpAddr>().ok())
            .filter(|ip| !ip.is_unspecified())
            .unwrap_or(std::net::Ipv4Addr::LOCALHOST.into());
        Probe {
            addr: (ip, n.ports.admin).into(),
            public_key: n.seed.identity().verifying_key().to_bytes(),
        }
    }
}

/// Sends one `GET /health` to s3d's admin port over its TLS and returns the HTTP status. None when
/// there is no HTTP answer (3 s to connect, 5 s per read or write). The liveness probe counts any
/// answer as alive; the health poller needs a 200.
pub fn http_status(p: Probe) -> Option<u16> {
    crate::s3d::cluster::tls::probe_admin_status(p.addr, p.public_key)
}

pub fn health_ok(p: Probe) -> bool {
    http_status(p) == Some(200)
}

/// How long s3d has answered 200 without a break, and its door has run without one. None when one of them does not now.
///
/// Example: a new release whose door ends at each start is not kept, although its store answers.
pub fn healthy_for() -> Option<Duration> {
    let store = *HEALTHY_SINCE.lock().unwrap_or_else(|p| p.into_inner());
    let door = *DOOR.lock().unwrap_or_else(|p| p.into_inner());
    healthy_since(store?, door).map(|t| t.elapsed())
}

/// The later of the two moments.
fn healthy_since(store: Instant, door: Door) -> Option<Instant> {
    match door {
        Door::NotAskedFor => Some(store),
        Door::Down => None,
        Door::ServesSince(door) => Some(store.max(door)),
    }
}

/// One probe of the port, as the one probe loop makes it: the observation to keep, none when the
/// probe itself panicked (init's own fault, said; it is nothing s3d did, so it is no observation).
pub fn probe_once(probe: Probe, now: Secs) -> Option<Observation> {
    match crate::util::panics::guard_sync(|| http_status(probe)) {
        Ok(status) => Some(Observation { status, at: now }),
        Err(crate::util::panics::Panicked(why)) => {
            crate::initwarn!("health: the probe of s3d's admin port panicked: {why}");
            None
        }
    }
}

/// Starts the probe thread: it asks the port every [`PROBE_EVERY`], keeps what it saw
/// ([`observed`]) and moves the boot status to serving and back.
pub fn start(probe: Probe) {
    let spawned = std::thread::Builder::new()
        .name("health".into())
        .spawn(move || {
            let mut fails = 0u32;
            loop {
                std::thread::sleep(PROBE_EVERY);
                let Some(seen) = probe_once(probe, Secs::new(super::liveness::mono())) else {
                    continue;
                };
                OBSERVED
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .take(seen);
                let ok = seen.status == Some(200);
                let mut since = HEALTHY_SINCE.lock().unwrap_or_else(|p| p.into_inner());
                if ok {
                    fails = 0;
                    if since.is_none() {
                        *since = Some(Instant::now());
                    }
                    drop(since);
                    if status::phase() == status::S3D_STARTED {
                        status::set_phase(status::SERVING);
                        crate::initlog!("s3d is serving (/health 200)");
                    }
                } else {
                    *since = None;
                    drop(since);
                    fails = fails.saturating_add(1);
                    if fails == FAILS_TO_DROP && status::phase() == status::SERVING {
                        status::set_phase(status::S3D_STARTED);
                        crate::initwarn!("s3d stopped answering /health ({fails} checks in a row)");
                    }
                }
            }
        });
    if let Err(e) = spawned {
        crate::initwarn!("health: no poller thread ({e}): the status never says serving");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use azlin_proto::node_toml::NodeToml;

    /// The seed of bytes 1..=32.
    const SEED: &str = "AQIDBAUGBwgJCgsMDQ4PEBESExQVFhcYGRobHB0eHyA=";

    fn node(extra: &str) -> NodeToml {
        NodeToml::parse(&format!(
            "node_id = 9\nseed = \"base64:{SEED}\"\ncontrol_token = \"t\"\n{extra}"
        ))
        .unwrap()
    }

    /// RED when a release is kept whose door does not run: the clients of `azlin/1` reach no server with it.
    #[test]
    fn a_server_without_its_door_is_not_healthy() {
        let store = Instant::now();
        let door = store + Duration::from_secs(5);
        assert_eq!(healthy_since(store, Door::NotAskedFor), Some(store));
        assert_eq!(healthy_since(store, Door::Down), None);
        assert_eq!(healthy_since(store, Door::ServesSince(door)), Some(door));
        assert_eq!(healthy_since(door, Door::ServesSince(store)), Some(door));
    }

    /// The probe dials the node's admin port on loopback unless node.toml binds a specific
    /// address (a node bound to one address does not listen on loopback), and pins the key of the
    /// node's own seed, the certificate s3d's admin port serves.
    #[test]
    fn the_probe_dials_loopback_unless_an_address_is_named_and_pins_the_seed_s_key() {
        let key = node("").seed.identity().verifying_key().to_bytes();
        let p = Probe::of(&node(""));
        assert_eq!(p.addr, "127.0.0.1:9100".parse().unwrap());
        assert_eq!(p.public_key, key);
        assert_eq!(
            Probe::of(&node("bind = \"10.0.0.5\"\n")).addr,
            "10.0.0.5:9100".parse().unwrap()
        );
        for unusable in ["0.0.0.0", "::", "not an address"] {
            assert_eq!(
                Probe::of(&node(&format!("bind = \"{unusable}\"\n"))).addr,
                "127.0.0.1:9100".parse().unwrap(),
                "bind = {unusable}"
            );
        }
    }

    /// The real admin server (TLS only, the node's key as its certificate) in its waiting state,
    /// and the probe that dials it. The runtime and the handle stay alive as long as the caller
    /// holds them: dropped, the handle stops the server.
    fn waiting_server() -> (tokio::runtime::Runtime, crate::s3d::status::Waiting, Probe) {
        use crate::s3d::cluster::tls::{admin_server_config, node_identity, AdminClients};
        crate::util::install_crypto_provider();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let id = node("").seed.identity();
        let (cert, key) = node_identity(&id, "n1").unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(
            admin_server_config(cert, key, AdminClients::Anyone).unwrap(),
        );
        let (addr, waiting) = rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let waiting = crate::s3d::status::serve_waiting(listener, acceptor, 1);
            (addr, waiting)
        });
        let probe = Probe {
            addr,
            public_key: id.verifying_key().to_bytes(),
        };
        (rt, waiting, probe)
    }

    /// REVIEW28 B7-1: init's probe against the real admin server (TLS only, the node's key as its
    /// certificate): a node that is still starting answers 503, which is alive and not serving.
    #[test]
    fn http_status_reaches_the_real_admin_tls_server() {
        let (_rt, _waiting, probe) = waiting_server();
        assert_eq!(http_status(probe), Some(503));
        assert!(!health_ok(probe));
    }

    /// REVIEW28 X-AR4-1: ONE probe makes the observation that both readers use. Against the real
    /// admin server a probe records the 503 as an answer (the judge's "alive", the status's "not
    /// serving yet"); against a port nobody listens on it records no status, and the last answer
    /// stays the one before. Mutation check by hand: have `probe_once` return the status of a
    /// second probe and the two readers can disagree again.
    #[test]
    fn x_ar4_1_one_probe_makes_the_observation_both_readers_use() {
        let (_rt, _waiting, probe) = waiting_server();
        let mut seen = Observed::default();
        let first = probe_once(probe, Secs::new(10)).expect("the probe ran");
        assert_eq!(first.status, Some(503));
        seen.take(first);
        assert_eq!(seen.last_answer, Some(Secs::new(10)));
        // nothing listens on a port below the ephemeral range - never on one a listener just let go
        // of: a program another test starts meanwhile inherits that socket and the port keeps
        // listening in it (X-C5B-1, X-EDGE-C-5)
        let nobody = Probe {
            addr: std::net::SocketAddr::from(([127, 0, 0, 1], 1)),
            ..probe
        };
        let second = probe_once(nobody, Secs::new(40)).expect("the probe ran");
        assert_eq!(second.status, None, "no HTTP answer from a closed port");
        seen.take(second);
        assert_eq!(seen.latest, Some(second));
        assert_eq!(
            seen.last_answer,
            Some(Secs::new(10)),
            "an unanswered probe is not an answer"
        );
    }
}
