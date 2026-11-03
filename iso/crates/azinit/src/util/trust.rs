//! Which certificate authorities an outbound TLS connection trusts.
//!
//! The public web PKI is about 150 roots, and any one of them can issue a certificate for any
//! name. Where the far end is known, a connection trusts only the roots that far end uses: the
//! control plane and Turso's Platform API (Amazon), the ACME CA and iroh's relays (Let's Encrypt),
//! the off-site copy (DigiCert, unless node.toml names its CA) and the default encrypted DNS fallback (Quad9 and
//! Cloudflare: DigiCert and SSL.com). The rest keep the public set: far ends the operator chooses
//! (an S3 provider, a release mirror, a DNS server), and downloads whose content is checked by
//! signature or hash anyway. The pinned roots are compiled in from `iso/crates/azinit/roots/`.

use std::sync::Mutex;

use rustls::pki_types::{pem::PemObject, CertificateDer};
use rustls::RootCertStore;

/// A far end whose roots are pinned, for the `tls_pin` event a refusal raises (ENTERPRISE27 n08):
/// a CA change there breaks the connection on purpose, and the event says why and what overrides
/// the pins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pinned {
    /// Turso (the control plane and its Platform API): Amazon's roots, or node.toml
    /// `[tls] control_roots`.
    ControlPlane,
    /// The default encrypted DNS fallback (Quad9 and Cloudflare over DoT and DoH).
    PublicDns,
}

impl Pinned {
    /// What a refusal means and how an operator gets past it.
    pub fn why(self) -> &'static str {
        match self {
            Pinned::ControlPlane => "the control plane's certificate chains to none of the roots pinned for it (Amazon Root CA 1-4 and Starfield G2, or node.toml [tls] control_roots): Turso may have moved to another CA. node.toml [tls] control_roots names the new root (RUNBOOKS.md \"The control plane's certificate is refused\")",
            Pinned::PublicDns => "the encrypted DNS fallback's certificate (Quad9 or Cloudflare) chains to none of the roots pinned for it (DigiCert, SSL.com): its DoT and DoH are off, the plain fallback still answers. node.toml dns_fallback names other servers",
        }
    }
}

/// Whether an error is a certificate that chains to none of the trusted roots: rustls's
/// `UnknownIssuer`, found by its type in the error's source chain (C14, K6), never by the text
/// of its message. An `io::Error` hides the error it wraps from `source()` (it hands out that
/// error's own source), so each one is looked into with `get_ref`.
pub fn refused_by_pin(e: &(dyn std::error::Error + 'static)) -> bool {
    let unknown_issuer = |x: &(dyn std::error::Error + 'static)| {
        matches!(
            x.downcast_ref::<rustls::Error>(),
            Some(rustls::Error::InvalidCertificate(
                rustls::CertificateError::UnknownIssuer
            ))
        )
    };
    let mut next = Some(e);
    while let Some(x) = next {
        if unknown_issuer(x) {
            return true;
        }
        if let Some(inner) = x
            .downcast_ref::<std::io::Error>()
            .and_then(|io| io.get_ref())
        {
            if refused_by_pin(inner) {
                return true;
            }
        }
        next = x.source();
    }
    false
}

/// The `tls_pin` events: at most one an hour per far end, so a node that retries every few
/// seconds does not flood `node_events`.
pub struct PinReports {
    /// When each far end's last line was logged.
    last: Mutex<Vec<(Pinned, i64)>>,
}

/// How often one far end's refusal is logged again.
pub const PIN_REPORT_SECS: azlin_proto::units::Secs = azlin_proto::units::Secs::new(3600);

impl PinReports {
    pub const fn new() -> PinReports {
        PinReports {
            last: Mutex::new(Vec::new()),
        }
    }

    /// The line to log for a refusal by `end` at `now`, when one is due.
    pub fn report(
        &self,
        end: Pinned,
        now: azlin_proto::units::UnixSecs<azlin_proto::units::NodeClock>,
    ) -> Option<String> {
        let now = now.get();
        let mut last = self.last.lock().unwrap_or_else(|p| p.into_inner());
        match last.iter_mut().find(|(e, _)| *e == end) {
            Some((_, at)) if now.saturating_sub(*at) < PIN_REPORT_SECS.to_i64() => return None,
            Some((_, at)) => *at = now,
            None => last.push((end, now)),
        }
        Some(end.why().to_string())
    }

    /// When `end`'s last refusal was logged.
    pub fn last(&self, end: Pinned) -> Option<i64> {
        let last = self.last.lock().unwrap_or_else(|p| p.into_inner());
        last.iter().find(|(e, _)| *e == end).map(|(_, t)| *t)
    }
}

impl Default for PinReports {
    fn default() -> PinReports {
        PinReports::new()
    }
}

/// The process's pin refusals.
pub static PIN_REPORTS: PinReports = PinReports::new();

/// Logs a refusal by `end` as an error event of kind `tls_pin`, at most once an hour.
pub fn pin_refused(end: Pinned) {
    if let Some(line) =
        PIN_REPORTS.report(end, azlin_proto::units::UnixSecs::new(crate::util::now()))
    {
        log::error!(target: "azlin::tls_pin", "{line}");
    }
}

/// A rustls verifier for a pinned far end that reports a certificate under none of its roots
/// ([`pin_refused`]) and otherwise checks as webpki does.
#[derive(Debug)]
pub struct PinReporting {
    pub end: Pinned,
    pub inner: std::sync::Arc<dyn rustls::client::danger::ServerCertVerifier>,
}

impl rustls::client::danger::ServerCertVerifier for PinReporting {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &rustls::pki_types::ServerName<'_>,
        ocsp: &[u8],
        now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        let checked =
            self.inner
                .verify_server_cert(end_entity, intermediates, server_name, ocsp, now);
        if let Err(rustls::Error::InvalidCertificate(rustls::CertificateError::UnknownIssuer)) =
            &checked
        {
            pin_refused(self.end);
        }
        checked
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls12_signature(message, cert, dss)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        self.inner.verify_tls13_signature(message, cert, dss)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.inner.supported_verify_schemes()
    }
}

/// The roots one kind of connection trusts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustPolicy {
    /// The public web PKI (webpki-roots), for far ends we do not know in advance.
    WebPki,
    /// Only these roots: the far end is known and so is its CA.
    Pinned(Vec<CertificateDer<'static>>),
    /// The public web PKI and these roots (a test CA, Let's Encrypt's staging root).
    WebPkiPlus(Vec<CertificateDer<'static>>),
}

/// The control plane's roots: Amazon Root CA 1 to 4 and Starfield Services Root G2, which
/// cross-signs them. Turso's certificate chains to Amazon Root CA 1 today; AWS moves among these
/// five, so all are pinned and a routine rotation does not break the nodes.
const CONTROL_PLANE_PEMS: [&str; 5] = [
    include_str!("../../roots/AmazonRootCA1.pem"),
    include_str!("../../roots/AmazonRootCA2.pem"),
    include_str!("../../roots/AmazonRootCA3.pem"),
    include_str!("../../roots/AmazonRootCA4.pem"),
    include_str!("../../roots/SFSRootCAG2.pem"),
];

/// Let's Encrypt's roots of both generations, for iroh's relays and n0's DNS: the Gen Y roots
/// (YE, YR) anchor the newer chains, X1 and X2 the cross-signed ones served today.
const RELAY_PEMS: [&str; 4] = [
    include_str!("../../roots/ISRGRootX1.pem"),
    include_str!("../../roots/ISRGRootX2.pem"),
    include_str!("../../roots/ISRGRootYE.pem"),
    include_str!("../../roots/ISRGRootYR.pem"),
];

/// Let's Encrypt's roots, for the ACME API (production and staging serve under them).
const ACME_PEMS: [&str; 2] = [
    include_str!("../../roots/ISRGRootX1.pem"),
    include_str!("../../roots/ISRGRootX2.pem"),
];

/// DigiCert's current roots, for the off-site copy: a WebDAV target served under DigiCert chains
/// to Global Root G2 (via Thawte TLS RSA CA G1). G3 and the two G5 roots are the ones DigiCert
/// issues under next, so a reissue at the target's provider does not stop the copy.
const OFFSITE_PEMS: [&str; 4] = [
    include_str!("../../roots/DigiCertGlobalRootG2.pem"),
    include_str!("../../roots/DigiCertGlobalRootG3.pem"),
    include_str!("../../roots/DigiCertTLSRSA4096RootG5.pem"),
    include_str!("../../roots/DigiCertTLSECCP384RootG5.pem"),
];

/// The default encrypted DNS fallback's roots: Quad9 is served under DigiCert Global Root G3,
/// Cloudflare under SSL.com Root Certification Authority ECC. Each CA's current roots are pinned.
const PUBLIC_DNS_PEMS: [&str; 8] = [
    include_str!("../../roots/DigiCertGlobalRootG2.pem"),
    include_str!("../../roots/DigiCertGlobalRootG3.pem"),
    include_str!("../../roots/DigiCertTLSRSA4096RootG5.pem"),
    include_str!("../../roots/DigiCertTLSECCP384RootG5.pem"),
    include_str!("../../roots/SSLcomRootCAECC.pem"),
    include_str!("../../roots/SSLcomRootCARSA.pem"),
    include_str!("../../roots/SSLcomTLSECCRootCA2022.pem"),
    include_str!("../../roots/SSLcomTLSRSARootCA2022.pem"),
];

/// Every certificate in `pems` (PEM text); an entry that does not parse is an error naming it.
pub fn certs_of(pems: &[&str]) -> Result<Vec<CertificateDer<'static>>, String> {
    let mut out = Vec::new();
    for (i, pem) in pems.iter().enumerate() {
        let before = out.len();
        for cert in CertificateDer::pem_slice_iter(pem.as_bytes()) {
            out.push(cert.map_err(|e| format!("root {i}: {e:?}"))?);
        }
        if out.len() == before {
            return Err(format!("root {i}: no certificate in it"));
        }
    }
    Ok(out)
}

impl TrustPolicy {
    /// The control plane's: [`CONTROL_PLANE_PEMS`], or `override_pems` when node.toml (or
    /// azctl's config) names the CA of a self-hosted libSQL.
    pub fn control_plane(override_pems: &[String]) -> Result<TrustPolicy, String> {
        if override_pems.is_empty() {
            return certs_of(&CONTROL_PLANE_PEMS).map(TrustPolicy::Pinned);
        }
        let pems: Vec<&str> = override_pems.iter().map(String::as_str).collect();
        certs_of(&pems).map(TrustPolicy::Pinned)
    }

    /// The ACME CA's: Let's Encrypt's roots.
    pub fn acme() -> Result<TrustPolicy, String> {
        certs_of(&ACME_PEMS).map(TrustPolicy::Pinned)
    }

    /// The iroh relays' and n0's DNS (pkarr) servers'.
    /// node.toml `[iroh] relay_roots` replaces them for a block that runs its own relay.
    pub fn relays(override_pems: &[String]) -> Result<TrustPolicy, String> {
        if override_pems.is_empty() {
            return certs_of(&RELAY_PEMS).map(TrustPolicy::Pinned);
        }
        let pems: Vec<&str> = override_pems.iter().map(String::as_str).collect();
        certs_of(&pems).map(TrustPolicy::Pinned)
    }

    /// The off-site copy's: [`OFFSITE_PEMS`], or `override_pems` when node.toml `[offsite] roots`
    /// names the CA of a target served under another CA.
    pub fn offsite(override_pems: &[String]) -> Result<TrustPolicy, String> {
        if override_pems.is_empty() {
            return certs_of(&OFFSITE_PEMS).map(TrustPolicy::Pinned);
        }
        let pems: Vec<&str> = override_pems.iter().map(String::as_str).collect();
        certs_of(&pems).map(TrustPolicy::Pinned)
    }

    /// The default encrypted DNS fallback's (Quad9 and Cloudflare): [`PUBLIC_DNS_PEMS`].
    pub fn public_dns() -> Result<TrustPolicy, String> {
        certs_of(&PUBLIC_DNS_PEMS).map(TrustPolicy::Pinned)
    }

    /// The certificates a pinned or extended policy names (none for the public set).
    pub fn certs(&self) -> &[CertificateDer<'static>] {
        match self {
            TrustPolicy::WebPki => &[],
            TrustPolicy::Pinned(c) | TrustPolicy::WebPkiPlus(c) => c,
        }
    }
}

/// The root store for `policy`. A pinned store starts empty: nothing of the public set is in it.
pub fn roots_for(policy: &TrustPolicy) -> RootCertStore {
    let (mut roots, extra) = match policy {
        TrustPolicy::WebPki => (public_roots(), [].as_slice()),
        TrustPolicy::Pinned(certs) => (RootCertStore::empty(), certs.as_slice()),
        TrustPolicy::WebPkiPlus(certs) => (public_roots(), certs.as_slice()),
    };
    for c in extra {
        if let Err(e) = roots.add(c.clone()) {
            log::warn!(target: "azlin::tls", "a trusted root does not load: {e}");
        }
    }
    roots
}

fn public_roots() -> RootCertStore {
    RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    }
}

/// `b` trusting what `policy` says. Pinned: reqwest's bundled public roots are switched off and
/// only the pinned ones added, so a certificate from any other CA fails the handshake.
pub fn apply(b: reqwest::ClientBuilder, policy: &TrustPolicy) -> reqwest::ClientBuilder {
    let (b, extra) = match policy {
        TrustPolicy::WebPki => return b,
        TrustPolicy::Pinned(certs) => (b.tls_built_in_root_certs(false), certs.as_slice()),
        TrustPolicy::WebPkiPlus(certs) => (b, certs.as_slice()),
    };
    extra
        .iter()
        .fold(b, |b, c| match reqwest::Certificate::from_der(c.as_ref()) {
            Ok(cert) => b.add_root_certificate(cert),
            Err(e) => {
                log::warn!(target: "azlin::tls", "a trusted root does not load: {e}");
                b
            }
        })
}

/// The control plane's policy, or one that trusts nothing when the roots do not load (a broken
/// override): the connection then fails and says so, it never falls back to the public set.
pub fn control_plane_or_none(override_pems: &[String]) -> TrustPolicy {
    TrustPolicy::control_plane(override_pems).unwrap_or_else(|e| {
        log::error!(target: "azlin::tls", "the control plane's trusted roots do not load ({e}): no connection to it is trusted");
        TrustPolicy::Pinned(Vec::new())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A throwaway CA.
    struct Ca {
        /// Signs the server's certificate.
        issuer: rcgen::Issuer<'static, rcgen::KeyPair>,
        /// The CA certificate, for a policy.
        der: CertificateDer<'static>,
        /// The CA certificate, PEM.
        pem: String,
    }

    fn ca(name: &str) -> Ca {
        let key = rcgen::KeyPair::generate().unwrap();
        let mut p = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        p.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        p.distinguished_name.push(rcgen::DnType::CommonName, name);
        let cert = p.self_signed(&key).unwrap();
        Ca {
            der: cert.der().clone(),
            pem: cert.pem(),
            issuer: rcgen::Issuer::new(p, key),
        }
    }

    /// A TLS server on 127.0.0.1 with a `localhost` certificate `ca` signed, answering 200 to
    /// every request. Its port.
    async fn serve(ca: &Ca) -> u16 {
        crate::util::install_crypto_provider();
        let key = rcgen::KeyPair::generate().unwrap();
        let p = rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap();
        let cert = p.signed_by(&key, &ca.issuer).unwrap();
        let key_der = rustls::pki_types::PrivateKeyDer::try_from(key.serialize_der()).unwrap();
        let cfg = rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(vec![cert.der().clone()], key_der)
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(cfg));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    let Ok(mut t) = acceptor.accept(s).await else {
                        return;
                    };
                    let mut req = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                        match t.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => req.extend_from_slice(&buf[..n]),
                        }
                    }
                    let answer =
                        "HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok";
                    let _ = t.write_all(answer.as_bytes()).await;
                    let _ = t.shutdown().await;
                });
            }
        });
        port
    }

    async fn get(policy: &TrustPolicy, port: u16) -> Result<u16, String> {
        let client = crate::util::http::try_build_client_trusting(
            std::time::Duration::from_secs(10),
            None,
            policy,
        )?;
        client
            .get(format!("https://localhost:{port}/"))
            .send()
            .await
            .map(|r| r.status().as_u16())
            .map_err(|e| format!("{e:?}"))
    }

    #[test]
    fn a_pinned_policy_trusts_its_roots_and_nothing_else() {
        let a = ca("pinned");
        let public = webpki_roots::TLS_SERVER_ROOTS.len();
        assert_eq!(
            roots_for(&TrustPolicy::Pinned(vec![a.der.clone()])).len(),
            1
        );
        assert_eq!(
            roots_for(&TrustPolicy::WebPkiPlus(vec![a.der.clone()])).len(),
            public + 1
        );
        assert_eq!(roots_for(&TrustPolicy::WebPki).len(), public);
    }

    /// The compiled-in roots are the real ones: each is a root of the public set too (same key,
    /// same subject), so a typo or a planted file cannot pass for Amazon's or Let's Encrypt's.
    #[test]
    fn the_control_plane_pins_amazon_s_five_roots_and_acme_let_s_encrypt_s_two() {
        for (policy, n) in [
            (TrustPolicy::control_plane(&[]).unwrap(), 5),
            (TrustPolicy::acme().unwrap(), 2),
        ] {
            let store = roots_for(&policy);
            assert_eq!(store.len(), n, "{policy:?}");
            for anchor in &store.roots {
                assert!(
                    webpki_roots::TLS_SERVER_ROOTS.iter().any(|p| {
                        p.subject_public_key_info.as_ref()
                            == anchor.subject_public_key_info.as_ref()
                            && p.subject.as_ref() == anchor.subject.as_ref()
                    }),
                    "a pinned root that is not a public root"
                );
            }
        }
        // a self-hosted libSQL: the operator's CA replaces the set
        let own = ca("own libsql");
        assert_eq!(
            TrustPolicy::control_plane(std::slice::from_ref(&own.pem)).unwrap(),
            TrustPolicy::Pinned(vec![own.der.clone()])
        );
        assert!(TrustPolicy::control_plane(&["not a certificate".into()]).is_err());
    }

    /// iroh's relays and n0's DNS are served under Let's Encrypt (checked 2026-10-21:
    /// euc1-1.relay.n0.iroh.link -> YE1 -> Root YE, cross-signed by ISRG Root X2): those four
    /// roots, X1, X2, YE and YR, or the ones node.toml `[iroh] relay_roots` names for a block's own
    /// relay.
    #[test]
    fn the_relays_are_trusted_under_let_s_encrypt_s_roots_or_the_operator_s() {
        let TrustPolicy::Pinned(certs) = TrustPolicy::relays(&[]).unwrap() else {
            panic!("pinned");
        };
        assert_eq!(certs.len(), 4);
        assert_eq!(roots_for(&TrustPolicy::relays(&[]).unwrap()).len(), 4);
        let own = ca("our relay");
        assert_eq!(
            TrustPolicy::relays(std::slice::from_ref(&own.pem)).unwrap(),
            TrustPolicy::Pinned(vec![own.der.clone()])
        );
    }

    /// What iroh is handed for its relays verifies against exactly the pinned roots: a relay
    /// certificate under another CA is refused.
    #[cfg(feature = "iroh")]
    #[test]
    fn a_relay_certificate_under_another_ca_is_refused() {
        use rustls::pki_types::{ServerName, UnixTime};
        let (pinned, other) = (ca("our relay ca"), ca("another trusted root"));
        let leaf = |c: &Ca| {
            let key = rcgen::KeyPair::generate().unwrap();
            let p = rcgen::CertificateParams::new(vec!["relay.example".to_string()]).unwrap();
            p.signed_by(&key, &c.issuer).unwrap().der().clone()
        };
        let cfg = crate::s3d::relay_ca_config(&TrustPolicy::Pinned(vec![pinned.der.clone()]));
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let v = cfg.server_cert_verifier(provider).unwrap();
        let name = ServerName::try_from("relay.example").unwrap();
        let now = UnixTime::now();
        assert!(v
            .verify_server_cert(&leaf(&pinned), &[], &name, &[], now)
            .is_ok());
        assert!(v
            .verify_server_cert(&leaf(&other), &[], &name, &[], now)
            .is_err());
    }

    /// A server whose certificate chains to a root outside the pinned set is refused, even when
    /// that root is trusted elsewhere; one under a pinned root is reached.
    #[tokio::test]
    async fn a_client_pinned_to_one_ca_refuses_a_server_under_another() {
        let (pinned, other) = (ca("pinned"), ca("another trusted root"));
        let (at_pinned, at_other) = (serve(&pinned).await, serve(&other).await);
        let policy = TrustPolicy::Pinned(vec![pinned.der.clone()]);
        assert_eq!(get(&policy, at_pinned).await, Ok(200));
        assert!(get(&policy, at_other).await.is_err());
        // `other` trusted beside the public set: reached; the public set alone: neither
        let plus = TrustPolicy::WebPkiPlus(vec![other.der.clone()]);
        assert_eq!(get(&plus, at_other).await, Ok(200));
        assert!(get(&TrustPolicy::WebPki, at_pinned).await.is_err());
    }

    /// A refusal by a pinned far end is logged at once, then at most once an hour per far end
    /// (ENTERPRISE27 n08).
    #[test]
    fn a_pin_refusal_is_reported_once_an_hour_per_far_end() {
        let r = PinReports::new();
        let line = r
            .report(
                Pinned::ControlPlane,
                azlin_proto::units::UnixSecs::new(1000),
            )
            .expect("at once");
        assert!(line.contains("control_roots"), "{line}");
        assert_eq!(
            r.report(
                Pinned::ControlPlane,
                azlin_proto::units::UnixSecs::new(1000 + PIN_REPORT_SECS.to_i64() - 1)
            ),
            None
        );
        assert!(
            r.report(Pinned::PublicDns, azlin_proto::units::UnixSecs::new(1001))
                .is_some(),
            "another far end"
        );
        assert!(r
            .report(
                Pinned::ControlPlane,
                azlin_proto::units::UnixSecs::new(1000 + PIN_REPORT_SECS.to_i64())
            )
            .is_some());
        assert_eq!(r.last(Pinned::PublicDns), Some(1001));
    }

    /// An error wrapping others, as reqwest and hyper chain theirs.
    #[derive(Debug)]
    struct Wrapped(Box<dyn std::error::Error + Send + Sync + 'static>);

    impl std::fmt::Display for Wrapped {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("error sending request")
        }
    }

    impl std::error::Error for Wrapped {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            Some(self.0.as_ref())
        }
    }

    /// K5 (TESTREVIEW27 trust.rs:310): a `[tls] control_roots` override that does not load
    /// trusts no server, never the public set (a broken override must not widen the trust).
    #[test]
    fn a_broken_control_roots_override_trusts_no_server() {
        let broken = control_plane_or_none(&["not a cert".to_string()]);
        match &broken {
            TrustPolicy::Pinned(roots) => assert!(
                roots.is_empty(),
                "K5: a broken override trusts {} roots",
                roots.len()
            ),
            _ => panic!("K5: a broken override falls back to the public set"),
        }
        // the compiled-in roots still load without an override
        match control_plane_or_none(&[]) {
            TrustPolicy::Pinned(roots) => assert!(!roots.is_empty(), "setup: the Amazon roots"),
            _ => panic!("the control plane is pinned"),
        }
    }

    /// C14 (K6): a pin refusal is told by rustls's error type, where the TLS stack puts it: an
    /// `io::Error` around the rustls error, under the client's own errors. Before the fix it was
    /// the text "UnknownIssuer" in the chain's messages: another wording (or a message that names
    /// it) changed the answer.
    #[test]
    fn c14_a_pin_refusal_is_told_by_its_type_not_its_text() {
        let tls = |e: rustls::CertificateError| {
            Wrapped(Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                rustls::Error::InvalidCertificate(e),
            )))
        };
        assert!(refused_by_pin(&tls(
            rustls::CertificateError::UnknownIssuer
        )));
        assert!(refused_by_pin(&Wrapped(Box::new(tls(
            rustls::CertificateError::UnknownIssuer
        )))));
        assert!(!refused_by_pin(&tls(rustls::CertificateError::Expired)));
        let text_only = Wrapped(Box::new(std::io::Error::other(
            "invalid peer certificate: UnknownIssuer",
        )));
        assert!(
            !refused_by_pin(&text_only),
            "C14: a message that names it is no refusal"
        );
        assert!(!refused_by_pin(&std::io::Error::other(
            "connection refused"
        )));
    }

    /// The control plane's client says why a server under another CA is refused, and raises the
    /// `tls_pin` event, where before the poll only logged "error sending request".
    #[tokio::test]
    async fn the_control_client_names_a_pin_refusal() {
        let (pinned, other) = (ca("our libsql"), ca("another trusted root"));
        let at_other = serve(&other).await;
        let url = format!("https://localhost:{at_other}");
        let client = crate::util::http::control_client_trusting(
            &url,
            None,
            None,
            std::slice::from_ref(&pinned.pem),
        );
        let err = client
            .query("select 1", vec![])
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("control_roots"), "{err}");
        assert!(PIN_REPORTS.last(Pinned::ControlPlane).is_some());
    }

    /// Every root of `policy` is also a root of the public set (same key, same subject).
    fn assert_public_roots(policy: &TrustPolicy) {
        for anchor in &roots_for(policy).roots {
            assert!(
                webpki_roots::TLS_SERVER_ROOTS.iter().any(|p| {
                    p.subject_public_key_info.as_ref() == anchor.subject_public_key_info.as_ref()
                        && p.subject.as_ref() == anchor.subject.as_ref()
                }),
                "a pinned root that is not a public root in {policy:?}"
            );
        }
    }

    /// The off-site target the decision was made for is served under DigiCert (checked 2026-10-22:
    /// Thawte TLS RSA CA G1 -> DigiCert Global Root G2). DigiCert's four current roots are pinned;
    /// node.toml `[offsite] roots` replaces them for a target under another CA.
    #[test]
    fn the_offsite_copy_pins_digicert_s_four_roots_or_the_operator_s() {
        let policy = TrustPolicy::offsite(&[]).unwrap();
        assert_eq!(roots_for(&policy).len(), 4);
        assert_public_roots(&policy);
        let own = ca("our webdav");
        assert_eq!(
            TrustPolicy::offsite(std::slice::from_ref(&own.pem)).unwrap(),
            TrustPolicy::Pinned(vec![own.der.clone()])
        );
        assert!(TrustPolicy::offsite(&["not a certificate".into()]).is_err());
    }

    /// The default encrypted DNS fallback, Quad9 and Cloudflare (checked 2026-10-22:
    /// dns.quad9.net -> DigiCert Global Root G3, cloudflare-dns.com -> SSL.com Root ECC), trusts
    /// DigiCert's and SSL.com's current roots: eight, all public.
    #[test]
    fn the_default_dns_fallback_pins_the_roots_quad9_and_cloudflare_use() {
        let policy = TrustPolicy::public_dns().unwrap();
        assert_eq!(roots_for(&policy).len(), 8);
        assert_public_roots(&policy);
    }

    /// api.turso.tech, where azctl mints node tokens, is served under the same Amazon roots as the
    /// databases (checked 2026-10-22: Amazon RSA 2048 M01 -> Amazon Root CA 1).
    #[test]
    fn the_turso_platform_api_is_trusted_under_the_control_plane_s_roots() {
        assert_eq!(
            crate::util::http::turso_platform_policy(),
            TrustPolicy::control_plane(&[]).unwrap()
        );
    }

    /// The off-site client reaches a target under its pinned root and refuses one under any
    /// other; with no `roots` it trusts DigiCert's only, so a test CA is refused too.
    #[tokio::test]
    async fn the_offsite_client_refuses_a_target_under_another_ca() {
        let (pinned, other) = (ca("our webdav"), ca("another trusted root"));
        let (at_pinned, at_other) = (serve(&pinned).await, serve(&other).await);
        let fetch = |roots: Vec<String>, port: u16| async move {
            let cfg = azlin_proto::node_toml::OffsiteToml {
                url: Some(format!("https://localhost:{port}/azlin/")),
                roots,
                ..Default::default()
            };
            let client = crate::s3d::offsite::http_client(&cfg, None)?;
            client
                .get(format!("https://localhost:{port}/"))
                .send()
                .await
                .map(|r| r.status().as_u16())
                .map_err(|e| format!("{e:?}"))
        };
        assert_eq!(fetch(vec![pinned.pem.clone()], at_pinned).await, Ok(200));
        assert!(fetch(vec![pinned.pem.clone()], at_other).await.is_err());
        assert!(fetch(vec![], at_pinned).await.is_err());
        assert!(fetch(vec!["not a certificate".into()], at_pinned)
            .await
            .is_err());
    }

    /// DNS over TLS with a pinned policy completes a handshake only with a resolver whose
    /// certificate chains to a pinned root.
    #[tokio::test]
    async fn the_dns_over_tls_client_refuses_a_resolver_under_another_ca() {
        let (pinned, other) = (ca("our resolver"), ca("another trusted root"));
        let (at_pinned, at_other) = (serve(&pinned).await, serve(&other).await);
        let policy = TrustPolicy::Pinned(vec![pinned.der.clone()]);
        let cfg = crate::util::dns::tls_client_config(&policy).expect("a TLS config");
        let connector = tokio_rustls::TlsConnector::from(Arc::new(cfg));
        let handshake = |port: u16| {
            let connector = connector.clone();
            async move {
                let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
                    .await
                    .unwrap();
                let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
                connector.connect(name, tcp).await.map(|_| ())
            }
        };
        assert!(handshake(at_pinned).await.is_ok());
        assert!(handshake(at_other).await.is_err());
        assert!(
            PIN_REPORTS.last(Pinned::PublicDns).is_some(),
            "the refusal is a tls_pin event"
        );
    }
}
