//! `azctl proxy`: the fault proxy of §16.4. Every cluster connection of the local environment passes a
//! listener here (`--route <listen>=<target>`), so partitions, latency, loss and bandwidth limits are one
//! admin call away: `POST /rule/<listen port>` with `{"block": true, "latency_ms": 200, "jitter_ms": 50,
//! "loss_pct": 5, "bandwidth_bps": 1000000}`; `POST /clear`; `GET /status`, with each port's `hits`:
//! the connections and transfers its rule acted on since it was set, what a scenario proves its
//! network fault fired by (ARCH27 RF11). A rule with a field it does not know is refused.
//! `POST /route/<listen port>` with the target (`127.0.0.1:47004`) as its body adds a route at
//! runtime, for a server the environment adds later.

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
    routes: RwLock<HashMap<u16, String>>,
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
        routes: RwLock::new(HashMap::new()),
        hits: RwLock::new(HashMap::new()),
    });
    for (port, target) in &routes {
        add_route(&state, *port, target).await?;
    }
    crate::this_computer_only("proxy --admin", &admin)?;
    log::info!("fault proxy on admin {admin}, routes {routes:?}");
    admin_server(state, admin.parse()?).await;
    Ok(0)
}

/// Listens on `port` and forwards every connection to `target` under the port's rule. A port
/// routed already is refused.
async fn add_route(state: &Arc<State>, port: u16, target: &str) -> anyhow::Result<()> {
    if state
        .routes
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .contains_key(&port)
    {
        anyhow::bail!("port {port} is routed already");
    }
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    state
        .routes
        .write()
        .unwrap_or_else(|p| p.into_inner())
        .insert(port, target.to_string());
    let state = state.clone();
    let target = target.to_string();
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
    Ok(())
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
    let (up, down) = (conn_seed(), conn_seed());
    let a = tokio::spawn(async move { shape(&mut cr, &mut uw, s1, port, up).await });
    let b = tokio::spawn(async move { shape(&mut ur, &mut cw, state, port, down).await });
    let _ = tokio::join!(a, b);
}

/// The seed of one direction of a connection's loss draws: each its own, so a transfer sent
/// again is not reset at the same chunk as before. Every connection began at one seed per port,
/// and a retried 1 MiB PUT met its reset at the same chunk every time (TESTROUND28
/// conn-reset-mid-upload: 0 of 60 PUTs acknowledged over 480 tries).
fn conn_seed() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // splitmix64: neighbouring counters give unrelated seeds; never 0, where xorshift stays
    let mut z = n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (z ^ (z >> 31)) | 1
}

/// Whether a chunk whose draw is `draw` resets its connection at `loss_pct` percent, to a
/// millionth (0.1 % is 1,000 of every million draws).
fn resets(loss_pct: f64, draw: u64) -> bool {
    loss_pct > 0.0 && ((draw % 1_000_000) as f64) < loss_pct * 10_000.0
}

/// The next loss draw of `seed` (xorshift64).
fn draw(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

async fn shape<R: tokio::io::AsyncRead + Unpin, W: tokio::io::AsyncWrite + Unpin>(
    r: &mut R,
    w: &mut W,
    state: Arc<State>,
    port: u16,
    mut seed: u64,
) {
    // A chunk's latency runs from when it was read, so the chunks in flight overlap as packets on
    // a link do. Sleeping before each write capped a connection at 16 KiB per latency (128 KiB/s
    // at 125 ms), and once the rules acted on the cluster's long-lived connections a shard on its
    // way held up the Raft appends behind it for longer than a commit waits (TESTROUND28 latency:
    // no entry committed within 10 s). `None` resets: what is still queued is not delivered.
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Option<Chunk>>(64);
    let reader = async move {
        let mut buf = vec![0u8; 16 * 1024];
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
            draw(&mut seed);
            if rule.block || resets(rule.loss_pct, seed) {
                state.hit(port);
                let _ = tx.send(None).await;
                return;
            }
            if rule.latency_ms.get() > 0 || rule.bandwidth_bps > 0 {
                state.hit(port);
            }
            let jitter = if rule.jitter_ms.get() > 0 {
                seed % rule.jitter_ms.get()
            } else {
                0
            };
            let chunk = Chunk {
                due: tokio::time::Instant::now()
                    + Duration::from_millis(rule.latency_ms.get() + jitter),
                bytes: buf[..n].to_vec(),
                bandwidth_bps: rule.bandwidth_bps,
            };
            if tx.send(Some(chunk)).await.is_err() {
                return;
            }
        }
    };
    let writer = async move {
        while let Some(Some(c)) = rx.recv().await {
            tokio::time::sleep_until(c.due).await;
            if c.bandwidth_bps > 0 {
                let secs = c.bytes.len() as f64 * 8.0 / c.bandwidth_bps as f64;
                tokio::time::sleep(Duration::from_secs_f64(secs)).await;
            }
            if w.write_all(&c.bytes).await.is_err() {
                break;
            }
        }
        let _ = w.shutdown().await;
    };
    tokio::join!(reader, writer);
}

/// One read of a shaped connection on its way: written at `due`, paced to `bandwidth_bps`.
struct Chunk {
    due: tokio::time::Instant,
    bytes: Vec<u8>,
    bandwidth_bps: u64,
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
                                routes: state
                                    .routes
                                    .read()
                                    .unwrap_or_else(|p| p.into_inner())
                                    .clone(),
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
                                (Ok(port), Ok(_))
                                    if !state
                                        .routes
                                        .read()
                                        .unwrap_or_else(|p| p.into_inner())
                                        .contains_key(&port) =>
                                {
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
                        ("POST", p) if p.starts_with("/route/") => {
                            let target = String::from_utf8_lossy(&body).trim().to_string();
                            match p[7..].parse::<u16>() {
                                Ok(_) if target.parse::<std::net::SocketAddr>().is_err() => (
                                    StatusCode::BAD_REQUEST,
                                    format!("bad target {target:?}: host:port"),
                                ),
                                Ok(port) => match add_route(&state, port, &target).await {
                                    Ok(()) => (StatusCode::OK, "ok".into()),
                                    Err(e) => (StatusCode::CONFLICT, format!("{e:#}")),
                                },
                                Err(e) => (StatusCode::BAD_REQUEST, format!("bad port: {e}")),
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

#[cfg(test)]
mod tests {
    use super::*;

    /// CHAOSBLOCK28 packet-loss: a rule's loss takes fractions of a percent, drawn per million.
    /// "5 % of cluster transfers reset" is about 0.08 % per 16 KiB chunk of a 1 MiB transfer; a
    /// whole percent was the finest step, and 5 % per chunk reset about 96 % of such transfers.
    #[test]
    fn a_loss_of_a_tenth_percent_resets_about_one_chunk_in_a_thousand() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let n = 200_000;
        let hit = (0..n).filter(|_| resets(0.1, draw(&mut seed))).count();
        assert!((120..=280).contains(&hit), "{hit} of {n}");
        assert!(!resets(0.0, 0), "no loss, no reset");
        assert!(
            (0..1000u64).all(|d| resets(100.0, d)),
            "100 % resets every chunk"
        );
        let rule: Rule = serde_json::from_value(serde_json::json!({"loss_pct": 5})).unwrap();
        assert_eq!(rule.loss_pct, 5.0, "a whole percent still reads");
    }

    /// TESTROUND29 conn-reset-mid-shard: the rule the scenario sets resets about 5 % of the 1 MiB
    /// shard transfers (64 chunk draws each), as its catalogue entry says. Its first rule, 5 % a
    /// chunk, reset 96 % of them: every remote shard of most chunks was refused, 8 of 106
    /// operations failed after their retries and one waited 82 s.
    #[test]
    fn the_rule_of_conn_reset_mid_shard_resets_about_five_percent_of_the_shard_transfers() {
        let share = |loss_pct: f64| {
            let n = 40_000;
            let mut seed = conn_seed();
            let reset = (0..n)
                .filter(|_| (0..64).any(|_| resets(loss_pct, draw(&mut seed))))
                .count();
            reset as f64 / n as f64
        };
        let rule = crate::ctl::testing::chaos_v1::SHARD_RESET_LOSS_PCT;
        let got = share(rule);
        assert!(
            (0.04..=0.06).contains(&got),
            "{got:.3} of the transfers reset at {rule} % a chunk"
        );
        assert!(share(5.0) > 0.95, "the rule it had reset {:.3}", share(5.0));
    }

    /// CHAOSSTORE28 conn-reset-mid-shard: routes were fixed when the proxy started, so a server
    /// the environment added later bypassed every network fault. A route added at runtime
    /// forwards, shows in the status, takes rules, and a port routed already is refused.
    #[tokio::test]
    async fn chaosstore28_a_route_added_at_runtime_forwards() {
        let target = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let to = target.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            let (mut c, _) = target.accept().await.unwrap();
            let mut buf = [0u8; 5];
            c.read_exact(&mut buf).await.unwrap();
            c.write_all(&buf).await.unwrap();
        });
        let free = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let listen = free.local_addr().unwrap().port();
        drop(free);
        let state = Arc::new(State {
            rules: RwLock::new(HashMap::new()),
            routes: RwLock::new(HashMap::new()),
            hits: RwLock::new(HashMap::new()),
        });
        add_route(&state, listen, &to).await.unwrap();
        assert!(
            add_route(&state, listen, &to).await.is_err(),
            "routed twice"
        );
        assert_eq!(state.routes.read().unwrap().get(&listen), Some(&to));
        let mut c = TcpStream::connect(("127.0.0.1", listen)).await.unwrap();
        c.write_all(b"hello").await.unwrap();
        let mut back = [0u8; 5];
        tokio::time::timeout(Duration::from_secs(5), c.read_exact(&mut back))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&back, b"hello");
    }

    /// TESTROUND28 conn-reset-mid-upload: connections draw their losses apart, so a transfer
    /// tried again is reset at another chunk (or not at all), not at the one before.
    #[test]
    fn each_connection_is_reset_at_its_own_chunk() {
        let first_loss = |mut seed: u64| (0..1000).find(|_| draw(&mut seed) % 100 < 5);
        let at: std::collections::BTreeSet<_> = (0..20).map(|_| first_loss(conn_seed())).collect();
        assert!(at.len() > 5, "20 connections reset at {at:?}");
    }
}
