//! `azctl dev-lb`: the local load balancer (§10), a small TCP proxy that polls `/health` every 2 s and
//! round-robins over healthy nodes, mimicking the Cloudflare load balancer. An admin endpoint has the
//! test switches of §16.4 (send traffic to a draining node, take a backend out) and takes a new pool
//! (`PUT /backends`), as Cloudflare's pool changes when a node is replaced.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Request, Response, StatusCode};
use tokio::net::{TcpListener, TcpStream};

/// The most backends a pool takes (a dev environment has a few blocks of up to 6 nodes).
const MAX_BACKENDS: usize = 64;

/// The largest admin request body (a pool as a JSON list).
const ADMIN_BODY_MAX: usize = 16 * 1024;

struct State {
    /// The pool, `host:port` of each node's S3 port, in the order of `azctl dev`'s node list (the
    /// test switches and `/status` name backends by position).
    backends: RwLock<Vec<String>>,
    /// Positions in `backends` whose last `/health` answered 2xx.
    healthy: RwLock<HashSet<usize>>,
    /// Test switches: backends forced out, and "ignore health" (send to every backend).
    forced_down: RwLock<HashSet<usize>>,
    ignore_health: std::sync::atomic::AtomicBool,
    /// The round-robin counter.
    next: AtomicUsize,
    /// Open client connections, for `/status`.
    connections: AtomicUsize,
}

impl State {
    fn new(backends: Vec<String>) -> State {
        State {
            backends: RwLock::new(backends),
            healthy: RwLock::new(HashSet::new()),
            forced_down: RwLock::new(HashSet::new()),
            ignore_health: std::sync::atomic::AtomicBool::new(false),
            next: AtomicUsize::new(0),
            connections: AtomicUsize::new(0),
        }
    }

    fn backends(&self) -> Vec<String> {
        self.backends
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn pick(&self) -> Option<String> {
        let backends = self.backends.read().unwrap_or_else(|p| p.into_inner());
        let healthy = self.healthy.read().unwrap_or_else(|p| p.into_inner());
        let forced = self.forced_down.read().unwrap_or_else(|p| p.into_inner());
        let ignore = self.ignore_health.load(Ordering::Relaxed);
        let candidates: Vec<usize> = (0..backends.len())
            .filter(|i| !forced.contains(i) && (ignore || healthy.contains(i)))
            .collect();
        if candidates.is_empty() {
            return None;
        }
        let i = self.next.fetch_add(1, Ordering::Relaxed) % candidates.len();
        candidates.get(i).and_then(|c| backends.get(*c)).cloned()
    }

    /// A new pool. The health and the forced-out switches name positions of the old one, so they
    /// start over: nothing is healthy until the next health pass (at most 2 s).
    fn set_backends(&self, list: Vec<String>) -> Result<(), String> {
        if list.is_empty() || list.len() > MAX_BACKENDS {
            return Err(format!("1 to {MAX_BACKENDS} backends, not {}", list.len()));
        }
        if let Some(bad) = list.iter().find(|b| b.parse::<SocketAddr>().is_err()) {
            return Err(format!("{bad}: not an address with a port"));
        }
        let mut backends = self.backends.write().unwrap_or_else(|p| p.into_inner());
        self.healthy
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        self.forced_down
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        *backends = list;
        Ok(())
    }

    /// What `GET /status` answers.
    fn status(&self) -> serde_json::Value {
        let mut healthy: Vec<usize> = self
            .healthy
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .copied()
            .collect();
        healthy.sort_unstable();
        let mut forced: Vec<usize> = self
            .forced_down
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .copied()
            .collect();
        forced.sort_unstable();
        serde_json::json!({
            "backends": self.backends(),
            "healthy": healthy,
            "forced_down": forced,
            "ignore_health": self.ignore_health.load(Ordering::Relaxed),
            "connections": self.connections.load(Ordering::Relaxed),
        })
    }
}

pub async fn main(args: Vec<String>) -> anyhow::Result<i32> {
    let mut listen = "127.0.0.1:9000".to_string();
    let mut admin = "127.0.0.1:9090".to_string();
    let mut backends = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--listen" => {
                listen = args
                    .get(i + 1)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("--listen"))?;
                i += 1;
            }
            "--admin" => {
                admin = args
                    .get(i + 1)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("--admin"))?;
                i += 1;
            }
            "--backend" => {
                backends.push(
                    args.get(i + 1)
                        .cloned()
                        .ok_or_else(|| anyhow::anyhow!("--backend"))?,
                );
                i += 1;
            }
            other => anyhow::bail!("unknown argument {other}"),
        }
        i += 1;
    }
    anyhow::ensure!(!backends.is_empty(), "at least one --backend");
    azinit::util::logging::init("[lb] ", azinit::util::logging::level_from_env(), true);
    let state = Arc::new(State::new(backends));
    // One health pass before accepting, so the first connections never meet an empty backend set.
    health_pass(&state).await;
    tokio::spawn(health_loop(state.clone()));
    crate::this_computer_only("dev-lb --listen", &listen)?;
    crate::this_computer_only("dev-lb --admin", &admin)?;
    tokio::spawn(admin_server(state.clone(), admin.parse()?));
    let listener = TcpListener::bind(&listen).await?;
    log::info!("listening on {listen}, backends {:?}", state.backends());
    loop {
        let (client, _) = listener.accept().await?;
        let state = state.clone();
        tokio::spawn(async move {
            let Some(target) = state.pick() else {
                // No healthy node: close the connection, so clients fall back to their node list (§7.11).
                return;
            };
            let Ok(mut upstream) = TcpStream::connect(&target).await else {
                return;
            };
            let mut client = client;
            state.connections.fetch_add(1, Ordering::Relaxed);
            let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
            state.connections.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

async fn health_pass(state: &State) {
    let client = crate::ctl::http::shared();
    let backends = state.backends();
    let mut healthy = HashSet::new();
    for (i, b) in backends.iter().enumerate() {
        let probe = client
            .get(format!("http://{b}/health"))
            .timeout(Duration::from_secs(2));
        if let Ok(r) = probe.send().await {
            if r.status().is_success() {
                healthy.insert(i);
            }
        }
    }
    // a pool replaced during the pass: these positions name the old one, the next pass judges
    let current = state.backends.read().unwrap_or_else(|p| p.into_inner());
    if *current != backends {
        return;
    }
    let mut h = state.healthy.write().unwrap_or_else(|p| p.into_inner());
    if *h != healthy {
        log::info!(
            "healthy backends: {:?}",
            healthy
                .iter()
                .filter_map(|i| backends.get(*i))
                .collect::<Vec<_>>()
        );
    }
    *h = healthy;
}

async fn health_loop(state: Arc<State>) {
    loop {
        tokio::time::sleep(Duration::from_secs(2)).await;
        health_pass(&state).await;
    }
}

async fn admin_server(state: Arc<State>, addr: SocketAddr) {
    let Ok(listener) = TcpListener::bind(addr).await else {
        return;
    };
    loop {
        let Ok((stream, _)) = listener.accept().await else {
            continue;
        };
        let state = state.clone();
        tokio::spawn(async move {
            let svc = hyper::service::service_fn(move |req: Request<Incoming>| {
                let state = state.clone();
                async move {
                    let path = req.uri().path().to_string();
                    let method = req.method().clone();
                    let body = http_body_util::Limited::new(req.into_body(), ADMIN_BODY_MAX)
                        .collect()
                        .await
                        .map(|c| c.to_bytes());
                    let (status, body) = match (method.as_str(), path.as_str()) {
                        ("GET", "/status") => (StatusCode::OK, state.status().to_string()),
                        ("PUT", "/backends") => {
                            let list = body
                                .map_err(|e| e.to_string())
                                .and_then(|b| {
                                    serde_json::from_slice::<Vec<String>>(&b)
                                        .map_err(|e| e.to_string())
                                })
                                .and_then(|l| state.set_backends(l.clone()).map(|()| l));
                            match list {
                                Ok(l) => {
                                    log::info!("backends now {l:?}");
                                    (StatusCode::OK, "ok".into())
                                }
                                Err(e) => (StatusCode::BAD_REQUEST, e),
                            }
                        }
                        ("POST", p) if p.starts_with("/down/") => match p[6..].parse::<usize>() {
                            Ok(i) => {
                                state
                                    .forced_down
                                    .write()
                                    .unwrap_or_else(|p| p.into_inner())
                                    .insert(i);
                                (StatusCode::OK, "ok".into())
                            }
                            Err(_) => (StatusCode::BAD_REQUEST, "index".into()),
                        },
                        ("POST", p) if p.starts_with("/up/") => match p[4..].parse::<usize>() {
                            Ok(i) => {
                                state
                                    .forced_down
                                    .write()
                                    .unwrap_or_else(|p| p.into_inner())
                                    .remove(&i);
                                (StatusCode::OK, "ok".into())
                            }
                            Err(_) => (StatusCode::BAD_REQUEST, "index".into()),
                        },
                        ("POST", "/ignore-health") => {
                            state.ignore_health.store(true, Ordering::Relaxed);
                            (StatusCode::OK, "ok".into())
                        }
                        ("POST", "/respect-health") => {
                            state.ignore_health.store(false, Ordering::Relaxed);
                            (StatusCode::OK, "ok".into())
                        }
                        _ => (StatusCode::NOT_FOUND, "not found".into()),
                    };
                    let mut r = Response::new(Full::new(Bytes::from(body)));
                    *r.status_mut() = status;
                    Ok::<_, std::convert::Infallible>(r)
                }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                .await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pool_replaced_at_runtime_is_the_one_traffic_goes_to() {
        // a node replaced in its slot: the balancer sends to the newcomer, never to the old
        // address, and the test switches of the old list (by position) are gone with it
        let state = State::new(vec!["127.0.0.1:9001".into(), "127.0.0.1:9003".into()]);
        state.forced_down.write().unwrap().insert(0);
        state.healthy.write().unwrap().extend([0, 1]);
        assert_eq!(state.pick().as_deref(), Some("127.0.0.1:9003"));
        state
            .set_backends(vec!["127.0.0.1:9001".into(), "127.0.0.1:9004".into()])
            .unwrap();
        assert_eq!(state.status()["backends"][1], "127.0.0.1:9004");
        assert!(state.forced_down.read().unwrap().is_empty());
        assert_eq!(
            state.pick(),
            None,
            "nothing is healthy before the next health pass"
        );
        state.healthy.write().unwrap().extend([0, 1]);
        let picked: HashSet<String> = (0..4).filter_map(|_| state.pick()).collect();
        assert!(picked.contains("127.0.0.1:9004") && !picked.contains("127.0.0.1:9003"));
        assert!(
            state.set_backends(vec![]).is_err(),
            "a pool keeps a backend"
        );
    }
}
