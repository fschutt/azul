//! The client side of Azlin Storage as AzDrive uses it: a drive from the token server,
//! credentials that refresh themselves, S3 requests signed with SigV4 and sent to the block with
//! failover to the direct node URLs (D35's layers 1-4), parallel multipart uploads and ranged downloads
//! (D16), conditional writes for the metadata repo (CAS), and the same requests over iroh when the
//! `iroh` feature is on (docs/AZDRIVE-INTEGRATION.md).
//!
//! Everything here is a thin layer over `azlin_proto::s3req` (the request builder the server tests use),
//! so AzDrive and the server share one definition of every request.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use azlin_proto::creds::Credentials;
use azlin_proto::s3req::{self, S3Client, SignedRequest};
use serde::{Deserialize, Serialize};

pub use azlin_proto::s3req::ListResult;

/// The ALPN of "S3 over iroh": every bi-directional stream carries exactly one HTTP/1.1 request and its
/// response, the same bytes (SigV4 headers included) that go over TLS to the block.
pub const IROH_ALPN: &[u8] = azlin_proto::s3req::IROH_ALPN;

pub type Reply = (u16, Vec<(String, String)>, Vec<u8>);

/// reqwest is built without a default TLS provider (the workspace picks aws-lc-rs); install it once.
pub fn install_crypto_provider() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    });
}

fn now() -> i64 {
    azlin_proto::time::unix_now()
}

/// What `POST /v1/drives` answers: everything AzDrive stores (`drives.json`, the keyring, the node list).
/// Its `Debug` shows the drive, never the credentials or the drive token (ARCH27 RF10).
#[derive(Clone, Serialize, Deserialize)]
pub struct DriveBundle {
    pub drive: serde_json::Value,
    /// The S3 credentials as the token server answered them (the secret key, the session token).
    pub credentials: serde_json::Value,
    #[serde(default)]
    pub failover: serde_json::Value,
    #[serde(default)]
    pub nodes: Vec<serde_json::Value>,
    /// The drive's refresh token: a [`Secret`](azlin_proto::Secret).
    #[serde(default, serialize_with = "azlin_proto::secret::exposed")]
    pub drive_token: azlin_proto::Secret<String>,
}

/// The credentials are JSON as the token server sent them (no `Secret` holds a `Value`): this
/// `Debug` names the drive and leaves them out.
impl std::fmt::Debug for DriveBundle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DriveBundle")
            .field("drive", &self.drive)
            .field("credentials", &"<redacted>")
            .field("failover", &self.failover)
            .field("nodes", &self.nodes.len())
            .field("drive_token", &self.drive_token)
            .finish()
    }
}

impl DriveBundle {
    pub fn drive_id(&self) -> String {
        self.drive["id"].as_str().unwrap_or_default().to_string()
    }
    /// `drive.location` is what AzDrive stores in `drives.json` (kind s3, endpoint, bucket, path style).
    pub fn bucket(&self) -> String {
        self.drive["location"]["bucket"]
            .as_str()
            .or_else(|| self.drive["bucket"].as_str())
            .unwrap_or_default()
            .to_string()
    }
    pub fn endpoint(&self) -> String {
        self.drive["location"]["endpoint"]
            .as_str()
            .or_else(|| self.credentials["endpoint"].as_str())
            .unwrap_or_default()
            .to_string()
    }
    pub fn creds(&self) -> Credentials {
        let exp = &self.credentials["expires_at"];
        Credentials {
            access_key_id: self.credentials["access_key_id"]
                .as_str()
                .unwrap_or_default()
                .into(),
            secret_access_key: self.credentials["secret_access_key"]
                .as_str()
                .unwrap_or_default()
                .into(),
            session_token: self.credentials["session_token"]
                .as_str()
                .unwrap_or_default()
                .into(),
            expires_at: exp
                .as_i64()
                .or_else(|| exp.as_str().and_then(azlin_proto::time::parse_iso))
                .unwrap_or(0),
        }
    }
    /// The direct node URLs for failover (§7.11 layer 3) and, when the token server reports them, the
    /// nodes' iroh ids (their Ed25519 identity, `sign_pubkey`).
    pub fn node_urls(&self) -> Vec<String> {
        let mut urls: Vec<String> = self
            .nodes
            .iter()
            .filter_map(|n| {
                n["url"]
                    .as_str()
                    .or_else(|| n["public_url"].as_str())
                    .map(String::from)
            })
            .collect();
        for u in self
            .failover
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str())
        {
            if !urls.iter().any(|x| x == u) {
                urls.push(u.to_string());
            }
        }
        urls
    }
}

/// The token server (the Worker in production, `azctl token` locally).
pub struct TokenServer {
    pub base: String,
    http: reqwest::Client,
}

impl TokenServer {
    pub fn new(base: &str) -> TokenServer {
        install_crypto_provider();
        TokenServer {
            base: base.trim_end_matches('/').to_string(),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()
                .expect("client"),
        }
    }

    /// Signup (§18.2, S1): a drive of `tier` with its first credentials.
    pub async fn signup(&self, tier: &str, name: &str) -> anyhow::Result<DriveBundle> {
        let r = self
            .http
            .post(format!("{}/v1/drives", self.base))
            .json(&serde_json::json!({"tier": tier, "name": name}))
            .send()
            .await?;
        anyhow::ensure!(r.status().is_success(), "signup: {}", r.status());
        json_capped(r).await
    }

    /// Credential refresh with the drive token (§4.9): new credentials, the current endpoint, the node
    /// list; the refresh token rotates on every use (reuse is detected server-side).
    pub async fn refresh(&self, drive_id: &str, drive_token: &str) -> anyhow::Result<DriveBundle> {
        let r = self
            .http
            .post(format!("{}/v1/drives/{drive_id}/credentials", self.base))
            .bearer_auth(drive_token)
            .send()
            .await?;
        anyhow::ensure!(r.status().is_success(), "refresh: {}", r.status());
        json_capped(r).await
    }
}

/// How signed requests reach a node.
#[derive(Clone)]
pub enum Transport {
    /// HTTP/1.1 (or 2) over TLS to the block endpoint, direct node URLs as fallback.
    Http(reqwest::Client),
    /// One HTTP/1.1 request per iroh stream to the node with this id (`azinit s3d --features iroh`).
    #[cfg(feature = "iroh")]
    Iroh {
        endpoint: iroh::Endpoint,
        node: iroh::EndpointAddr,
    },
}

impl Transport {
    pub fn http() -> Transport {
        install_crypto_provider();
        Transport::Http(
            reqwest::Client::builder()
                .timeout(Duration::from_secs(120))
                .pool_max_idle_per_host(32)
                .build()
                .expect("client"),
        )
    }

    pub async fn send(&self, r: SignedRequest) -> anyhow::Result<Reply> {
        match self {
            Transport::Http(http) => {
                let method = reqwest::Method::from_bytes(r.method.as_bytes())?;
                let mut req = http.request(method, &r.url);
                for (k, v) in &r.headers {
                    req = req.header(k, v);
                }
                if !r.body.is_empty() {
                    req = req.body(r.body);
                }
                let resp = req.send().await?;
                let status = resp.status().as_u16();
                let headers = resp
                    .headers()
                    .iter()
                    .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
                    .collect();
                // an object's body, whole, as this API hands it over (an object's size is the
                // caller's to ask for)
                #[allow(clippy::disallowed_methods)]
                let body = resp.bytes().await?.to_vec();
                Ok((status, headers, body))
            }
            #[cfg(feature = "iroh")]
            Transport::Iroh { endpoint, node } => {
                iroh_transport::send(endpoint, node.clone(), r).await
            }
        }
    }
}

#[cfg(feature = "iroh")]
pub mod iroh_transport {
    //! S3 over iroh: the request bytes are an ordinary HTTP/1.1 exchange on one bi-directional QUIC
    //! stream. Streams are independent, so N parallel requests never block each other (no head-of-line
    //! blocking between them), the connection survives address changes, and the node is reached by its
    //! Ed25519 id through hole punching or a relay.

    use super::*;
    use http_body_util::BodyExt;
    use hyper_util::rt::TokioIo;

    pub async fn send(
        endpoint: &iroh::Endpoint,
        node: iroh::EndpointAddr,
        r: SignedRequest,
    ) -> anyhow::Result<Reply> {
        let conn = tokio::time::timeout(Duration::from_secs(20), endpoint.connect(node, IROH_ALPN))
            .await
            .map_err(|_| anyhow::anyhow!("iroh connect timed out"))??;
        let (send, recv) = conn.open_bi().await?;
        let io = TokioIo::new(tokio::io::join(recv, send));
        let (mut sender, conn_task) = hyper::client::conn::http1::handshake(io).await?;
        tokio::spawn(async move {
            let _ = conn_task.await;
        });
        let uri: hyper::Uri = r.url.parse()?;
        let mut req = hyper::Request::builder()
            .method(r.method.as_str())
            .uri(uri.path_and_query().map(|p| p.as_str()).unwrap_or("/"));
        // SigV4 signs the Host header with its port, so it must match the URL's authority exactly
        if !r
            .headers
            .iter()
            .any(|(k, _)| k.eq_ignore_ascii_case("host"))
        {
            req = req.header(
                "host",
                uri.authority().map(|a| a.as_str()).unwrap_or("azlin"),
            );
        }
        for (k, v) in &r.headers {
            req = req.header(k, v);
        }
        let req = req.body(http_body_util::Full::new(bytes::Bytes::from(r.body)))?;
        let resp = sender.send_request(req).await?;
        let status = resp.status().as_u16();
        let headers = resp
            .headers()
            .iter()
            .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or("").to_string()))
            .collect();
        let body = resp.into_body().collect().await?.to_bytes().to_vec();
        Ok((status, headers, body))
    }

    /// A client endpoint (random key) with n0's defaults: their relays and DNS.
    pub async fn endpoint() -> anyhow::Result<iroh::Endpoint> {
        endpoint_with(None).await
    }

    /// A client endpoint (random key). `relay`: `None` or `default` = n0's relays and DNS; `off` = no
    /// relay and no DNS (the node's direct addresses only); a URL = that relay and no n0 DNS (a
    /// block's own relay, the local stack's) - azul-appkit's `relay` endpoint setting.
    pub async fn endpoint_with(relay: Option<&str>) -> anyhow::Result<iroh::Endpoint> {
        let b = match relay.map(str::trim) {
            None | Some("") | Some("default") => {
                iroh::Endpoint::builder(iroh::endpoint::presets::N0)
            }
            Some("off") => iroh::Endpoint::builder(iroh::endpoint::presets::Minimal),
            Some(url) => iroh::Endpoint::builder(iroh::endpoint::presets::Minimal).relay_mode(
                iroh::RelayMode::Custom(iroh::RelayMap::from(url.parse::<iroh::RelayUrl>()?)),
            ),
        };
        Ok(b.bind().await?)
    }
}

fn header<'a>(h: &'a [(String, String)], name: &str) -> Option<&'a str> {
    h.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

/// One bucket as a drive sees it: the block endpoint, the credentials, the fallback URLs.
#[derive(Clone)]
pub struct Bucket {
    pub endpoint: String,
    pub bucket: String,
    pub creds: Credentials,
    pub transport: Transport,
    /// Direct node URLs (layer 3) and what `x-azlin-alt-endpoints` told us (layer 2).
    pub alternatives: Arc<Mutex<Vec<String>>>,
    pub part_size: azlin_proto::units::ByteSize,
    pub parallel: usize,
}

impl Bucket {
    pub fn new(endpoint: &str, bucket: &str, creds: Credentials) -> Bucket {
        Bucket {
            endpoint: endpoint.trim_end_matches('/').to_string(),
            bucket: bucket.to_string(),
            creds,
            transport: Transport::http(),
            alternatives: Arc::new(Mutex::new(vec![])),
            part_size: azlin_proto::units::ByteSize::mib(8),
            parallel: 4,
        }
    }

    pub fn from_bundle(b: &DriveBundle) -> Bucket {
        let mut x = Bucket::new(&b.endpoint(), &b.bucket(), b.creds());
        x.alternatives = Arc::new(Mutex::new(b.node_urls()));
        x
    }

    pub fn with_transport(mut self, t: Transport) -> Bucket {
        self.transport = t;
        self
    }

    fn client(&self, endpoint: &str) -> S3Client {
        S3Client::new(endpoint, &self.bucket, &self.creds)
    }

    /// Sends one request: the block endpoint first, then every alternative on a transport error or a
    /// 503 (§7.11); records `x-azlin-alt-endpoints` for the next time.
    pub async fn send(&self, build: impl Fn(&S3Client) -> SignedRequest) -> anyhow::Result<Reply> {
        let mut endpoints = vec![self.endpoint.clone()];
        endpoints.extend(self.alternatives.lock().expect("lock").iter().cloned());
        let mut last: Option<anyhow::Error> = None;
        for (i, ep) in endpoints.iter().enumerate() {
            match self.transport.send(build(&self.client(ep))).await {
                Ok((status, headers, body)) => {
                    if let Some(alts) = header(&headers, "x-azlin-alt-endpoints") {
                        let mut a = self.alternatives.lock().expect("lock");
                        for u in alts.split(',').map(str::trim).filter(|u| !u.is_empty()) {
                            if !a.iter().any(|x| x == u) {
                                a.push(u.to_string());
                            }
                        }
                    }
                    if status == 503 && i + 1 < endpoints.len() {
                        last = Some(anyhow::anyhow!("{ep}: 503"));
                        continue;
                    }
                    return Ok((status, headers, body));
                }
                Err(e) => last = Some(anyhow::anyhow!("{ep}: {e}")),
            }
        }
        Err(last.unwrap_or_else(|| anyhow::anyhow!("no endpoint")))
    }

    pub async fn put(&self, key: &str, data: Vec<u8>) -> anyhow::Result<String> {
        if data.len() > self.part_size.to_usize() * 2 {
            return self.put_multipart(key, data).await;
        }
        let (st, h, body) = self
            .send(|c| c.put_object(now(), key, data.clone(), "application/octet-stream", vec![]))
            .await?;
        anyhow::ensure!(st == 200, "put {key}: {st} {}", s3_error(&body));
        Ok(header(&h, "etag").unwrap_or_default().to_string())
    }

    /// Conditional PUT (the metadata repo's CAS, §13): `If-Match: <etag>` or `If-None-Match: *`.
    /// Returns `Ok(None)` on 412 (someone else won).
    pub async fn put_if(
        &self,
        key: &str,
        data: Vec<u8>,
        if_match: Option<&str>,
    ) -> anyhow::Result<Option<String>> {
        let extra = match if_match {
            Some(etag) => vec![("if-match".to_string(), etag.to_string())],
            None => vec![("if-none-match".to_string(), "*".to_string())],
        };
        let (st, h, body) = self
            .send(|c| {
                c.put_object(
                    now(),
                    key,
                    data.clone(),
                    "application/octet-stream",
                    extra.clone(),
                )
            })
            .await?;
        match st {
            200 => Ok(Some(header(&h, "etag").unwrap_or_default().to_string())),
            412 => Ok(None),
            _ => anyhow::bail!("put_if {key}: {st} {}", s3_error(&body)),
        }
    }

    pub async fn get(&self, key: &str) -> anyhow::Result<Option<Vec<u8>>> {
        let (st, h, body) = self
            .send(|c| c.get_object(now(), key, None, vec![]))
            .await?;
        match st {
            200 => Ok(Some(body)),
            404 => Ok(None),
            _ => anyhow::bail!(
                "get {key}: {st} {} {}",
                s3_error(&body),
                header(&h, "x-azlin-error").unwrap_or_default()
            ),
        }
    }

    pub async fn head(&self, key: &str) -> anyhow::Result<Option<(u64, String)>> {
        let (st, h, _) = self.send(|c| c.head_object(now(), key)).await?;
        match st {
            200 => Ok(Some((
                header(&h, "content-length")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0),
                header(&h, "etag").unwrap_or_default().to_string(),
            ))),
            404 => Ok(None),
            _ => anyhow::bail!("head {key}: {st}"),
        }
    }

    pub async fn delete(&self, key: &str) -> anyhow::Result<()> {
        let (st, _, body) = self.send(|c| c.delete_object(now(), key)).await?;
        anyhow::ensure!(
            st == 204 || st == 200 || st == 404,
            "delete {key}: {st} {}",
            s3_error(&body)
        );
        Ok(())
    }

    pub async fn list(&self, prefix: &str, token: Option<&str>) -> anyhow::Result<ListResult> {
        let (st, _, body) = self
            .send(|c| c.list_v2(now(), prefix, None, 1000, token, None))
            .await?;
        anyhow::ensure!(st == 200, "list {prefix}: {st} {}", s3_error(&body));
        Ok(s3req::parse_list_v2(&String::from_utf8_lossy(&body)))
    }

    /// Ranged, parallel download (D16): `parallel` ranges of `part_size` in flight.
    pub async fn get_parallel(&self, key: &str) -> anyhow::Result<Option<Vec<u8>>> {
        let Some((len, _)) = self.head(key).await? else {
            return Ok(None);
        };
        if len as usize <= self.part_size.to_usize() {
            return self.get(key).await;
        }
        let ranges: Vec<(u64, u64)> = (0..len)
            .step_by(self.part_size.to_usize())
            .map(|s| (s, (s + self.part_size.get() - 1).min(len - 1)))
            .collect();
        let mut out = vec![0u8; len as usize];
        let sem = Arc::new(tokio::sync::Semaphore::new(self.parallel));
        let mut tasks = Vec::new();
        for (s, e) in ranges {
            let me = self.clone();
            let key = key.to_string();
            let sem = sem.clone();
            tasks.push(tokio::spawn(async move {
                let _p = sem
                    .acquire_owned()
                    .await
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                let (st, _, body) = me
                    .send(|c| c.get_object(now(), &key, Some((s, Some(e))), vec![]))
                    .await?;
                anyhow::ensure!(st == 206 || st == 200, "range {s}-{e}: {st}");
                Ok::<_, anyhow::Error>((s, body))
            }));
        }
        for t in tasks {
            let (s, body) = t.await??;
            let end = (s as usize + body.len()).min(out.len());
            out[s as usize..end].copy_from_slice(&body[..end - s as usize]);
        }
        Ok(Some(out))
    }

    /// Parallel multipart upload (D16): `parallel` parts of `part_size` in flight.
    pub async fn put_multipart(&self, key: &str, data: Vec<u8>) -> anyhow::Result<String> {
        let (st, _, body) = self
            .send(|c| c.create_multipart(now(), key, "application/octet-stream"))
            .await?;
        anyhow::ensure!(
            st == 200,
            "create multipart {key}: {st} {}",
            s3_error(&body)
        );
        let upload_id = s3req::xml_text(&String::from_utf8_lossy(&body), "UploadId")
            .map(String::from)
            .ok_or_else(|| anyhow::anyhow!("no UploadId"))?;
        let data = Arc::new(data);
        let sem = Arc::new(tokio::sync::Semaphore::new(self.parallel));
        let mut tasks = Vec::new();
        let n_parts = data.len().div_ceil(self.part_size.to_usize());
        for i in 0..n_parts {
            let me = self.clone();
            let key = key.to_string();
            let id = upload_id.clone();
            let data = data.clone();
            let sem = sem.clone();
            tasks.push(tokio::spawn(async move {
                let _p = sem
                    .acquire_owned()
                    .await
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                let start = i * me.part_size.to_usize();
                let end = ((i + 1) * me.part_size.to_usize()).min(data.len());
                let part = data[start..end].to_vec();
                let (st, h, body) = me
                    .send(|c| c.upload_part(now(), &key, &id, i as u32 + 1, part.clone()))
                    .await?;
                anyhow::ensure!(st == 200, "part {}: {st} {}", i + 1, s3_error(&body));
                Ok::<_, anyhow::Error>((
                    i as u32 + 1,
                    header(&h, "etag").unwrap_or_default().to_string(),
                ))
            }));
        }
        let mut parts = Vec::new();
        for t in tasks {
            parts.push(t.await??);
        }
        parts.sort();
        let (st, h, body) = self
            .send(|c| c.complete_multipart(now(), key, &upload_id, &parts, vec![]))
            .await?;
        anyhow::ensure!(st == 200, "complete {key}: {st} {}", s3_error(&body));
        Ok(header(&h, "etag").unwrap_or_default().to_string())
    }
}

fn s3_error(body: &[u8]) -> String {
    let e = s3req::parse_error(&String::from_utf8_lossy(body));
    if e.code.is_empty() {
        String::new()
    } else {
        format!("{} ({})", e.code, e.message)
    }
}

/// The longest answer of the token server read ([`json_capped`]).
const ANSWER_MAX: usize = 1 << 20;

/// A JSON answer of at most [`ANSWER_MAX`] bytes (ARCH27 RF9).
async fn json_capped<T: serde::de::DeserializeOwned>(
    mut r: reqwest::Response,
) -> anyhow::Result<T> {
    let mut buf = Vec::new();
    while let Some(chunk) = r.chunk().await? {
        anyhow::ensure!(
            buf.len() + chunk.len() <= ANSWER_MAX,
            "an answer over {ANSWER_MAX} bytes"
        );
        buf.extend_from_slice(&chunk);
    }
    Ok(serde_json::from_slice(&buf)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The refresh goes where the token server serves it, `POST /v1/drives/{id}/credentials`
    /// (azlin-token's router): it posted to `/refresh`, which the router answers with 404, so no
    /// client of this crate ever renewed its credentials.
    #[tokio::test]
    async fn the_credential_refresh_posts_to_the_route_the_server_has() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let n = s.read(&mut buf).await.unwrap();
            let head = String::from_utf8_lossy(&buf[..n]).to_string();
            let line = head.lines().next().unwrap_or_default().to_string();
            // the drive token goes as the bearer (TESTREVIEW27 azlin-client lib.rs:566): without
            // it the server answers 401, as the token server does
            let bearer = head.lines().any(|l| {
                l.split_once(':').is_some_and(|(k, v)| {
                    k.trim().eq_ignore_ascii_case("authorization") && v.trim() == "Bearer dt_old"
                })
            });
            let (status, body) = if !bearer {
                ("401 Unauthorized", r#"{"error":"unauthorized"}"#)
            } else if line.starts_with("POST /v1/drives/d_x/credentials ") {
                (
                    "200 OK",
                    r#"{"drive":{"id":"d_x"},"credentials":{},"drive_token":"dt_new"}"#,
                )
            } else {
                ("404 Not Found", r#"{"error":"not_found"}"#)
            };
            let reply = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            s.write_all(reply.as_bytes()).await.unwrap();
            line
        });
        let refreshed = TokenServer::new(&base).refresh("d_x", "dt_old").await;
        let line = server.await.unwrap();
        let b = refreshed.unwrap_or_else(|e| panic!("refresh via {line:?}: {e}"));
        assert_eq!(b.drive_token.expose(), "dt_new");
    }

    #[test]
    fn bundle_fields() {
        let b: DriveBundle = serde_json::from_value(serde_json::json!({
            "drive": {"id": "d_1", "location": {"kind": "s3", "bucket": "d-1", "endpoint": "http://127.0.0.1:9000"}},
            "credentials": {"access_key_id": "AZ", "secret_access_key": "s", "session_token": "t", "expires_at": 5},
            "nodes": [{"url": "http://127.0.0.1:9001"}],
            "drive_token": "x"
        }))
        .unwrap();
        assert_eq!(b.drive_id(), "d_1");
        // ARCH27 RF10 (PATTERN azlin-client lib.rs:38-47): the derived Debug printed the secret
        // key, the session token and the drive token
        let shown = format!("{b:?}");
        assert!(
            !shown.contains("\"s\"") && !shown.contains("\"t\""),
            "{shown}"
        );
        assert!(!shown.contains("\"x\""), "the drive token: {shown}");
        assert!(shown.contains("d_1"), "{shown}");
        assert_eq!(b.bucket(), "d-1");
        assert_eq!(b.endpoint(), "http://127.0.0.1:9000");
        assert_eq!(b.node_urls(), vec!["http://127.0.0.1:9001".to_string()]);
        assert_eq!(b.creds().expires_at, 5);
    }
}
