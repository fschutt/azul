//! Watches s3d's `/health` endpoint. One background thread asks every 5 s. Its answers move the
//! boot status between "s3d started" and "serving", and the upgrade code uses [`healthy_for`] to
//! decide when a new release has run well long enough to keep. The liveness probe, which restarts a
//! hung s3d, sends its requests through [`http_status`] too. The admin port speaks TLS only, with
//! the node's identity key as its certificate: the request goes through that TLS, pinned to the
//! key of this node's seed (REVIEW28 B7-1: the plain-HTTP request init sent before got a TLS alert,
//! and a healthy s3d was killed every 2 to 3 minutes).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::status;

/// /health failures in a row before a serving node counts as not serving any more. One slow answer
/// should not flip the status.
const FAILS_TO_DROP: u32 = 3;

/// When /health started answering 200 without a failure since. None while s3d is not healthy.
static HEALTHY_SINCE: Mutex<Option<Instant>> = Mutex::new(None);

/// Where and as whom init asks: s3d's admin port, whose TLS certificate carries the node's own
/// identity key.
#[derive(Debug, Clone, Copy)]
pub struct Probe {
    pub addr: std::net::SocketAddr,
    pub node_key: [u8; 32],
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
            node_key: n.seed.identity().verifying_key().to_bytes(),
        }
    }
}

/// Sends one `GET /health` to s3d's admin port over its TLS and returns the HTTP status. None when
/// there is no HTTP answer (3 s to connect, 5 s per read or write). The liveness probe counts any
/// answer as alive; the health poller needs a 200.
pub fn http_status(p: Probe) -> Option<u16> {
    crate::s3d::cluster::tls::probe_admin_status(p.addr, p.node_key)
}

pub fn health_ok(p: Probe) -> bool {
    http_status(p) == Some(200)
}

/// How long s3d has answered 200 without a break. None when it is not healthy now.
pub fn healthy_for() -> Option<Duration> {
    HEALTHY_SINCE
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .map(|t| t.elapsed())
}

/// Starts the poller thread: it checks `/health` every 5 s and moves the boot status to serving and
/// back.
pub fn start(probe: Probe) {
    let spawned = std::thread::Builder::new()
        .name("health".into())
        .spawn(move || {
            let mut fails = 0u32;
            loop {
                std::thread::sleep(Duration::from_secs(5));
                let ok = health_ok(probe);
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

    /// The probe dials the node's admin port on loopback unless node.toml binds a specific
    /// address (a node bound to one address does not listen on loopback), and pins the key of the
    /// node's own seed, the certificate s3d's admin port serves.
    #[test]
    fn the_probe_dials_loopback_unless_an_address_is_named_and_pins_the_seed_s_key() {
        let key = node("").seed.identity().verifying_key().to_bytes();
        let p = Probe::of(&node(""));
        assert_eq!(p.addr, "127.0.0.1:9100".parse().unwrap());
        assert_eq!(p.node_key, key);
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

    /// REVIEW28 B7-1: init's probe against the real admin server (TLS only, the node's key as its
    /// certificate): a node that is still starting answers 503, which is alive and not serving.
    #[test]
    fn http_status_reaches_the_real_admin_tls_server() {
        use crate::s3d::cluster::tls::{admin_server_config, node_identity, AdminClients};
        crate::util::install_crypto_provider();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let id = node("").seed.identity();
        let (cert, key) = node_identity(&id, "n1").unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(
            admin_server_config(cert, key, AdminClients::Anyone).unwrap(),
        );
        // the handle stays alive for the whole test: dropped, it stops the server
        let (addr, _waiting) = rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let waiting = crate::s3d::status::serve_waiting(listener, acceptor, 1);
            (addr, waiting)
        });
        let probe = Probe {
            addr,
            node_key: id.verifying_key().to_bytes(),
        };
        assert_eq!(http_status(probe), Some(503));
        assert!(!health_ok(probe));
    }
}
