//! The local stack's ACME CA: [`azlin_proto::acme::mock::MockCa`] with real cryptography (each
//! JWS checked with aws-lc-rs, each certificate signed by a test CA made with rcgen) behind an
//! HTTP listener. `azctl acme-mock` serves it; `azctl dev up` starts it on [`ACME_PORT`] and hands
//! the token server its directory and its DNS API, and the nodes its root ([`ROOT_FILE`]), so the
//! whole renewal runs on one machine. The chaos scenarios switch its faults over `/mock/faults`.
//!
//! The CA's key stays in the state directory, so certificates issued before a restart still
//! verify. Nothing here is for production: the mock trusts anyone with the zone token.

use std::path::Path;

// the CA's issuing half and the mock serve in builds with the local cluster and in the tests; a host build only makes
// the CA's key and root for `azctl dev up`
#[cfg(any(test, feature = "local"))]
use {
    azlin_proto::acme::{csr::Csr, mock::MockCa},
    serde_json::Value,
    std::sync::Arc,
};

/// Where `azctl dev up` serves the mock.
pub const ACME_PORT: u16 = crate::localcfg::ACME_PORT;
/// The challenge zone of the local stack (the mock plays every `_acme-challenge` CNAME into it).
pub const ZONE: &str = "acme.azlin.test";
/// Its zone id, as the token server names it to the DNS API.
pub const ZONE_ID: &str = "local";
/// The domain the local nodes' names sit under (`n1.nodes.azlin.test`): a test name, so no
/// production name reaches a local log.
pub const LOCAL_DOMAIN: &str = "nodes.azlin.test";
/// The test CA's root certificate in the state directory: the nodes' `[tls] extra_roots`.
pub const ROOT_FILE: &str = "acme-root.pem";
/// The test CA's key in the state directory (0600).
pub const CA_KEY_FILE: &str = "acme-ca.key.pem";
/// The longest request body the mock reads.
#[cfg(feature = "local")]
const MAX_BODY: usize = 256 * 1024;

/// aws-lc-rs's check of an ES256 JWS signature (raw `r || s`) under a P-256 JWK.
#[cfg(any(test, feature = "local"))]
pub fn verify_es256(jwk: &Value, input: &[u8], sig: &[u8]) -> bool {
    use aws_lc_rs::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_FIXED};
    let coord = |k: &str| jwk[k].as_str().and_then(azlin_proto::b64url_decode);
    let (Some(x), Some(y)) = (coord("x"), coord("y")) else {
        return false;
    };
    if jwk["crv"] != "P-256" || x.len() != 32 || y.len() != 32 {
        return false;
    }
    let point = [vec![4u8], x, y].concat();
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &point)
        .verify(input, sig)
        .is_ok()
}

/// A public key rcgen signs for: the point of a CSR and its curve.
#[cfg(any(test, feature = "local"))]
struct Point(Vec<u8>, &'static rcgen::SignatureAlgorithm);

#[cfg(any(test, feature = "local"))]
impl rcgen::PublicKeyData for Point {
    fn der_bytes(&self) -> &[u8] {
        &self.0
    }
    fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
        self.1
    }
}

/// The test CA's key, kept in `dir` ([`CA_KEY_FILE`], made on the first start), and its
/// self-signed root, written to [`ROOT_FILE`] each start; without `dir` a fresh key in memory.
fn key_and_root(
    dir: Option<&Path>,
) -> anyhow::Result<(rcgen::KeyPair, rcgen::CertificateParams, String)> {
    let key_path = dir.map(|d| d.join(CA_KEY_FILE));
    let key = match key_path.as_ref().filter(|p| p.exists()) {
        Some(p) => rcgen::KeyPair::from_pem(&std::fs::read_to_string(p)?)?,
        None => {
            let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
            if let Some(p) = &key_path {
                super::super::config::write_private(p, key.serialize_pem().as_bytes())?;
            }
            key
        }
    };
    let mut p = rcgen::CertificateParams::new(Vec::<String>::new())?;
    p.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    p.distinguished_name.push(
        rcgen::DnType::CommonName,
        "Azlin local test CA (not trusted anywhere)",
    );
    p.not_before = rcgen::date_time_ymd(2025, 1, 1);
    p.not_after = rcgen::date_time_ymd(2049, 12, 31);
    let root_pem = p.self_signed(&key)?.pem();
    if let Some(d) = dir {
        std::fs::write(d.join(ROOT_FILE), &root_pem)?;
    }
    Ok((key, p, root_pem))
}

/// Makes the test CA's key and root in `dir` before the mock starts, so the nodes that register
/// meanwhile already trust it. The mock (`azctl acme-mock`, a dev build) loads the same key.
pub fn make_root(dir: &Path) -> anyhow::Result<()> {
    key_and_root(Some(dir)).map(drop)
}

/// The test CA: its signing key and its self-signed root.
#[cfg(any(test, feature = "local"))]
pub struct TestCa {
    issuer: rcgen::Issuer<'static, rcgen::KeyPair>,
    /// The root certificate (PEM): what a node or a test trusts.
    pub root_pem: String,
}

#[cfg(any(test, feature = "local"))]
impl TestCa {
    /// The CA whose key and root [`key_and_root`] keeps in `dir`, or a fresh one in memory.
    pub fn load_or_make(dir: Option<&Path>) -> anyhow::Result<TestCa> {
        let (key, p, root_pem) = key_and_root(dir)?;
        Ok(TestCa {
            issuer: rcgen::Issuer::new(p, key),
            root_pem,
        })
    }

    /// A chain (the leaf, then the root) for the CSR's key and `names`, valid from a minute ago
    /// for `lifetime_secs`.
    pub fn issue(
        &self,
        csr_der: &[u8],
        names: &[String],
        lifetime_secs: i64,
    ) -> Result<String, String> {
        let csr = Csr::from_der(csr_der)?;
        let point = match (csr.p384, csr.p256) {
            (Some(p), _) => Point(p, &rcgen::PKCS_ECDSA_P384_SHA384),
            (None, Some(p)) => Point(p, &rcgen::PKCS_ECDSA_P256_SHA256),
            (None, None) => return Err("the CSR's key is neither P-384 nor P-256".into()),
        };
        let now = azinit::util::now();
        let at = |t: i64| time::OffsetDateTime::from_unix_timestamp(t).map_err(|e| e.to_string());
        let mut p = rcgen::CertificateParams::new(names.to_vec()).map_err(|e| e.to_string())?;
        p.distinguished_name = rcgen::DistinguishedName::new();
        p.not_before = at(now - 60)?;
        p.not_after = at(now + lifetime_secs)?;
        let leaf = p
            .signed_by(&point, &self.issuer)
            .map_err(|e| e.to_string())?;
        Ok(format!("{}{}", leaf.pem(), self.root_pem))
    }
}

/// The mock CA at `base` issuing with `ca` for `lifetime_secs`; with `zone` it plays the
/// `_acme-challenge` CNAMEs into it, with `token` its DNS API wants that token.
#[cfg(any(test, feature = "local"))]
pub fn mock(
    base: &str,
    ca: Arc<TestCa>,
    lifetime_secs: i64,
    zone: Option<&str>,
    token: Option<&str>,
) -> MockCa {
    let mut m = MockCa::new(
        base,
        Box::new(verify_es256),
        Box::new(move |csr: &[u8], names: &[String]| ca.issue(csr, names, lifetime_secs)),
    );
    m.challenge_zone = zone.map(String::from);
    m.dns_token = token.map(azlin_proto::Secret::from);
    m
}

/// `azctl acme-mock [--listen 127.0.0.1:8785] [--state DIR] [--zone acme.azlin.test]
/// [--zone-token FILE|VALUE] [--lifetime-secs N]`.
#[cfg(feature = "local")]
pub async fn main(args: Vec<String>) -> anyhow::Result<i32> {
    use bytes::Bytes;
    use http_body_util::{BodyExt, Full};
    use hyper::body::Incoming;
    use hyper::{Request, Response};

    let mut listen = format!("127.0.0.1:{}", crate::ctl::dev::port(ACME_PORT));
    let mut state: Option<std::path::PathBuf> = None;
    let mut zone = ZONE.to_string();
    let mut token: Option<String> = None;
    let mut lifetime: i64 = 90 * 86_400;
    let mut i = 0;
    while i < args.len() {
        let value = args
            .get(i + 1)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("{} needs a value", args[i]));
        match args[i].as_str() {
            "--listen" => listen = value?,
            "--state" => state = Some(value?.into()),
            "--zone" => zone = value?,
            "--zone-token" => {
                let v = value?;
                token = Some(
                    std::fs::read_to_string(&v)
                        .map(|s| s.trim().to_string())
                        .unwrap_or(v),
                );
            }
            "--lifetime-secs" => {
                let v = value?;
                lifetime = v
                    .parse()
                    .map_err(|_| anyhow::anyhow!("--lifetime-secs: not a number: {v}"))?;
            }
            other => anyhow::bail!("unknown argument {other}"),
        }
        i += 2;
    }
    azinit::util::logging::init(
        "[acme-mock] ",
        azinit::util::logging::level_from_env(),
        true,
    );
    if let Some(d) = &state {
        std::fs::create_dir_all(d)?;
    }
    let ca = Arc::new(TestCa::load_or_make(state.as_deref())?);
    let base = format!("http://{listen}");
    let m = Arc::new(mock(&base, ca, lifetime, Some(&zone), token.as_deref()));
    crate::this_computer_only("acme-mock --listen", &listen)?;
    let listener = tokio::net::TcpListener::bind(&listen).await?;
    log::info!(
        "mock ACME CA on {base} (directory {}, challenge zone {zone})",
        m.directory()
    );
    loop {
        let (stream, _) = listener.accept().await?;
        let m = m.clone();
        tokio::spawn(async move {
            let svc = hyper::service::service_fn(move |req: Request<Incoming>| {
                let m = m.clone();
                async move {
                    let method = req.method().to_string();
                    let path = req
                        .uri()
                        .path_and_query()
                        .map(|p| p.as_str().to_string())
                        .unwrap_or_default();
                    let headers: Vec<(String, String)> = req
                        .headers()
                        .iter()
                        .filter_map(|(k, v)| {
                            v.to_str()
                                .ok()
                                .map(|v| (k.as_str().to_string(), v.to_string()))
                        })
                        .collect();
                    let body = http_body_util::Limited::new(req.into_body(), MAX_BODY)
                        .collect()
                        .await
                        .map(|b| b.to_bytes().to_vec());
                    let reply = match body {
                        Ok(b) => m.handle(&method, &path, &headers, &b),
                        Err(_) => azlin_proto::acme::Reply {
                            status: 413,
                            headers: Vec::new(),
                            body: b"too large".to_vec(),
                        },
                    };
                    let mut b = Response::builder().status(reply.status);
                    for (k, v) in &reply.headers {
                        b = b.header(k, v);
                    }
                    let answer = b
                        .body(Full::new(Bytes::from(reply.body)))
                        .unwrap_or_else(|e| {
                            log::error!("acme-mock: an answer could not be built: {e}");
                            let mut r =
                                Response::new(Full::new(Bytes::from_static(b"internal error")));
                            *r.status_mut() = hyper::StatusCode::INTERNAL_SERVER_ERROR;
                            r
                        });
                    Ok::<_, std::convert::Infallible>(answer)
                }
            });
            if let Err(e) = hyper::server::conn::http1::Builder::new()
                .serve_connection(hyper_util::rt::TokioIo::new(stream), svc)
                .await
            {
                log::debug!("acme-mock: {e}");
            }
        });
    }
}
