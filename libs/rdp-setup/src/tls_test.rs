use azlin_tls::run_ca::RunCa;
use rustls::{
    crypto::CryptoProvider,
    internal::msgs::codec::Codec,
    server::{ClientHello, ResolvesServerCert},
    sign::CertifiedKey,
    ServerConfig, ServerConnection,
};

use super::*;
use crate::server_test::HOST;

/// A certificate with the fields that Windows writes for remote desktop (RSA, only for "key encipherment" and "data encipherment", signed by itself), and two
/// signatures that its key made for [`MESSAGE`]. The key was thrown away.
const LIKE_WINDOWS: &[u8] = include_bytes!("../testdata/like-windows.der");
const PKCS1: &[u8] = include_bytes!("../testdata/pkcs1.sig");
const PSS: &[u8] = include_bytes!("../testdata/pss.sig");
const MESSAGE: &[u8] = b"a handshake";

fn server() -> Arc<ServerConfig> {
    RunCa::new("a test", azlin_tls::unix_now(), 3600).unwrap().server(HOST).unwrap()
}

/// The handshake between the client and a server in memory.
fn meet(good: Good, config: Arc<ServerConfig>) -> (Result<Exchange, rustls::Error>, Option<Certificate>) {
    let (mut client, witness) = connection(HOST, good).unwrap();
    let mut server = ServerConnection::new(config).unwrap();
    while client.is_handshaking() {
        let mut bytes = Vec::new();
        while client.wants_write() {
            client.write_tls(&mut bytes).unwrap();
        }
        let mut rest = bytes.as_slice();
        while !rest.is_empty() {
            server.read_tls(&mut rest).unwrap();
            server.process_new_packets().unwrap();
        }
        let mut bytes = Vec::new();
        while server.wants_write() {
            server.write_tls(&mut bytes).unwrap();
        }
        let mut rest = bytes.as_slice();
        while !rest.is_empty() {
            client.read_tls(&mut rest).unwrap();
            if let Err(error) = client.process_new_packets() {
                return (Err(error), witness.seen());
            }
        }
    }
    (Ok(exchange(&client)), witness.seen())
}

#[test]
fn the_first_look_takes_every_certificate_and_keeps_it() {
    let (result, seen) = meet(Good::Any, server());
    assert_eq!(result, Ok(Exchange::Hybrid));
    let seen = seen.unwrap();
    assert!(seen.not_before <= azlin_tls::unix_now() && azlin_tls::unix_now() < seen.not_after);
}

#[test]
fn the_same_certificate_is_good_and_another_one_is_not() {
    let config = server();
    let hash = meet(Good::Any, Arc::clone(&config)).1.unwrap().hash();
    assert_eq!(meet(Good::This(hash), Arc::clone(&config)).0, Ok(Exchange::Hybrid));
    let (result, seen) = meet(Good::This(hash), server());
    assert!(matches!(result, Err(rustls::Error::InvalidCertificate(_))), "{result:?}");
    assert_ne!(seen.unwrap().hash(), hash, "the person can be told which one came");
}

/// Shows a certificate that it has copied, and signs with the key of another server.
#[derive(Debug)]
struct Thief {
    shows: Vec<u8>,
    signs: Arc<ServerConfig>,
}

impl ResolvesServerCert for Thief {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let own = self.signs.cert_resolver.resolve(hello)?;
        Some(Arc::new(CertifiedKey { cert: vec![CertificateDer::from(self.shows.clone())], key: Arc::clone(&own.key), ocsp: None }))
    }
}

#[test]
fn a_certificate_without_its_key_is_not_enough() {
    let certificate = meet(Good::Any, server()).1.unwrap();
    let signs = server();
    let mut config = ServerConfig::clone(&signs);
    config.cert_resolver = Arc::new(Thief { shows: certificate.der().to_vec(), signs });
    let (result, seen) = meet(Good::This(certificate.hash()), Arc::new(config));
    assert_eq!(seen, Some(certificate));
    assert_eq!(result, Err(rustls::Error::InvalidCertificate(CertificateError::BadSignature)));
}

fn signature(scheme: SignatureScheme, signature: &[u8]) -> DigitallySignedStruct {
    let mut bytes = u16::from(scheme).to_be_bytes().to_vec();
    bytes.extend(u16::try_from(signature.len()).unwrap().to_be_bytes());
    bytes.extend(signature);
    DigitallySignedStruct::read_bytes(&bytes).unwrap()
}

/// Windows signs with an RSA key, and the servers up to 2019 do it with TLS 1.2.
#[test]
fn the_certificate_that_windows_makes_is_read_and_its_signatures_count() {
    let certificate = Certificate::read(LIKE_WINDOWS).unwrap();
    assert_eq!(certificate.fingerprint(), "DAB4 C50E 3C30 3F5C DD4C 3049 7DD9 E4D3 4061 81A3 C65E F265 FF8F 584D 5054 40D8");
    let (_, witness) = connection(HOST, Good::This(certificate.hash())).unwrap();
    let der = CertificateDer::from(LIKE_WINDOWS);
    let pkcs1 = signature(SignatureScheme::RSA_PKCS1_SHA256, PKCS1);
    let pss = signature(SignatureScheme::RSA_PSS_SHA256, PSS);
    witness.verify_tls12_signature(MESSAGE, &der, &pkcs1).unwrap();
    witness.verify_tls12_signature(MESSAGE, &der, &pss).unwrap();
    witness.verify_tls13_signature(MESSAGE, &der, &pss).unwrap();
    assert!(witness.verify_tls12_signature(b"another one", &der, &pkcs1).is_err());
    assert!(witness.verify_tls13_signature(b"another one", &der, &pss).is_err());
    // TLS 1.3 has done away with the older kind of signature
    assert!(witness.verify_tls13_signature(MESSAGE, &der, &pkcs1).is_err());
    let name = ServerName::try_from(HOST).unwrap();
    witness.verify_server_cert(&der, &[], &name, &[], UnixTime::now()).unwrap();
    assert_eq!(witness.seen(), Some(certificate));
}

#[test]
fn bytes_that_are_no_certificate_are_none() {
    assert_eq!(Certificate::read(&[]), None);
    assert_eq!(Certificate::read(&LIKE_WINDOWS[..100]), None);
    assert_eq!(Certificate::read(&vec![0x30; MOST_CERTIFICATE + 1]), None);
    for at in 0..LIKE_WINDOWS.len() {
        let mut bytes = LIKE_WINDOWS.to_vec();
        bytes[at] ^= 0xff;
        // read or not: it answers
        drop(Certificate::read(&bytes));
    }
}

#[test]
fn a_host_that_is_no_name_has_no_connection() {
    assert!(connection("not a name", Good::Any).is_none());
    assert!(connection("198.51.100.7", Good::Any).is_some());
    assert!(connection("2001:db8::7", Good::Any).is_some());
}

/// A server without a hybrid group is what every Windows is so far.
#[test]
fn a_server_without_a_hybrid_group_is_reached_and_said() {
    let mut config = ServerConfig::clone(&server());
    let mut provider = CryptoProvider::clone(config.crypto_provider());
    provider.kx_groups.retain(|group| !HYBRID_GROUPS.contains(&u16::from(group.name())));
    let resolver = Arc::clone(&config.cert_resolver);
    for versions in [rustls::ALL_VERSIONS, &[&rustls::version::TLS12][..]] {
        config = ServerConfig::builder_with_provider(Arc::new(provider.clone())).with_protocol_versions(versions).unwrap().with_no_client_auth().with_cert_resolver(Arc::clone(&resolver));
        let (result, seen) = meet(Good::Any, Arc::new(config.clone()));
        assert_eq!(result, Ok(Exchange::Classical));
        assert!(seen.is_some());
    }
}
