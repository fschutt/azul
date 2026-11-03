//! `azctl proxy`: the fault proxy of §16.4. Every cluster connection of the local environment passes a
//! listener here (`--route <listen>=<target>`), so partitions, latency, loss and bandwidth limits are one
//! admin call away: `POST /rule/<listen port>` with `{"block": true, "latency_ms": 200, "jitter_ms": 50,
//! "loss_pct": 5, "bandwidth_bps": 1000000}`; `POST /clear`; `GET /status`, with each port's `hits`:
//! the connections and transfers its rule acted on since it was set, what a scenario proves its
//! network fault fired by (ARCH27 RF11). A rule with a field it does not know is refused.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Request, Response, StatusCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub use crate::proxy_doc::{ProxyStatus, Rule};

struct State {
    rules: RwLock<HashMap<u16, Rule>>,
    routes: HashMap<u16, String>,
    /// Per listen port: connections and transfers the port's rule acted on since it was set.
    hits: RwLock<HashMap<u16, u64>>,
}

impl State {
    /// The rule of `port` acted on one connection or transfer.
    fn hit(&self, port: u16) {
        *self
            .hits
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .entry(port)
            .or_insert(0) += 1;
    }
}

pub async fn main(args: Vec<String>) -> anyhow::Result<i32> {
    let mut admin = "127.0.0.1:9095".to_string();
    let mut routes = HashMap::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--admin" => {
                admin = args
                    .get(i + 1)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("--admin"))?;
                i += 1;
            }
            "--route" => {
                let r = args
                    .get(i + 1)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("--route"))?;
                let (listen, target) = r
                    .split_once('=')
                    .ok_or_else(|| anyhow::anyhow!("--route listen=target"))?;
                routes.insert(listen.parse::<u16>()?, target.to_string());
                i += 1;
            }
            other => anyhow::bail!("unknown argument {other}"),
        }
        i += 1;
    }
    azinit::util::logging::init("[proxy] ", azinit::util::logging::level_from_env(), true);
    let state = Arc::new(State {
        rules: RwLock::new(HashMap::new()),
        routes: routes.clone(),
        hits: RwLock::new(HashMap::new()),
    });
    for (port, target) in routes {
        let listener = TcpListener::bind(("127.0.0.1", port)).await?;
        let state = state.clone();
        tokio::spawn(async move {
            loop {
                let Ok((client, _)) = listener.accept().await else {
                    continue;
                };
                let state = state.clone();
                let target = target.clone();
                tokio::spawn(async move { pipe(state, port, target, client).await });
            }
        });
    }
    log::info!("fault proxy on admin {admin}, routes {:?}", state.routes);
    admin_server(state, admin.parse()?).await;
    Ok(0)
}

async fn pipe(state: Arc<State>, port: u16, target: String, client: TcpStream) {
    let rule = state
        .rules
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .get(&port)
        .cloned()
        .unwrap_or_default();
    if rule.block {
        state.hit(port);
        return;
    }
    let Ok(upstream) = TcpStream::connect(&target).await else {
        return;
    };
    // every connection goes through `shape`, which reads the port's rule at each transfer: a rule
    // set later acts on the connections already open (the cluster's are long-lived; a fast path
    // that copied them unshaped let a latency or loss scenario run with no fault on them)
    let (mut cr, mut cw) = client.into_split();
    let (mut ur, mut uw) = upstream.into_split();
    let s1 = state.clone();
    let a = tokio::spawn(async move { shape(&mut cr, &mut uw, s1, port).await });
    let b = tokio::spawn(async move { shape(&mut ur, &mut cw, state, port).await });
    let _ = tokio::join!(a, b);
}

async fn shape<R: tokio::io::AsyncRead + Unpin, W: tokio::io::AsyncWrite + Unpin>(
    r: &mut R,
    w: &mut W,
    state: Arc<State>,
    port: u16,
) {
    let mut buf = vec![0u8; 16 * 1024];
    let mut seed = 0x9E37_79B9u64 ^ port as u64;
    loop {
        let n = match r.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        // live rules: a connection shaped once follows the rule as it is now, so a block set
        // mid-stream resets it and a changed or cleared latency holds from its next bytes on
        let rule = state
            .rules
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .get(&port)
            .cloned()
            .unwrap_or_default();
        if rule.block {
            state.hit(port);
            break;
        }
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        if rule.loss_pct > 0 && (seed % 100) < rule.loss_pct as u64 {
            state.hit(port);
            break;
        }
        if rule.latency_ms.get() > 0 || rule.bandwidth_bps > 0 {
            state.hit(port);
        }
        if rule.latency_ms.get() > 0 {
            let jitter = if rule.jitter_ms.get() > 0 {
                seed % rule.jitter_ms.get()
            } else {
                0
            };
            tokio::time::sleep(Duration::from_millis(rule.latency_ms.get() + jitter)).await;
        }
        if rule.bandwidth_bps > 0 {
            let secs = n as f64 * 8.0 / rule.bandwidth_bps as f64;
            tokio::time::sleep(Duration::from_secs_f64(secs)).await;
        }
        if w.write_all(&buf[..n]).await.is_err() {
            break;
        }
    }
    let _ = w.shutdown().await;
}

async fn admin_server(state: Arc<State>, addr: std::net::SocketAddr) {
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
                    let body = req
                        .into_body()
                        .collect()
                        .await
                        .map(|b| b.to_bytes())
                        .unwrap_or_default();
                    let (status, out) = match (method.as_str(), path.as_str()) {
                        ("GET", "/status") => {
                            let doc = ProxyStatus {
                                routes: state.routes.clone(),
                                rules: state
                                    .rules
                                    .read()
                                    .unwrap_or_else(|p| p.into_inner())
                                    .clone(),
                                hits: state.hits.read().unwrap_or_else(|p| p.into_inner()).clone(),
                            };
                            (
                                StatusCode::OK,
                                serde_json::to_string(&doc).unwrap_or_default(),
                            )
                        }
                        ("POST", "/clear") => {
                            state
                                .rules
                                .write()
                                .unwrap_or_else(|p| p.into_inner())
                                .clear();
                            state
                                .hits
                                .write()
                                .unwrap_or_else(|p| p.into_inner())
                                .clear();
                            (StatusCode::OK, "ok".into())
                        }
                        ("POST", p) if p.starts_with("/rule/") => {
                            match (p[6..].parse::<u16>(), serde_json::from_slice::<Rule>(&body)) {
                                // a port without a route would be a rule that acts on nothing
                                (Ok(port), Ok(_)) if !state.routes.contains_key(&port) => {
                                    (StatusCode::NOT_FOUND, format!("no route on port {port}"))
                                }
                                (Ok(port), Ok(rule)) => {
                                    state
                                        .rules
                                        .write()
                                        .unwrap_or_else(|p| p.into_inner())
                                        .insert(port, rule);
                                    // the new rule's hits count from now
                                    state
                                        .hits
                                        .write()
                                        .unwrap_or_else(|p| p.into_inner())
                                        .insert(port, 0);
                                    (StatusCode::OK, "ok".into())
                                }
                                (_, Err(e)) => (StatusCode::BAD_REQUEST, format!("bad rule: {e}")),
                                (Err(e), _) => (StatusCode::BAD_REQUEST, format!("bad port: {e}")),
                            }
                        }
                        _ => (StatusCode::NOT_FOUND, "not found".into()),
                    };
                    let mut r = Response::new(Full::new(Bytes::from(out)));
                    *r.status_mut() = status;
                    r.headers_mut().insert(
                        hyper::header::CONTENT_TYPE,
                        hyper::header::HeaderValue::from_static("application/json"),
                    );
                    Ok::<_, std::convert::Infallible>(r)
                }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                .await;
        });
    }
}
