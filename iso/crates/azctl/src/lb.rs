//! `azctl lb`: the local load balancer (§10), a small TCP proxy that polls `/health` every 2 s and
//! round-robins over healthy nodes, mimicking the Cloudflare load balancer. An admin endpoint has the
//! test switches of §16.4 (send traffic to a draining node, take a backend out).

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

struct State {
    backends: Vec<String>,
    healthy: RwLock<HashSet<usize>>,
    /// Test switches: backends forced out, and "ignore health" (send to every backend).
    forced_down: RwLock<HashSet<usize>>,
    ignore_health: std::sync::atomic::AtomicBool,
    next: AtomicUsize,
    connections: AtomicUsize,
}

impl State {
    fn pick(&self) -> Option<String> {
        let healthy = self.healthy.read().unwrap_or_else(|p| p.into_inner());
        let forced = self.forced_down.read().unwrap_or_else(|p| p.into_inner());
        let ignore = self.ignore_health.load(Ordering::Relaxed);
        let candidates: Vec<usize> = (0..self.backends.len())
            .filter(|i| !forced.contains(i) && (ignore || healthy.contains(i)))
            .collect();
        if candidates.is_empty() {
            return None;
        }
        let i = self.next.fetch_add(1, Ordering::Relaxed) % candidates.len();
        Some(self.backends[candidates[i]].clone())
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
    let state = Arc::new(State {
        backends,
        healthy: RwLock::new(HashSet::new()),
        forced_down: RwLock::new(HashSet::new()),
        ignore_health: std::sync::atomic::AtomicBool::new(false),
        next: AtomicUsize::new(0),
        connections: AtomicUsize::new(0),
    });
    // One health pass before accepting, so the first connections never meet an empty backend set.
    health_pass(&state).await;
    tokio::spawn(health_loop(state.clone()));
    tokio::spawn(admin_server(state.clone(), admin.parse()?));
    let listener = TcpListener::bind(&listen).await?;
    log::info!("listening on {listen}, backends {:?}", state.backends);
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
    let mut healthy = HashSet::new();
    for (i, b) in state.backends.iter().enumerate() {
        let probe = client
            .get(format!("http://{b}/health"))
            .timeout(Duration::from_secs(2));
        if let Ok(r) = probe.send().await {
            if r.status().is_success() {
                healthy.insert(i);
            }
        }
    }
    let mut h = state.healthy.write().unwrap_or_else(|p| p.into_inner());
    if *h != healthy {
        log::info!(
            "healthy backends: {:?}",
            healthy
                .iter()
                .map(|i| &state.backends[*i])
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
                    let _ = req.into_body().collect().await;
                    let (status, body) = match (method.as_str(), path.as_str()) {
                        ("GET", "/status") => (
                            StatusCode::OK,
                            serde_json::json!({
                                "backends": state.backends,
                                "healthy": state.healthy.read().unwrap_or_else(|p| p.into_inner()).iter().copied().collect::<Vec<_>>(),
                                "forced_down": state.forced_down.read().unwrap_or_else(|p| p.into_inner()).iter().copied().collect::<Vec<_>>(),
                                "ignore_health": state.ignore_health.load(Ordering::Relaxed),
                                "connections": state.connections.load(Ordering::Relaxed),
                            })
                            .to_string(),
                        ),
                        ("POST", p) if p.starts_with("/down/") => match p[6..].parse::<usize>() {
                            Ok(i) => {
                                state.forced_down.write().unwrap_or_else(|p| p.into_inner()).insert(i);
                                (StatusCode::OK, "ok".into())
                            }
                            Err(_) => (StatusCode::BAD_REQUEST, "index".into()),
                        },
                        ("POST", p) if p.starts_with("/up/") => match p[4..].parse::<usize>() {
                            Ok(i) => {
                                state.forced_down.write().unwrap_or_else(|p| p.into_inner()).remove(&i);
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
        assert_eq!(state.pick(), None, "nothing is healthy before the next health pass");
        state.healthy.write().unwrap().extend([0, 1]);
        let picked: HashSet<String> = (0..4).filter_map(|_| state.pick()).collect();
        assert!(picked.contains("127.0.0.1:9004") && !picked.contains("127.0.0.1:9003"));
        assert!(state.set_backends(vec![]).is_err(), "a pool keeps a backend");
    }
}
