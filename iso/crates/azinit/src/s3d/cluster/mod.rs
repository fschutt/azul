//! Internal RPC between the nodes of a block (§4.1 `cluster`): HTTP/1.1 + h2 over mTLS with pinned keys.
//! The server hands every request to the node's `RpcHandler`; the client resolves node IDs through the
//! control snapshot and reuses pooled connections.

pub mod tls;

use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::raft::Locator;
use azlin_proto::rpc;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::{TokioExecutor, TokioIo};
use tokio::net::TcpListener;

use super::control::Control;
pub use tls::Pins;

#[derive(Debug, thiserror::Error)]
pub enum ClusterError {
    #[error("unreachable: {0}")]
    Unreachable(String),
    #[error("timeout: {0}")]
    Timeout(String),
    #[error("remote error {0}: {1}")]
    Remote(u16, String),
    #[error("unknown node {0}")]
    UnknownNode(u64),
    #[error("decode: {0}")]
    Decode(String),
}

/// What the node does with an RPC: `(path, headers, body) -> (status, body)`.
pub trait RpcHandler: Send + Sync + 'static {
    fn handle(
        &self,
        method: String,
        path: String,
        headers: http::HeaderMap,
        body: Bytes,
    ) -> Pin<Box<dyn Future<Output = (StatusCode, Bytes)> + Send + '_>>;
}

/// Serves RPCs on `addr` (mTLS when `tls` is given; plain for the turmoil simulation).
pub async fn serve(
    listener: TcpListener,
    tls: Option<Arc<rustls::ServerConfig>>,
    handler: Arc<dyn RpcHandler>,
) {
    let acceptor = tls.map(tokio_rustls::TlsAcceptor::from);
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(x) => x,
            Err(e) => {
                log::warn!("cluster accept: {e}");
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        let handler = handler.clone();
        let acceptor = acceptor.clone();
        tokio::spawn(async move {
            let service = hyper::service::service_fn(move |req: Request<Incoming>| {
                let handler = handler.clone();
                async move {
                    let method = req.method().to_string();
                    let path = req.uri().path().to_string();
                    let headers = req.headers().clone();
                    let body = match req.into_body().collect().await {
                        Ok(b) => b.to_bytes(),
                        Err(e) => {
                            return Ok::<_, std::convert::Infallible>(
                                Response::builder()
                                    .status(400)
                                    .body(Full::new(Bytes::from(e.to_string())))
                                    .expect("response"),
                            )
                        }
                    };
                    let (status, body) = handler.handle(method, path, headers, body).await;
                    Ok(Response::builder()
                        .status(status)
                        .header("content-type", "application/octet-stream")
                        .body(Full::new(body))
                        .expect("response"))
                }
            });
            let builder = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new());
            let result = match acceptor {
                Some(acc) => match acc.accept(stream).await {
                    Ok(tls_stream) => {
                        builder
                            .serve_connection(TokioIo::new(tls_stream), service)
                            .await
                    }
                    Err(e) => {
                        log::debug!("cluster tls from {peer}: {e}");
                        return;
                    }
                },
                None => {
                    builder
                        .serve_connection(TokioIo::new(stream), service)
                        .await
                }
            };
            if let Err(e) = result {
                log::debug!("cluster conn {peer}: {e}");
            }
        });
    }
}

/// The client side: one reqwest client with the node's certificate and the pinned verifier.
pub struct Client {
    http: reqwest::Client,
    control: Arc<Control>,
    scheme: &'static str,
    /// Test override: node id -> address (the turmoil simulation and unit tests).
    pub addr_override: std::sync::RwLock<std::collections::HashMap<u64, String>>,
    /// Test fault: fail every outgoing RPC (the node looks partitioned from its peers).
    pub blackhole: std::sync::atomic::AtomicBool,
}

impl Client {
    pub fn new(control: Arc<Control>, tls: Option<Arc<rustls::ClientConfig>>) -> Client {
        let mut b = reqwest::Client::builder()
            .pool_idle_timeout(Duration::from_secs(90))
            .connect_timeout(Duration::from_secs(5))
            .http2_adaptive_window(true);
        let scheme = match tls {
            Some(cfg) => {
                b = b.use_preconfigured_tls((*cfg).clone());
                "https"
            }
            None => "http",
        };
        Client {
            http: b.build().expect("reqwest"),
            control,
            scheme,
            addr_override: Default::default(),
            blackhole: std::sync::atomic::AtomicBool::new(false),
        }
    }

    pub fn addr_of(&self, node: u64) -> Option<String> {
        if let Some(a) = self.addr_override.read().expect("lock").get(&node) {
            return Some(a.clone());
        }
        self.control
            .get()
            .snap
            .node(node as i64)
            .map(|n| n.cluster_addr.clone())
    }

    fn url(&self, node: u64, path: &str) -> Result<String, ClusterError> {
        let addr = self.addr_of(node).ok_or(ClusterError::UnknownNode(node))?;
        Ok(format!("{}://{addr}{path}", self.scheme))
    }

    async fn send(
        &self,
        req: reqwest::RequestBuilder,
        timeout: Duration,
    ) -> Result<Bytes, ClusterError> {
        if self.blackhole.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(ClusterError::Unreachable("blackhole".into()));
        }
        let resp = match tokio::time::timeout(timeout, req.timeout(timeout).send()).await {
            Ok(Ok(r)) => r,
            Ok(Err(e)) if e.is_timeout() => return Err(ClusterError::Timeout(e.to_string())),
            Ok(Err(e)) => return Err(ClusterError::Unreachable(e.to_string())),
            Err(_) => return Err(ClusterError::Timeout("rpc".into())),
        };
        let status = resp.status().as_u16();
        let body = resp
            .bytes()
            .await
            .map_err(|e| ClusterError::Unreachable(e.to_string()))?;
        if status != 200 {
            return Err(ClusterError::Remote(
                status,
                String::from_utf8_lossy(&body).chars().take(200).collect(),
            ));
        }
        Ok(body)
    }

    /// Postcard request and response.
    pub async fn post<Req: serde::Serialize, Resp: serde::de::DeserializeOwned>(
        &self,
        node: u64,
        path: &str,
        req: &Req,
        timeout: Duration,
    ) -> Result<Resp, ClusterError> {
        let url = self.url(node, path)?;
        let body = self
            .send(self.http.post(url).body(rpc::encode(req)), timeout)
            .await?;
        rpc::decode(&body).map_err(ClusterError::Decode)
    }

    /// `/rpc/ping`: the peer's readiness, role and release (the upgrade gate, §7.6).
    pub async fn ping(&self, node: u64) -> Result<rpc::Ping, ClusterError> {
        let url = self.url(node, "/rpc/ping")?;
        let body = self
            .send(self.http.get(url), Duration::from_secs(3))
            .await?;
        rpc::decode(&body).map_err(ClusterError::Decode)
    }

    pub async fn put_piece(
        &self,
        node: u64,
        chunk_id: [u8; 16],
        data: Bytes,
        cold: bool,
    ) -> Result<Locator, ClusterError> {
        let url = self.url(node, "/rpc/piece")?;
        let req = self
            .http
            .put(url)
            .header("x-chunk", azlin_proto::hex(&chunk_id))
            .header("x-cold", if cold { "1" } else { "0" })
            .body(data);
        let body = self.send(req, Duration::from_secs(5)).await?;
        rpc::decode(&body).map_err(ClusterError::Decode)
    }

    pub async fn get_piece(&self, node: u64, loc: &Locator) -> Result<Bytes, ClusterError> {
        let url = self.url(node, "/rpc/piece/get")?;
        self.send(
            self.http.post(url).body(rpc::encode(loc)),
            Duration::from_secs(10),
        )
        .await
    }
}

/// Binds the cluster listener.
pub async fn bind(addr: SocketAddr) -> std::io::Result<TcpListener> {
    TcpListener::bind(addr).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_rpc_body_is_read_up_to_its_cap_and_refused_past_it() {
        let small = Full::new(Bytes::from(vec![7u8; 100]));
        assert_eq!(collect_capped(small, 100).await.unwrap().len(), 100);
        let big = Full::new(Bytes::from(vec![7u8; 101]));
        assert!(collect_capped(big, 100).await.is_err(), "one byte too many");
        assert!(
            RPC_BODY_MAX >= 64 * 1024 * 1024,
            "a 64-entry append of big parts fits"
        );
        assert!(
            RPC_BODY_MAX <= 128 * 1024 * 1024,
            "a 768 MB node holds a few at once"
        );
    }

    #[tokio::test]
    async fn a_peer_s_answer_is_read_up_to_the_cap() {
        let resp = |n: usize| reqwest::Response::from(http::Response::new(vec![1u8; n]));
        assert_eq!(read_capped(resp(10), 10).await.unwrap().len(), 10);
        assert!(read_capped(resp(11), 10).await.is_err());
    }
}
