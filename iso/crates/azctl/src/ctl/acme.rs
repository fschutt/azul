//! ACME for `azctl cert` on the operator's machine: imports, emergencies and the shared
//! certificate of the migration (the token server's cron renews the nodes' own certificates). The
//! protocol is [`azlin_proto::acme`], the one the token server runs too; this module gives it its
//! native seams: reqwest ([`LiveHttp`]), the account key on aws-lc-rs ([`AccountKey`]), and the
//! TXT records at Cloudflare ([`CloudflareDns`]) or in the failover domain's zone at its DNS provider
//! ([`ZoneDns`]). [`issue`] runs the order's steps in a loop and sleeps in between.

use std::time::Duration;

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{EcdsaKeyPair, KeyPair as _, ECDSA_P256_SHA256_FIXED_SIGNING};
use azlin_proto::acme::order::{Ctx, OrderState, Phase, Timing};
use azlin_proto::acme::{BoxFut, HttpRequest, MAX_REPLY_BYTES};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::CertificateDer;
use serde_json::Value;

pub use azlin_proto::acme::{
    challenge_name, jwk_of_point, relative_name, renewal_due, AcmeHttp, Dns, Es256, Reply,
    LETS_ENCRYPT, LETS_ENCRYPT_STAGING,
};

use super::providers::{cloudflare, Api};

/// RSA as the native token server and azctl do it (aws-lc, constant-time with private keys):
/// EBANX's JWS signatures and the check of its notifications' signatures.
pub struct NativeRsa;

impl azlin_token::providers::Rsa for NativeRsa {
    fn sign_sha256<'a>(
        &'a self,
        pkcs8_der: &'a [u8],
        msg: &'a [u8],
    ) -> BoxFut<'a, Result<Vec<u8>, String>> {
        Box::pin(async move {
            let key = aws_lc_rs::signature::RsaKeyPair::from_pkcs8(pkcs8_der)
                .map_err(|e| format!("not an RSA PKCS#8 key: {e}"))?;
            let mut sig = vec![0u8; key.public_modulus_len()];
            key.sign(
                &aws_lc_rs::signature::RSA_PKCS1_SHA256,
                &SystemRandom::new(),
                msg,
                &mut sig,
            )
            .map_err(|_| "RSA signing failed".to_string())?;
            Ok(sig)
        })
    }

    fn verify_sha1<'a>(
        &'a self,
        spki_der: &'a [u8],
        msg: &'a [u8],
        sig: &'a [u8],
    ) -> BoxFut<'a, Result<bool, String>> {
        Box::pin(async move {
            let key = aws_lc_rs::signature::UnparsedPublicKey::new(
                &aws_lc_rs::signature::RSA_PKCS1_2048_8192_SHA1_FOR_LEGACY_USE_ONLY,
                spki_der,
            );
            Ok(key.verify(msg, sig).is_ok())
        })
    }
}

/// The CA, a DNS API or a payment provider's API over reqwest. Bodies longer than
/// [`MAX_REPLY_BYTES`] are refused.
pub struct LiveHttp(pub reqwest::Client);

/// The trust policy for the ACME API at `directory`: Let's Encrypt's API (production and
/// staging) only under Let's Encrypt's own roots; any other CA, such as the local stack's mock
/// over plain HTTP, under the public set.
pub fn ca_policy(directory: &str) -> azinit::util::trust::TrustPolicy {
    use azinit::util::trust::TrustPolicy;
    let host = azinit::util::http::host_of(directory).unwrap_or_default();
    if host.eq_ignore_ascii_case("acme-v02.api.letsencrypt.org")
        || host.eq_ignore_ascii_case("acme-staging-v02.api.letsencrypt.org")
    {
        TrustPolicy::acme().unwrap_or_else(|e| {
            log::error!(target: "azlin::tls", "Let's Encrypt's roots do not load ({e}): the ACME API is not trusted");
            TrustPolicy::Pinned(Vec::new())
        })
    } else {
        TrustPolicy::WebPki
    }
}

/// The transport to the ACME CA at `directory` (the CA only: the DNS API goes through its own
/// client), trusting what [`ca_policy`] says.
pub fn ca_http(directory: &str) -> anyhow::Result<LiveHttp> {
    let b = super::http::builder(super::http::DEFAULT_TIMEOUT);
    let client = azinit::util::trust::apply(b, &ca_policy(directory))
        .build()
        .map_err(|e| anyhow::anyhow!("the ACME client: {e}"))?;
    Ok(LiveHttp(client))
}

impl AcmeHttp for LiveHttp {
    fn send<'a>(&'a self, req: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
        Box::pin(async move {
            let m =
                reqwest::Method::from_bytes(req.method.as_bytes()).map_err(|e| e.to_string())?;
            let mut r = self.0.request(m, req.url);
            // a payment provider's call names its own user agent
            if !req
                .headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
            {
                r = r.header("user-agent", "azctl-acme");
            }
            for (k, v) in &req.headers {
                r = r.header(*k, v.as_str());
            }
            if let Some(t) = req.content_type {
                r = r.header("content-type", t);
            }
            if let Some(a) = req.accept {
                r = r.header("accept", a);
            }
            if let Some(b) = req.bearer {
                r = r.bearer_auth(b);
            }
            if let Some(b) = req.body {
                r = r.body(b);
            }
            // a payment provider's own limit, for the whole exchange including the body
            if let Some(t) = req.timeout {
                r = r.timeout(t);
            }
            let mut resp = r.send().await.map_err(|e| format!("{e:#}"))?;
            let status = resp.status().as_u16();
            let headers = resp
                .headers()
                .iter()
                .filter_map(|(k, v)| v.to_str().ok().map(|v| (k.to_string(), v.to_string())))
                .collect();
            let mut body = Vec::new();
            while let Some(chunk) = resp.chunk().await.map_err(|e| format!("{e:#}"))? {
                if body.len() + chunk.len() > MAX_REPLY_BYTES.to_usize() {
                    return Err(format!(
                        "{}: an answer longer than {MAX_REPLY_BYTES} bytes",
                        req.url,
                        MAX_REPLY_BYTES = MAX_REPLY_BYTES.get()
                    ));
                }
                body.extend_from_slice(&chunk);
            }
            Ok(Reply {
                status,
                headers,
                body,
            })
        })
    }
}

/// TXT records at Cloudflare (`/zones/{zone}/dns_records`, the token needs DNS write on the zone).
pub struct CloudflareDns<'a> {
    pub api: &'a Api,
    pub zone: String,
}

impl Dns for CloudflareDns<'_> {
    fn add_txt<'a>(&'a self, name: &'a str, value: &'a str) -> BoxFut<'a, Result<String, String>> {
        Box::pin(async move {
            let body = azlin_proto::acme::cloudflare_txt_body(name, value);
            let path = format!("/zones/{}/dns_records", self.zone);
            let r = self
                .api
                .call(&cloudflare(), "POST", &path, Some(body))
                .await
                .map_err(|e| format!("{e:#}"))?;
            r["result"]["id"]
                .as_str()
                .map(String::from)
                .ok_or_else(|| format!("Cloudflare: no record id in {r}"))
        })
    }

    fn remove_txt<'a>(&'a self, id: &'a str) -> BoxFut<'a, Result<(), String>> {
        Box::pin(async move {
            let path = format!("/zones/{}/dns_records/{id}", self.zone);
            self.api
                .call(&cloudflare(), "DELETE", &path, None)
                .await
                .map(|_| ())
                .map_err(|e| format!("{e:#}"))
        })
    }
}

/// TXT records in a zone at a DNS provider: DNS-01 for the failover domain's certificate, whose
/// zone lives at the failover domain's DNS provider (through its type's adapter,
/// [`super::providers::zone_of`]).
pub struct ZoneDns<'z> {
    pub zone: Box<dyn super::providers::adapter::Zone + 'z>,
    /// The zone's domain: record names are relative to it.
    pub zone_name: String,
}

impl Dns for ZoneDns<'_> {
    fn add_txt<'a>(&'a self, name: &'a str, value: &'a str) -> BoxFut<'a, Result<String, String>> {
        Box::pin(async move {
            let relative = relative_name(name, &self.zone_name)
                .ok_or_else(|| format!("{name} is not in the zone {}", self.zone_name))?;
            self.zone
                .add_txt(&relative, value, 60)
                .await
                .map_err(|e| format!("{e:#}"))
        })
    }

    fn remove_txt<'a>(&'a self, id: &'a str) -> BoxFut<'a, Result<(), String>> {
        Box::pin(async move { self.zone.remove_txt(id).await.map_err(|e| format!("{e:#}")) })
    }
}

/// The ACME account key: ECDSA P-256, kept in the keychain as `<env>/acme-account` (PKCS#8,
/// base64). The token server holds the same key as its `ACME_ACCOUNT_KEY` secret, so one account
/// (and one CAA `accounturi`) covers both.
pub struct AccountKey {
    pkcs8: Vec<u8>,
    /// Parsed once, when the key is made or read: signing never parses again.
    pair: EcdsaKeyPair,
    jwk: Value,
}

impl AccountKey {
    pub fn generate() -> anyhow::Result<AccountKey> {
        let doc =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
                .map_err(|_| anyhow::anyhow!("ACME account key: generation failed"))?;
        AccountKey::from_pkcs8(doc.as_ref())
    }

    pub fn from_pkcs8(pkcs8: &[u8]) -> anyhow::Result<AccountKey> {
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8)
            .map_err(|e| anyhow::anyhow!("ACME account key: {e}"))?;
        let jwk = jwk_of_point(pair.public_key().as_ref())
            .ok_or_else(|| anyhow::anyhow!("ACME account key: not a P-256 point"))?;
        Ok(AccountKey {
            pkcs8: pkcs8.to_vec(),
            pair,
            jwk,
        })
    }

    pub fn pkcs8(&self) -> &[u8] {
        &self.pkcs8
    }
}

impl Es256 for AccountKey {
    fn jwk(&self) -> Value {
        self.jwk.clone()
    }

    fn sign<'a>(&'a self, input: &'a [u8]) -> BoxFut<'a, Result<Vec<u8>, String>> {
        let sig = self
            .pair
            .sign(&SystemRandom::new(), input)
            .map(|s| s.as_ref().to_vec())
            .map_err(|_| "ACME: the ECDSA P-256 signature failed".to_string());
        Box::pin(async move { sig })
    }
}

/// How patient [`issue`] is.
#[derive(Debug, Clone)]
pub struct IssueOpts {
    /// How long to wait after the TXT records are in, before the CA looks.
    pub dns_wait: Duration,
    /// Between two polls of an authorization or the order.
    pub poll: Duration,
    /// Polls before giving up.
    pub max_polls: u32,
}

impl Default for IssueOpts {
    fn default() -> Self {
        IssueOpts {
            dns_wait: Duration::from_secs(20),
            poll: Duration::from_secs(3),
            max_polls: 40,
        }
    }
}

impl IssueOpts {
    fn timing(&self) -> Timing {
        let secs = |d: Duration| i64::try_from(d.as_secs()).unwrap_or(i64::MAX);
        Timing {
            dns_wait: secs(self.dns_wait),
            poll: secs(self.poll),
            max_polls: self.max_polls,
        }
    }
}

/// An issued certificate: the chain (PEM, end entity first), its fresh key (PEM, PKCS#8, a
/// [`Secret`](azlin_proto::Secret): `Debug` never shows it), the end entity's validity.
#[derive(Debug, Clone)]
pub struct Issued {
    pub chain_pem: String,
    pub key_pem: azlin_proto::Secret<String>,
    pub not_before: i64,
    pub not_after: i64,
}

/// A transient failure (the CA or the DNS API did not answer) is tried again this often before
/// `issue` gives up; a refusal ends it at once.
const TRANSIENT_TRIES: u32 = 3;

/// Orders a certificate for `names` from the CA at `directory` with DNS-01: a fresh P-384 key and
/// its CSR, then the order's steps ([`azlin_proto::acme::order`]) with the waits in between. The
/// TXT records are removed whatever happens.
pub async fn issue(
    http: &dyn AcmeHttp,
    dns: &dyn Dns,
    account: &AccountKey,
    directory: &str,
    names: &[String],
    opts: &IssueOpts,
) -> anyhow::Result<Issued> {
    // the certificate's own key, never the account's; no CN (Let's Encrypt wants only SANs)
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384)?;
    let mut params = rcgen::CertificateParams::new(names.to_vec())?;
    params.distinguished_name = rcgen::DistinguishedName::new();
    let csr = params.serialize_request(&key)?;
    let cx = Ctx {
        http,
        key: account,
        dns,
        csr_der: csr.der(),
        timing: opts.timing(),
    };
    let mut order = OrderState::new(directory, names);
    let mut transient = 0u32;
    loop {
        // a Stop ends the order at its next round, and the TXT records it made go first, as at any
        // other end of it (X-DELTA-STRUCT-KIT-5)
        if let Err(stop) = crate::ctx::checkpoint() {
            order.cleanup(dns).await;
            for note in order.notes.drain(..) {
                say!("{note}");
            }
            return Err(stop);
        }
        let wait = order.next_at.saturating_sub(azinit::util::now());
        if wait > 0 && crate::ctx::sleep(Duration::from_secs(wait.unsigned_abs())).await {
            // stopped while it waited: the checkpoint above says so, before another step
            continue;
        }
        let stepped = order.step(&cx, azinit::util::now()).await;
        for note in order.notes.drain(..) {
            say!("{note}");
        }
        if let Err(e) = stepped {
            transient += 1;
            if transient >= TRANSIENT_TRIES {
                order.cleanup(dns).await;
                for note in order.notes.drain(..) {
                    say!("{note}");
                }
                anyhow::bail!("{e}");
            }
            crate::ctx::sleep(opts.poll.max(Duration::from_secs(1))).await;
            continue;
        }
        transient = 0;
        match order.phase {
            Phase::Done => break,
            Phase::Failed => {
                anyhow::bail!("{}", order.error.as_deref().unwrap_or("the order failed"))
            }
            _ => {}
        }
    }
    let chain_pem = order
        .chain_pem
        .take()
        .ok_or_else(|| anyhow::anyhow!("the order is done without a chain"))?;
    let first = CertificateDer::pem_slice_iter(chain_pem.as_bytes())
        .next()
        .and_then(|c| c.ok())
        .ok_or_else(|| anyhow::anyhow!("the CA's answer holds no certificate"))?;
    let (not_before, not_after) = azlin_proto::acme::x509::validity(&first)
        .ok_or_else(|| anyhow::anyhow!("the certificate has no validity"))?;
    Ok(Issued {
        chain_pem,
        key_pem: key.serialize_pem().into(),
        not_before,
        not_after,
    })
}

#[cfg(test)]
mod tests {
    //! The native seams against the local stack's mock CA with real cryptography: the account
    //! key's JWS checked with aws-lc-rs, the chain signed by a test CA the check trusts.

    use std::sync::{Arc, Mutex};

    use aws_lc_rs::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_FIXED};
    use azlin_proto::acme::mock::MockCa;
    use serde_json::json;

    use super::*;
    use crate::ctl::testing::acme_mock;

    const BASE: &str = "http://127.0.0.1:8785";

    /// Let's Encrypt's API is trusted under Let's Encrypt's roots alone; another directory (the
    /// mock here) keeps the public set.
    #[test]
    fn the_acme_client_trusts_let_s_encrypt_s_api_only_under_its_own_roots() {
        use azinit::util::trust::TrustPolicy;
        for directory in [LETS_ENCRYPT, LETS_ENCRYPT_STAGING] {
            assert_eq!(
                ca_policy(directory),
                TrustPolicy::acme().unwrap(),
                "{directory}"
            );
        }
        assert_eq!(
            ca_policy(&format!("{BASE}/acme/directory")),
            TrustPolicy::WebPki
        );
    }

    /// TXT records straight into the mock's DNS at the challenge name (the shared certificate's
    /// records sit in the main zone, no delegation), counting how many are alive at once.
    struct MainZone {
        ca: Arc<MockCa>,
        most: Mutex<usize>,
    }

    impl Dns for MainZone {
        fn add_txt<'a>(
            &'a self,
            name: &'a str,
            value: &'a str,
        ) -> BoxFut<'a, Result<String, String>> {
            let body =
                serde_json::to_vec(&azlin_proto::acme::cloudflare_txt_body(name, value)).unwrap();
            let r = self
                .ca
                .handle("POST", "/client/v4/zones/main/dns_records", &[], &body);
            let alive = self.ca.record_count();
            let mut most = self.most.lock().unwrap();
            *most = (*most).max(alive);
            let id = r.json()["result"]["id"].as_str().map(String::from);
            Box::pin(async move { id.ok_or_else(|| "no record id".to_string()) })
        }

        fn remove_txt<'a>(&'a self, id: &'a str) -> BoxFut<'a, Result<(), String>> {
            let path = format!("/client/v4/zones/main/dns_records/{id}");
            let r = self.ca.handle("DELETE", &path, &[], b"");
            Box::pin(async move {
                (r.status == 200)
                    .then_some(())
                    .ok_or_else(|| format!("DELETE {path}: {}", r.status))
            })
        }
    }

    fn test_ca() -> Arc<acme_mock::TestCa> {
        Arc::new(acme_mock::TestCa::load_or_make(None).unwrap())
    }

    fn mock(ca: &Arc<acme_mock::TestCa>) -> Arc<MockCa> {
        Arc::new(acme_mock::mock(BASE, ca.clone(), 90 * 86_400, None, None))
    }

    fn quick() -> IssueOpts {
        IssueOpts {
            dns_wait: Duration::ZERO,
            poll: Duration::ZERO,
            max_polls: 5,
        }
    }

    fn names() -> Vec<String> {
        vec![
            "*.s3-trial.azlin.io".to_string(),
            "s3-trial.azlin.io".to_string(),
        ]
    }

    #[tokio::test]
    async fn the_native_rsa_gives_the_vectors_openssl_made() {
        use azlin_token::providers::Rsa;
        let fixture = |name: &str| {
            std::fs::read(format!(
                "{}/../../fixtures/rsa/{name}",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap()
        };
        let text = |name: &str| String::from_utf8(fixture(name)).unwrap().trim().to_string();
        let sig = NativeRsa
            .sign_sha256(
                &fixture("jws-test-key.der"),
                text("jws-signing-input.txt").as_bytes(),
            )
            .await
            .unwrap();
        assert_eq!(
            azlin_proto::b64(&sig),
            text("jws-signature-sha256.b64"),
            "PKCS#1 v1.5 is deterministic"
        );
        let given = azlin_proto::b64_decode(&text("notify-signature-sha1.b64")).unwrap();
        let msg = fixture("notify-message.txt");
        assert_eq!(
            NativeRsa
                .verify_sha1(&fixture("notify-test-pub.der"), &msg, &given)
                .await,
            Ok(true)
        );
        assert_eq!(
            NativeRsa
                .verify_sha1(&fixture("notify-test-pub.der"), b"another body", &given)
                .await,
            Ok(false)
        );
        assert_eq!(
            NativeRsa
                .verify_sha1(&fixture("jws-test-pub.der"), &msg, &given)
                .await,
            Ok(false),
            "another key"
        );
    }

    #[tokio::test]
    async fn a_payment_provider_that_never_answers_is_given_up_after_its_own_timeout() {
        use azlin_token::providers::{
            stripe::Stripe, AdapterError, Mode, ProviderAdapter, Secrets, SessionRequest,
            SurfaceKind,
        };
        // a provider that takes the connection and never says a word
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let api = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut held = Vec::new();
            for c in listener.incoming().flatten().take(4) {
                held.push(c);
            }
            std::thread::sleep(std::time::Duration::from_secs(60));
        });
        let keys = Secrets {
            id: "stripe".into(),
            mode: Mode::Test,
            secret_key: "sk_test_secret".into(),
            webhook_secrets: vec!["whsec_test".into()],
            public: Some("pk_test_public".into()),
            api_base: Some(api.clone()),
            fields_page: None,
            test_clocks: false,
            methods: vec![],
            login: None,
            trans_key: None,
            timeout_secs: Some(1),
            page_hosts: Vec::new(),
            jws_key: None,
            jws_kid: None,
            notify_key: None,
            notify_fingerprint: None,
        };
        let req = SessionRequest {
            provider_ref: "pr_hangs",
            key: None,
            method: "card",
            provider_type: "card",
            convert: false,
            surface: SurfaceKind::Page,
            amount_cents: 5999,
            currency: "EUR",
            description: "Azlin Storage 1TB, 12 months",
            recurring: false,
            free_days: 0,
            success_url: "http://127.0.0.1:8081/return/ok",
            cancel_url: "http://127.0.0.1:8081/return/cancel",
            expires_at: 3600,
            locale: None,
            now: 0,
            country: "DE",
            payer: None,
        };
        let http = LiveHttp(crate::ctl::testing::http_client());
        let started = std::time::Instant::now();
        let r = Stripe::new("stripe", &api, None)
            .create_session(&http, &keys, &req)
            .await;
        let took = started.elapsed();
        assert!(matches!(r, Err(AdapterError::Transport(_))), "{r:?}");
        assert!(
            took < std::time::Duration::from_secs(5),
            "given up after {took:?}, not its 1 s"
        );
        assert!(
            took >= std::time::Duration::from_millis(900),
            "not before its 1 s: {took:?}"
        );
    }

    #[tokio::test]
    async fn a_jws_is_es256_over_the_protected_header_and_the_payload_with_the_accounts_key() {
        let key = AccountKey::generate().unwrap();
        let again = AccountKey::from_pkcs8(key.pkcs8()).unwrap();
        assert_eq!(
            again.jwk(),
            key.jwk(),
            "the keychain's copy is the same key"
        );
        let protected = json!({"alg": "ES256", "nonce": "n1", "url": "https://ca/x", "kid": "https://ca/acct/1"});
        let jws = azlin_proto::acme::jws(&key, &protected, b"{}")
            .await
            .unwrap();
        let p = jws["protected"].as_str().unwrap();
        let back: Value = serde_json::from_slice(&azlin_proto::b64url_decode(p).unwrap()).unwrap();
        assert_eq!(back, protected);
        assert_eq!(jws["payload"], azlin_proto::b64url(b"{}"));
        let sig = azlin_proto::b64url_decode(jws["signature"].as_str().unwrap()).unwrap();
        assert_eq!(sig.len(), 64, "raw r || s, not DER");
        let jwk = key.jwk();
        let x = azlin_proto::b64url_decode(jwk["x"].as_str().unwrap()).unwrap();
        let y = azlin_proto::b64url_decode(jwk["y"].as_str().unwrap()).unwrap();
        let point = [vec![4u8], x, y].concat();
        let msg = format!("{p}.{}", jws["payload"].as_str().unwrap());
        let verifier = UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &point);
        assert!(verifier.verify(msg.as_bytes(), &sig).is_ok());
        assert!(
            acme_mock::verify_es256(&jwk, msg.as_bytes(), &sig),
            "the mock CA checks it the same way"
        );
        assert!(!acme_mock::verify_es256(&jwk, b"other", &sig));
    }

    #[tokio::test]
    async fn issuing_answers_both_dns_challenges_and_returns_a_chain_the_check_trusts() {
        let tca = test_ca();
        let ca = mock(&tca);
        ca.set_faults(|f| f.bad_nonce_once = true);
        let dns = MainZone {
            ca: ca.clone(),
            most: Mutex::new(0),
        };
        let account = AccountKey::generate().unwrap();
        let issued = issue(
            ca.as_ref(),
            &dns,
            &account,
            &ca.directory(),
            &names(),
            &quick(),
        )
        .await
        .unwrap();
        // both TXT records at the one name at the same time, both gone afterwards
        assert_eq!(*dns.most.lock().unwrap(), 2);
        assert_eq!(ca.record_count(), 0);
        // the chain is for the key it made, under the test CA, for the names asked
        let chain: Vec<_> = issued.chain_pem.matches("BEGIN CERTIFICATE").collect();
        assert_eq!(chain.len(), 2, "the leaf and the CA");
        let mut roots = rustls::RootCertStore::empty();
        for c in CertificateDer::pem_slice_iter(tca.root_pem.as_bytes()) {
            roots.add(c.unwrap()).unwrap();
        }
        let now = azinit::util::now();
        let check = azinit::s3d::tls::check(
            &issued.chain_pem,
            issued.key_pem.expose().as_bytes(),
            &["n1.s3-trial.azlin.io".to_string()],
            &roots,
            now,
        );
        assert!(check.is_ok(), "{:?}", check.err());
        assert!(issued.not_before <= now && issued.not_after > now + 89 * 86_400);
        let log = ca.log();
        let new_orders = log.iter().filter(|l| *l == "POST /acme/new-order").count();
        assert_eq!(
            new_orders, 2,
            "a badNonce is retried once with the fresh nonce: {log:?}"
        );
        assert!(
            !log.iter().any(|l| l.contains("http-01")),
            "DNS-01 only: {log:?}"
        );
    }

    /// X-DELTA-STRUCT-KIT-5: an order that is told to stop ends at its next round, as the stop, and
    /// the TXT records it made are removed first, as at any other end of it. The flag is set when
    /// the second record is added (both names are in the zone), the old order went on to a chain.
    #[tokio::test]
    async fn x_delta_struct_kit_5_a_stop_ends_the_order_and_removes_its_txt_records() {
        use std::sync::atomic::{AtomicBool, Ordering};

        struct StopsWhenRecorded {
            inner: MainZone,
            cancel: Arc<AtomicBool>,
            added: Mutex<usize>,
        }

        impl Dns for StopsWhenRecorded {
            fn add_txt<'a>(
                &'a self,
                name: &'a str,
                value: &'a str,
            ) -> BoxFut<'a, Result<String, String>> {
                let answer = self.inner.add_txt(name, value);
                let mut n = self.added.lock().unwrap();
                *n += 1;
                if *n == 2 {
                    self.cancel.store(true, Ordering::SeqCst);
                }
                answer
            }

            fn remove_txt<'a>(&'a self, id: &'a str) -> BoxFut<'a, Result<(), String>> {
                self.inner.remove_txt(id)
            }
        }

        let ca = mock(&test_ca());
        let io = crate::Io::new(std::io::sink(), std::io::sink());
        let dns = StopsWhenRecorded {
            inner: MainZone {
                ca: ca.clone(),
                most: Mutex::new(0),
            },
            cancel: io.cancel.clone(),
            added: Mutex::new(0),
        };
        let (_run, _entered) = crate::ctx::begin(io);
        let account = AccountKey::generate().unwrap();
        let e = issue(
            ca.as_ref(),
            &dns,
            &account,
            &ca.directory(),
            &names(),
            &quick(),
        )
        .await
        .expect_err("a stopped order went on to its chain");
        assert!(crate::ctx::was_cancelled(&e), "{e:#}");
        assert_eq!(
            ca.record_count(),
            0,
            "the TXT records of the stopped order are removed"
        );
        assert_eq!(*dns.inner.most.lock().unwrap(), 2, "both records were made");
        assert!(
            !ca.log().iter().any(|l| l.contains("finalize")),
            "no CSR for a stopped order: {:?}",
            ca.log()
        );
    }

    #[tokio::test]
    async fn a_failed_challenge_removes_the_txt_records_and_says_what_the_ca_saw() {
        let ca = mock(&test_ca());
        ca.set_faults(|f| f.corrupt_dns = true);
        let dns = MainZone {
            ca: ca.clone(),
            most: Mutex::new(0),
        };
        let account = AccountKey::generate().unwrap();
        let err = issue(
            ca.as_ref(),
            &dns,
            &account,
            &ca.directory(),
            &names(),
            &quick(),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(err.contains("Incorrect TXT record"), "{err}");
        assert_eq!(ca.record_count(), 0);
        assert!(
            !ca.log().iter().any(|l| l.contains("finalize")),
            "no CSR for a failed order"
        );
    }
}
