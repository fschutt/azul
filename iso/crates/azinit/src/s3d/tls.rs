//! S3 over TLS. Each node has its own certificate for its own key, ordered by the token server's
//! cron (`tls_node_certs`, [`super::tls_node`]): it serves the names that certificate covers. The
//! shared certificate of before stays for the move: one per block, issued centrally (`azctl cert
//! issue`, ACME DNS-01) and stored in `tls_certs` with its key sealed to the block key, and one per
//! extra domain (the failover domain, `tls_domain_certs`), served by SNI. The node checks them on
//! every control poll and swaps them into the TLS listener's resolver, so the next handshake serves
//! the new certificate without a restart.
//!
//! A row is served only when it passes [`check`]: the key belongs to the certificate, the chain leads
//! to a trusted root (the public web PKI, plus node.toml's `[tls] extra_roots`), it covers the node's
//! own host name and its block's, and it has not expired. Anything else is refused once in the log
//! (an `azlin::tls` event) and the certificate served so far stays: a Turso writer cannot make the
//! node serve a certificate no client would accept.
//!
//! node.toml `[tls] plain_port` is the first boot's fallback: plain HTTP S3 on that port too, until
//! the first certificate is loaded ([`plain_allowed`]).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use azlin_proto::admin_doc::{CertStatus, TlsStatus};
use azlin_proto::control::{TlsCert, TlsDomainCert};
use azlin_proto::keys::BoxKey;
use azlin_proto::node_toml::Tls as TlsConfig;
use azlin_proto::units::Days;
use rustls::client::danger::ServerCertVerifier;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::RootCertStore;

use crate::util::http::host_of;

/// A certificate this close to its end is reported every day. That is a backstop: renewal happens
/// at two thirds of its life (`azctl cert renew`).
pub const EXPIRY_WARN_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(30 * 86_400);

/// What a node says about a certificate it serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpiryNotice {
    /// Fresh: nothing to say.
    Fine,
    /// Ends within [`EXPIRY_WARN_SECS`]: a `tls` warning a day.
    Soon { days: i64 },
    /// Expired and still served (clients refuse every handshake): a `tls_expired` error an hour,
    /// which the watcher pages on.
    Expired { days: i64 },
}

/// The notice for a certificate ending at `not_after`, at `now`.
pub fn expiry_notice(not_after: i64, now: i64) -> ExpiryNotice {
    let left = not_after.saturating_sub(now);
    if left <= 0 {
        ExpiryNotice::Expired {
            days: now.saturating_sub(not_after).div_euclid(86_400),
        }
    } else if left < EXPIRY_WARN_SECS.to_i64() {
        ExpiryNotice::Soon {
            days: left.div_euclid(86_400),
        }
    } else {
        ExpiryNotice::Fine
    }
}

/// A certificate that passed [`check`]: what the listener serves.
#[derive(Debug, Clone)]
pub struct Loaded {
    /// The chain and private key rustls serves.
    pub key: Arc<CertifiedKey>,
    /// The end-entity certificate's `notAfter` (unix seconds).
    pub not_after: i64,
    /// SHA-256 (hex) of the end-entity certificate (DER).
    pub fingerprint: String,
    /// The host names it was checked for.
    pub names: Vec<String>,
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// Checks a certificate chain (PEM, end entity first) and its private key (PEM, PKCS#8) before a
/// node serves them: the key belongs to the certificate, the chain leads to one of `roots`, every
/// one of `names` is covered, and it is valid at `now`.
pub fn check(
    chain_pem: &str,
    key_pem: &[u8],
    names: &[String],
    roots: &RootCertStore,
    now: i64,
) -> Result<Loaded, String> {
    let chain: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(chain_pem.as_bytes())
        .collect::<Result<_, _>>()
        .map_err(|e| format!("certificate PEM: {e:?}"))?;
    let end = chain
        .first()
        .cloned()
        .ok_or_else(|| "no certificate in the PEM".to_string())?;
    let key = PrivateKeyDer::from_pem_slice(key_pem).map_err(|e| format!("key PEM: {e:?}"))?;
    let provider = provider();
    let certified = CertifiedKey::from_der(chain.clone(), key, &provider)
        .map_err(|e| format!("the key is not the certificate's: {e}"))?;
    // `from_der` lets an undecidable comparison pass; a served key must be known to match
    certified
        .keys_match()
        .map_err(|e| format!("the key is not the certificate's: {e}"))?;
    if names.is_empty() {
        return Err("no host name to check the certificate for".into());
    }
    let verifier = rustls::client::WebPkiServerVerifier::builder_with_provider(
        Arc::new(roots.clone()),
        provider,
    )
    .build()
    .map_err(|e| format!("roots: {e}"))?;
    let at = UnixTime::since_unix_epoch(Duration::from_secs(now.max(0) as u64));
    for name in names {
        let server_name = ServerName::try_from(name.clone()).map_err(|e| format!("{name}: {e}"))?;
        verifier
            .verify_server_cert(&end, chain.get(1..).unwrap_or(&[]), &server_name, &[], at)
            .map_err(|e| format!("not valid for {name}: {e}"))?;
    }
    let not_after = not_after(&end).ok_or_else(|| "the certificate has no notAfter".to_string())?;
    Ok(Loaded {
        key: Arc::new(certified),
        not_after,
        fingerprint: fingerprint(&end),
        names: names.to_vec(),
    })
}

/// The roots a certificate from Turso may chain to: the public web PKI (webpki-roots) and
/// node.toml's `extra_roots` (PEM; an entry that does not parse is skipped and logged).
pub fn roots(extra_pem: &[String]) -> RootCertStore {
    let mut roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    for pem in extra_pem {
        let mut added = 0;
        for cert in CertificateDer::pem_slice_iter(pem.as_bytes()) {
            match cert
                .map_err(|e| format!("{e:?}"))
                .and_then(|c| roots.add(c).map_err(|e| e.to_string()))
            {
                Ok(()) => added += 1,
                Err(e) => log::warn!(target: "azlin::tls", "[tls] extra_roots: {e}"),
            }
        }
        if added == 0 {
            log::warn!(target: "azlin::tls", "[tls] extra_roots: an entry holds no certificate");
        }
    }
    roots
}

/// The host names a node's certificate must cover: the host of its own public URL (for clients
/// that fail over to it) and the host of its block's endpoint (the load balancer's name).
pub fn names_of(public_url: Option<&str>, endpoint: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for host in [public_url, endpoint]
        .into_iter()
        .flatten()
        .filter_map(host_of)
    {
        if !out.contains(&host) {
            out.push(host);
        }
    }
    out
}

/// `notAfter` of a DER certificate, unix seconds (UTCTime and GeneralizedTime).
pub fn not_after(der: &[u8]) -> Option<i64> {
    validity(der).map(|(_, after)| after)
}

/// `notBefore` and `notAfter` of a DER certificate, unix seconds (the token server reads them the
/// same way).
pub fn validity(der: &[u8]) -> Option<(i64, i64)> {
    azlin_proto::acme::x509::validity(der)
}

/// Whether the plain-HTTP port (`[tls] plain_port`) serves a connection now: always without TLS;
/// with TLS until the first certificate is loaded, and after it only with `plain_after_cert`.
pub fn plain_allowed(cfg: &TlsConfig, cert_loaded: bool) -> bool {
    !cfg.enabled || !cert_loaded || cfg.plain_after_cert
}

/// The most extra domains a node serves certificates for (the failover domain needs one), so a
/// Turso writer cannot grow the node's memory with rows.
pub const MAX_DOMAINS: usize = 8;

/// The listener's certificates: the block's (`tls_certs`) for every name, and one per extra domain
/// (`tls_domain_certs`) for a handshake whose SNI is in that domain. Each is replaced whole when a
/// poll brings a new row.
#[derive(Debug, Default)]
pub struct BlockCert {
    /// The block's certificate served now. None until the first row passed [`check`]; then the
    /// handshake fails, and the plain port may serve ([`plain_allowed`]).
    current: RwLock<Option<Loaded>>,
    /// The row (and names) judged last, so an unchanged row is not checked again on every poll.
    seen: Mutex<Option<String>>,
    /// Why the last row was refused (for `/admin/status`).
    refused: Mutex<Option<String>>,
    /// The extra domains' certificates, by domain (lower case).
    domains: RwLock<BTreeMap<String, Loaded>>,
    /// Per domain, the row judged last, so an unchanged row is not checked again on every poll.
    domains_seen: Mutex<BTreeMap<String, String>>,
    /// Per domain, why its last row was refused (for `/admin/status`).
    domains_refused: Mutex<BTreeMap<String, String>>,
    /// The node's own certificate (`tls_node_certs`), for the key on its data disk. None until one
    /// passed [`check`]; it serves the names it covers before any shared certificate.
    own: RwLock<Option<Loaded>>,
    /// The own chain, key and names judged last, so an unchanged row is not checked again.
    own_seen: Mutex<Option<String>>,
    /// Why the last own row was refused (for `/admin/status`).
    own_refused: Mutex<Option<String>>,
}

impl BlockCert {
    pub fn new() -> Arc<BlockCert> {
        Arc::new(BlockCert::default())
    }

    /// A poll's `tls_certs` row: its key unsealed with `block_key`, [`check`]ed, and served from the
    /// next handshake on. `Ok(true)`: a new certificate is served; `Ok(false)`: the row was judged
    /// before; `Err`: refused (only the first time for the same row), the served one stays.
    pub fn install(
        &self,
        row: &TlsCert,
        block_key: &BoxKey,
        names: &[String],
        roots: &RootCertStore,
        now: i64,
    ) -> Result<bool, String> {
        let judged = format!(
            "{}:{}:{}",
            fingerprint(row.cert_pem.as_bytes()),
            fingerprint(row.key_sealed.as_bytes()),
            names.join(",")
        );
        {
            let mut seen = self.seen.lock().unwrap_or_else(|p| p.into_inner());
            if seen.as_deref() == Some(judged.as_str()) {
                return Ok(false);
            }
            *seen = Some(judged);
        }
        let checked = block_key
            .unseal_b64(&row.key_sealed)
            .map_err(|e| format!("the key does not unseal with this block's key: {e}"))
            .and_then(|key| check(&row.cert_pem, &key, names, roots, now));
        let mut refused = self.refused.lock().unwrap_or_else(|p| p.into_inner());
        match checked {
            Ok(loaded) => {
                *self.current.write().unwrap_or_else(|p| p.into_inner()) = Some(loaded);
                *refused = None;
                Ok(true)
            }
            Err(e) => {
                *refused = Some(e.clone());
                Err(e)
            }
        }
    }

    /// A poll's `tls_domain_certs` row (the failover domain's certificate): like [`install`], but
    /// served to a handshake whose SNI is in `row.domain`. The block's certificate serves every
    /// other name.
    ///
    /// [`install`]: BlockCert::install
    pub fn install_domain(
        &self,
        row: &TlsDomainCert,
        block_key: &BoxKey,
        names: &[String],
        roots: &RootCertStore,
        now: i64,
    ) -> Result<bool, String> {
        let domain = row.domain.trim().trim_end_matches('.').to_ascii_lowercase();
        if !azlin_proto::control::valid_domain(&domain) {
            return Err(format!("{}: not a domain", row.domain));
        }
        let judged = format!(
            "{}:{}:{}",
            fingerprint(row.cert_pem.as_bytes()),
            fingerprint(row.key_sealed.as_bytes()),
            names.join(",")
        );
        {
            let mut seen = self.domains_seen.lock().unwrap_or_else(|p| p.into_inner());
            if seen.get(&domain).map(String::as_str) == Some(judged.as_str()) {
                return Ok(false);
            }
            if seen.len() >= MAX_DOMAINS && !seen.contains_key(&domain) {
                return Err(format!("{domain}: more than {MAX_DOMAINS} extra domains"));
            }
            seen.insert(domain.clone(), judged);
        }
        let checked = block_key
            .unseal_b64(&row.key_sealed)
            .map_err(|e| format!("the key does not unseal with this block's key: {e}"))
            .and_then(|key| check(&row.cert_pem, &key, names, roots, now));
        let mut refused = self
            .domains_refused
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        match checked {
            Ok(loaded) => {
                self.domains
                    .write()
                    .unwrap_or_else(|p| p.into_inner())
                    .insert(domain.clone(), loaded);
                refused.remove(&domain);
                Ok(true)
            }
            Err(e) => {
                refused.insert(domain, e.clone());
                Err(e)
            }
        }
    }

    /// Stops serving the extra domains `keep` does not name (their rows are gone).
    pub fn keep_domains(&self, keep: &[String]) {
        let keep: Vec<String> = keep
            .iter()
            .map(|d| d.trim().trim_end_matches('.').to_ascii_lowercase())
            .collect();
        let gone = |d: &String| !keep.contains(d);
        self.domains
            .write()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|d, _| !gone(d));
        self.domains_seen
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|d, _| !gone(d));
        self.domains_refused
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|d, _| !gone(d));
    }

    /// The node's own certificate from `tls_node_certs` with the key from its data disk:
    /// [`check`]ed and served from the next handshake on for the names it covers. A chain older
    /// than the one served (a writer putting back an earlier certificate of the same key) is not
    /// taken. `Ok(false)`: judged before.
    pub fn install_own(
        &self,
        chain_pem: &str,
        key_pem: &[u8],
        names: &[String],
        roots: &RootCertStore,
        now: i64,
    ) -> Result<bool, String> {
        let judged = format!(
            "{}:{}:{}",
            fingerprint(chain_pem.as_bytes()),
            fingerprint(key_pem),
            names.join(",")
        );
        {
            let mut seen = self.own_seen.lock().unwrap_or_else(|p| p.into_inner());
            if seen.as_deref() == Some(judged.as_str()) {
                return Ok(false);
            }
            *seen = Some(judged);
        }
        let checked = check(chain_pem, key_pem, names, roots, now).and_then(|loaded| {
            let own = self.own.read().unwrap_or_else(|p| p.into_inner());
            match own.as_ref() {
                Some(o) if o.not_after > loaded.not_after && o.not_after > now => Err(format!(
                    "the certificate ends before the one served ({} < {})",
                    azlin_proto::time::rfc3339(loaded.not_after),
                    azlin_proto::time::rfc3339(o.not_after)
                )),
                _ => Ok(loaded),
            }
        });
        let mut refused = self.own_refused.lock().unwrap_or_else(|p| p.into_inner());
        match checked {
            Ok(loaded) => {
                *self.own.write().unwrap_or_else(|p| p.into_inner()) = Some(loaded);
                *refused = None;
                Ok(true)
            }
            Err(e) => {
                *refused = Some(e.clone());
                Err(e)
            }
        }
    }

    /// The node's own certificate served now.
    pub fn own(&self) -> Option<Loaded> {
        self.own.read().unwrap_or_else(|p| p.into_inner()).clone()
    }

    /// The extra domains' certificates served now.
    pub fn loaded_domains(&self) -> Vec<(String, Loaded)> {
        self.domains
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|(d, l)| (d.clone(), l.clone()))
            .collect()
    }

    /// The certificate for a handshake's SNI: the node's own when it covers the name, else the
    /// extra domain's (the longest that holds the name), else the block's - also without SNI (a
    /// client dialling an address) - and the node's own when there is no shared one.
    pub fn pick(&self, sni: Option<&str>) -> Option<Arc<CertifiedKey>> {
        let own = self.own();
        if let Some(name) = sni {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            if let Some(o) = own.as_ref().filter(|o| o.names.contains(&name)) {
                return Some(o.key.clone());
            }
            let domains = self.domains.read().unwrap_or_else(|p| p.into_inner());
            let found = domains
                .iter()
                .filter(|(d, _)| name == **d || name.ends_with(&format!(".{d}")))
                .max_by_key(|(d, _)| d.len());
            if let Some((_, l)) = found {
                return Some(l.key.clone());
            }
        }
        self.current
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .map(|l| l.key.clone())
            .or_else(|| own.map(|o| o.key))
    }

    /// The certificate served now.
    pub fn loaded(&self) -> Option<Loaded> {
        self.current
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// `/admin/status` `tls`: whether a certificate is served, until when, its fingerprint, and why
    /// the last row was refused (node.toml's `enabled` and `plain_port` are the node's to fill).
    pub fn status(&self, now: i64) -> TlsStatus {
        let refused = self
            .refused
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let one = |l: Option<&Loaded>, refused: Option<String>| match l {
            Some(l) => CertStatus {
                loaded: true,
                expired: Some(l.not_after <= now),
                not_after: Some(l.not_after),
                // an expired certificate has 0 days left (`expired` says so, `not_after` since when)
                expires_in_days: Days::from_i64((l.not_after - now).div_euclid(86_400).max(0)),
                fingerprint: Some(l.fingerprint.clone()),
                names: Some(l.names.clone()),
                refused,
            },
            None => CertStatus {
                loaded: false,
                refused,
                ..CertStatus::default()
            },
        };
        let block = one(self.loaded().as_ref(), refused);
        let loaded = self.loaded_domains();
        let refused = self
            .domains_refused
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let mut domains = std::collections::BTreeMap::new();
        for d in loaded.iter().map(|(d, _)| d).chain(refused.keys()) {
            let l = loaded.iter().find(|(x, _)| x == d).map(|(_, l)| l);
            domains.insert(d.clone(), one(l, refused.get(d).cloned()));
        }
        let own = {
            let own_refused = self
                .own_refused
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            one(self.own().as_ref(), own_refused)
        };
        TlsStatus {
            loaded: block.loaded,
            expired: block.expired,
            not_after: block.not_after,
            expires_in_days: block.expires_in_days,
            fingerprint: block.fingerprint,
            names: block.names,
            refused: block.refused,
            domains,
            own,
            enabled: false,
            plain_port: None,
        }
    }
}

impl ResolvesServerCert for BlockCert {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        self.pick(hello.server_name())
    }
}

/// The S3 listener's TLS configuration: the certificate from `certs` at every handshake (none
/// loaded: the handshake fails), HTTP/1.1 as on the plain port.
// the protocol versions are aws-lc-rs's own defaults: this cannot fail, and the listener has
// nothing to serve without it
#[allow(clippy::expect_used)]
pub fn server_config(certs: Arc<BlockCert>) -> Arc<rustls::ServerConfig> {
    let mut cfg = rustls::ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .expect("aws-lc-rs supports the default protocol versions")
        .with_no_client_auth()
        .with_cert_resolver(certs);
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Arc::new(cfg)
}

/// SHA-256 (hex).
fn fingerprint(bytes: &[u8]) -> String {
    azlin_proto::hex(&azlin_proto::sha256(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::ServerName;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A test CA.
    struct Ca {
        /// Signs the leaves.
        issuer: rcgen::Issuer<'static, rcgen::KeyPair>,
        /// The CA certificate, for the roots.
        der: CertificateDer<'static>,
    }

    fn ca(name: &str) -> Ca {
        let key = rcgen::KeyPair::generate().unwrap();
        let mut p = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        p.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        p.distinguished_name.push(rcgen::DnType::CommonName, name);
        let cert = p.self_signed(&key).unwrap();
        Ca {
            der: cert.der().clone(),
            issuer: rcgen::Issuer::new(p, key),
        }
    }

    /// A certificate signed by a test CA.
    struct Leaf {
        /// The certificate, PEM, as a `tls_certs` row holds it.
        cert_pem: String,
        /// Its private key, PEM.
        key_pem: String,
        /// The certificate, DER, to compare with what a handshake presents.
        der: CertificateDer<'static>,
    }

    fn leaf(ca: &Ca, names: &[&str], not_after: time::OffsetDateTime) -> Leaf {
        let key = rcgen::KeyPair::generate().unwrap();
        let sans: Vec<String> = names.iter().map(|s| s.to_string()).collect();
        let mut p = rcgen::CertificateParams::new(sans).unwrap();
        p.not_after = not_after;
        let cert = p.signed_by(&key, &ca.issuer).unwrap();
        Leaf {
            cert_pem: cert.pem(),
            key_pem: key.serialize_pem(),
            der: cert.der().clone(),
        }
    }

    fn later() -> time::OffsetDateTime {
        rcgen::date_time_ymd(2049, 12, 31)
    }

    fn roots_of(ca: &Ca) -> RootCertStore {
        let mut r = RootCertStore::empty();
        r.add(ca.der.clone()).unwrap();
        r
    }

    fn names() -> Vec<String> {
        vec!["n1.s3.test".to_string(), "b1.s3.test".to_string()]
    }

    fn row(block_key: &BoxKey, l: &Leaf) -> TlsCert {
        let sealed = azlin_proto::keys::seal_to_b64(&block_key.public_b64(), l.key_pem.as_bytes());
        TlsCert {
            block_id: 1,
            cert_pem: l.cert_pem.clone(),
            key_sealed: sealed.unwrap(),
            not_after: 2_524_521_600,
        }
    }

    fn now() -> i64 {
        crate::util::now()
    }

    /// One TLS handshake against `cfg` over an in-memory pipe, trusting `ca`: the certificate the
    /// server presented.
    async fn handshake(
        cfg: Arc<rustls::ServerConfig>,
        ca: &Ca,
        host: &str,
    ) -> CertificateDer<'static> {
        let mut client_roots = RootCertStore::empty();
        client_roots.add(ca.der.clone()).unwrap();
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let client = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(client_roots)
            .with_no_client_auth();
        let connector = tokio_rustls::TlsConnector::from(Arc::new(client));
        let acceptor = tokio_rustls::TlsAcceptor::from(cfg);
        let (c, s) = tokio::io::duplex(64 * 1024);
        let server = async move {
            let mut tls = acceptor.accept(s).await.unwrap();
            tls.write_all(b"ok").await.unwrap();
            tls.shutdown().await.ok();
        };
        let name = ServerName::try_from(host.to_string()).unwrap();
        let client = async move {
            let mut tls = connector.connect(name, c).await.unwrap();
            let mut buf = [0u8; 2];
            tls.read_exact(&mut buf).await.unwrap();
            assert_eq!(&buf, b"ok");
            let (_, conn) = tls.get_ref();
            conn.peer_certificates().unwrap()[0].clone().into_owned()
        };
        let ((), presented) = tokio::join!(server, client);
        presented
    }

    #[tokio::test]
    async fn the_node_serves_the_tls_certs_row_and_after_a_poll_the_next_one_without_restart() {
        let ca = ca("azlin test CA");
        let roots = roots_of(&ca);
        let block_key = BoxKey::generate();
        let first = leaf(&ca, &["*.s3.test", "s3.test"], later());
        let second = leaf(&ca, &["*.s3.test", "s3.test"], later());
        let certs = BlockCert::new();
        assert!(
            certs.loaded().is_none(),
            "nothing served before the first poll"
        );
        let cfg = server_config(certs.clone());
        let installed = certs.install(
            &row(&block_key, &first),
            &block_key,
            &names(),
            &roots,
            now(),
        );
        assert_eq!(installed, Ok(true));
        assert_eq!(handshake(cfg.clone(), &ca, "n1.s3.test").await, first.der);
        assert_eq!(handshake(cfg.clone(), &ca, "b1.s3.test").await, first.der);
        // the next poll brings the renewed certificate: the same listener serves it at once
        // (one row: sealing is randomised, and a poll re-reads the stored sealed key as it is)
        let second_row = row(&block_key, &second);
        let installed = certs.install(&second_row, &block_key, &names(), &roots, now());
        assert_eq!(installed, Ok(true));
        assert_eq!(handshake(cfg.clone(), &ca, "n1.s3.test").await, second.der);
        // the same row again is not judged again
        let again = certs.install(&second_row, &block_key, &names(), &roots, now());
        assert_eq!(again, Ok(false));
        let loaded = certs.loaded().unwrap();
        assert_eq!(loaded.not_after, 2_524_521_600);
        assert_eq!(
            loaded.fingerprint,
            azlin_proto::hex(&azlin_proto::sha256(&second.der))
        );
        assert!(certs.status(now()).loaded);
    }

    #[tokio::test]
    async fn a_node_serves_its_own_certificate_for_its_names_and_the_shared_one_for_others() {
        let ca = ca("azlin test CA");
        let roots = roots_of(&ca);
        let block_key = BoxKey::generate();
        let shared = leaf(&ca, &["*.s3.test", "s3.test"], later());
        let own = leaf(&ca, &["n1.s3.test", "b1.s3.test"], later());
        let certs = BlockCert::new();
        let cfg = server_config(certs.clone());
        let row = row(&block_key, &shared);
        assert_eq!(
            certs.install(&row, &block_key, &names(), &roots, now()),
            Ok(true)
        );
        let installed = certs.install_own(
            &own.cert_pem,
            own.key_pem.as_bytes(),
            &names(),
            &roots,
            now(),
        );
        assert_eq!(installed, Ok(true));
        assert_eq!(handshake(cfg.clone(), &ca, "n1.s3.test").await, own.der);
        assert_eq!(handshake(cfg.clone(), &ca, "b1.s3.test").await, own.der);
        assert_eq!(
            handshake(cfg.clone(), &ca, "n2.s3.test").await,
            shared.der,
            "a name its own does not cover: the shared one"
        );
        assert!(certs.status(now()).own.loaded);
    }

    #[tokio::test]
    async fn without_the_shared_certificate_the_nodes_own_serves_every_handshake() {
        let ca = ca("azlin test CA");
        let roots = roots_of(&ca);
        let own = leaf(&ca, &["n1.s3.test", "b1.s3.test"], later());
        let certs = BlockCert::new();
        let cfg = server_config(certs.clone());
        let installed = certs.install_own(
            &own.cert_pem,
            own.key_pem.as_bytes(),
            &names(),
            &roots,
            now(),
        );
        assert_eq!(installed, Ok(true));
        assert!(certs.loaded().is_none(), "no shared certificate");
        assert_eq!(handshake(cfg.clone(), &ca, "n1.s3.test").await, own.der);
    }

    #[test]
    fn an_own_certificate_for_another_key_other_names_or_older_than_the_served_one_is_not_taken() {
        let ca = ca("azlin test CA");
        let roots = roots_of(&ca);
        let certs = BlockCert::new();
        let own = leaf(&ca, &["n1.s3.test", "b1.s3.test"], later());
        let other = leaf(&ca, &["n1.s3.test", "b1.s3.test"], later());
        // the chain of one key with the key of another: a writer cannot make the node serve it
        let err = certs
            .install_own(
                &own.cert_pem,
                other.key_pem.as_bytes(),
                &names(),
                &roots,
                now(),
            )
            .unwrap_err();
        assert!(err.contains("key"), "{err}");
        let elsewhere = leaf(&ca, &["n2.s3.test"], later());
        assert!(certs
            .install_own(
                &elsewhere.cert_pem,
                elsewhere.key_pem.as_bytes(),
                &names(),
                &roots,
                now()
            )
            .is_err());
        assert_eq!(
            certs.install_own(
                &own.cert_pem,
                own.key_pem.as_bytes(),
                &names(),
                &roots,
                now()
            ),
            Ok(true)
        );
        // an older certificate of the same key put back: the newer one stays
        let older = {
            let key = rcgen::KeyPair::from_pem(&own.key_pem).unwrap();
            let sans = names();
            let mut p = rcgen::CertificateParams::new(sans).unwrap();
            p.not_after = rcgen::date_time_ymd(2040, 1, 1);
            p.signed_by(&key, &ca.issuer).unwrap().pem()
        };
        let served = certs.own().unwrap().not_after;
        let put_back = certs.install_own(&older, own.key_pem.as_bytes(), &names(), &roots, now());
        assert!(put_back.is_err(), "{put_back:?}");
        assert_eq!(certs.own().unwrap().not_after, served);
        assert!(certs.status(now()).own.refused.is_some());
    }

    #[test]
    fn a_node_warns_a_month_before_the_end_and_alerts_while_it_serves_an_expired_certificate() {
        let day = 86_400;
        let end = 2_000_000_000;
        assert_eq!(
            EXPIRY_WARN_SECS.to_i64(),
            30 * day,
            "a month: two renewal attempts fit"
        );
        assert_eq!(expiry_notice(end, end - 31 * day), ExpiryNotice::Fine);
        assert_eq!(
            expiry_notice(end, end - 29 * day - 1),
            ExpiryNotice::Soon { days: 29 }
        );
        assert_eq!(expiry_notice(end, end - 1), ExpiryNotice::Soon { days: 0 });
        assert_eq!(
            expiry_notice(end, end),
            ExpiryNotice::Expired { days: 0 },
            "at notAfter clients refuse it"
        );
        assert_eq!(
            expiry_notice(end, end + 3 * day + 5),
            ExpiryNotice::Expired { days: 3 }
        );
    }

    #[tokio::test]
    async fn a_handshake_for_the_failover_domain_gets_its_certificate_and_every_other_the_block_s()
    {
        let ca = ca("azlin test CA");
        let roots = roots_of(&ca);
        let block_key = BoxKey::generate();
        let block = leaf(&ca, &["*.s3.test", "s3.test"], later());
        let failover = leaf(&ca, &["*.failover.test", "failover.test"], later());
        let certs = BlockCert::new();
        let cfg = server_config(certs.clone());
        let ok = certs.install(
            &row(&block_key, &block),
            &block_key,
            &names(),
            &roots,
            now(),
        );
        assert_eq!(ok, Ok(true));
        let base = row(&block_key, &failover);
        let domain_row = TlsDomainCert {
            block_id: 1,
            domain: "failover.test".into(),
            cert_pem: base.cert_pem,
            key_sealed: base.key_sealed,
            not_after: base.not_after,
        };
        let ok = certs.install_domain(
            &domain_row,
            &block_key,
            &["n1.failover.test".to_string()],
            &roots,
            now(),
        );
        assert_eq!(ok, Ok(true));
        assert_eq!(
            handshake(cfg.clone(), &ca, "n1.failover.test").await,
            failover.der,
            "SNI in the failover domain: its certificate"
        );
        assert_eq!(handshake(cfg.clone(), &ca, "n1.s3.test").await, block.der);
        assert_eq!(handshake(cfg.clone(), &ca, "b1.s3.test").await, block.der);
        assert!(certs
            .status(now())
            .domains
            .get("failover.test")
            .is_some_and(|d| d.loaded));
        // a failover certificate that does not cover the node's name there is refused
        let wrong = leaf(&ca, &["*.elsewhere.test"], later());
        let base = row(&block_key, &wrong);
        let wrong_row = TlsDomainCert {
            cert_pem: base.cert_pem,
            key_sealed: base.key_sealed,
            ..domain_row.clone()
        };
        let refused = certs.install_domain(
            &wrong_row,
            &block_key,
            &["n1.failover.test".to_string()],
            &roots,
            now(),
        );
        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(
            handshake(cfg.clone(), &ca, "n1.failover.test").await,
            failover.der,
            "the one served so far stays"
        );
    }

    #[tokio::test]
    async fn a_certificate_for_other_names_untrusted_or_expired_is_refused_the_old_one_stays() {
        let trusted = ca("azlin test CA");
        let roots = roots_of(&trusted);
        let block_key = BoxKey::generate();
        let good = leaf(&trusted, &["*.s3.test", "s3.test"], later());
        let certs = BlockCert::new();
        let cfg = server_config(certs.clone());
        let ok = certs.install(&row(&block_key, &good), &block_key, &names(), &roots, now());
        assert_eq!(ok, Ok(true));
        let other_names = leaf(&trusted, &["*.elsewhere.test"], later());
        let mallory = ca("a CA nobody trusts");
        let untrusted = leaf(&mallory, &["*.s3.test", "s3.test"], later());
        let expired = leaf(
            &trusted,
            &["*.s3.test", "s3.test"],
            rcgen::date_time_ymd(2020, 1, 1),
        );
        for bad in [&other_names, &untrusted, &expired] {
            let r = certs.install(&row(&block_key, bad), &block_key, &names(), &roots, now());
            assert!(r.is_err(), "refused: {r:?}");
            assert_eq!(
                handshake(cfg.clone(), &trusted, "n1.s3.test").await,
                good.der,
                "the served one stays"
            );
        }
        let st = certs.status(now());
        assert!(
            st.refused.is_some(),
            "the last refusal is in the status: {st:?}"
        );
        assert_eq!(
            certs.loaded().unwrap().fingerprint,
            azlin_proto::hex(&azlin_proto::sha256(&good.der))
        );
    }

    #[test]
    fn a_key_that_is_not_the_certificates_or_not_sealed_to_this_block_is_refused() {
        let ca = ca("azlin test CA");
        let roots = roots_of(&ca);
        let block_key = BoxKey::generate();
        let a = leaf(&ca, &["*.s3.test", "s3.test"], later());
        let b = leaf(&ca, &["*.s3.test", "s3.test"], later());
        let mut swapped = row(&block_key, &a);
        swapped.key_sealed = row(&block_key, &b).key_sealed;
        let certs = BlockCert::new();
        assert!(certs
            .install(&swapped, &block_key, &names(), &roots, now())
            .is_err());
        let other_block = BoxKey::generate();
        let foreign = row(&other_block, &a);
        assert!(certs
            .install(&foreign, &block_key, &names(), &roots, now())
            .is_err());
        assert!(certs.loaded().is_none());
        assert!(check(&a.cert_pem, b.key_pem.as_bytes(), &names(), &roots, now()).is_err());
        assert!(check(&a.cert_pem, a.key_pem.as_bytes(), &names(), &roots, now()).is_ok());
    }

    #[test]
    fn the_public_roots_are_trusted_and_an_extra_root_is_added() {
        let public = roots(&[]);
        assert!(public.len() > 100, "webpki-roots: {}", public.len());
        let ca = ca("azlin test CA");
        let ca_pem = pem_of(&ca.der);
        let with_extra = roots(&[ca_pem, "not a certificate".to_string()]);
        assert_eq!(
            with_extra.len(),
            public.len() + 1,
            "the broken entry is skipped"
        );
        let l = leaf(&ca, &["*.s3.test", "s3.test"], later());
        assert!(check(
            &l.cert_pem,
            l.key_pem.as_bytes(),
            &names(),
            &with_extra,
            now()
        )
        .is_ok());
        assert!(check(&l.cert_pem, l.key_pem.as_bytes(), &names(), &public, now()).is_err());
    }

    fn pem_of(der: &CertificateDer<'_>) -> String {
        use base64::Engine;
        let b64 = base64::engine::general_purpose::STANDARD.encode(der.as_ref());
        let lines: Vec<&str> = b64
            .as_bytes()
            .chunks(64)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect();
        format!(
            "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
            lines.join("\n")
        )
    }

    #[test]
    fn the_names_are_the_nodes_host_and_its_blocks_host() {
        assert_eq!(
            names_of(
                Some("https://n1.s3-trial.azlin.io"),
                Some("https://b1.s3-trial.azlin.io")
            ),
            vec![
                "n1.s3-trial.azlin.io".to_string(),
                "b1.s3-trial.azlin.io".to_string()
            ]
        );
        assert_eq!(
            names_of(Some("https://n1.s3.test:443/"), None),
            vec!["n1.s3.test".to_string()]
        );
        assert_eq!(
            names_of(Some("https://b1.s3.test"), Some("https://b1.s3.test")),
            vec!["b1.s3.test".to_string()],
            "once"
        );
        assert!(names_of(None, None).is_empty());
    }

    #[test]
    fn not_after_is_read_from_the_certificate_in_both_time_formats() {
        let ca = ca("azlin test CA");
        let utc_time = leaf(&ca, &["a.s3.test"], rcgen::date_time_ymd(2031, 5, 17));
        assert_eq!(not_after(&utc_time.der), Some(1_936_742_400));
        let generalized = leaf(&ca, &["a.s3.test"], rcgen::date_time_ymd(2050, 1, 2));
        assert_eq!(not_after(&generalized.der), Some(2_524_694_400));
        let (before, after) = validity(&generalized.der).unwrap();
        assert_eq!(after, 2_524_694_400);
        assert!(before < after, "rcgen's default notBefore is in the past");
        assert_eq!(not_after(b"not a certificate"), None);
    }

    #[test]
    fn the_plain_port_serves_until_the_first_certificate_and_after_it_only_when_configured() {
        let off = TlsConfig::default();
        assert!(
            plain_allowed(&off, false) && plain_allowed(&off, true),
            "no TLS: always"
        );
        let on = TlsConfig {
            enabled: true,
            plain_port: Some(9000),
            ..Default::default()
        };
        assert!(
            plain_allowed(&on, false),
            "the first boot, before `azctl cert issue`"
        );
        assert!(
            !plain_allowed(&on, true),
            "TLS works: the plain port closes"
        );
        let both = TlsConfig {
            plain_after_cert: true,
            ..on
        };
        assert!(plain_allowed(&both, true));
    }
}
