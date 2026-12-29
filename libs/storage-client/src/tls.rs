//! The encryption of a connection: TLS 1.3 with a hybrid key exchange, in QUIC.
//!
//! TLS gives the secrecy and nothing else here. Its key is made anew at each start of a node and
//! proves nothing; who the node is says the proof that follows ([`crate::link`]). No name of a
//! server goes over the line, and no session is taken up again: each connection has a key exchange
//! and a proof of its own.

use std::{fmt, sync::Arc, time::Duration};

use azlin_wire::open::ALPN;
use azul_crypto::{ct::ct_eq, hash::sha384_parts, rng::OsRng, Rng};
use noq::{
    crypto::{rustls::QuicClientConfig, CryptoError, HmacKey},
    EndpointConfig, IdleTimeout, TransportConfig, VarInt,
};
use rustls::{
    client::{
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        Resumption,
    },
    crypto::{verify_tls13_signature_with_raw_key, CryptoProvider},
    pki_types::{CertificateDer, ServerName, SubjectPublicKeyInfoDer, UnixTime},
    ClientConfig, DigitallySignedStruct, SignatureScheme,
};

/// What the QUIC library wants as the name of a server. It stays on this device.
pub(crate) const NAME: &str = "azlin.invalid";
/// The key exchanges that a later quantum computer does not open: P-256 and X25519 with ML-KEM-768,
/// P-384 with ML-KEM-1024.
static HYBRID: [u16; 3] = [0x11EB, 0x11EC, 0x11ED];

const KEEP_ALIVE: Duration = Duration::from_secs(20);
/// A node that says nothing for this many milliseconds, not even to a keep-alive, is gone.
const SILENCE: u32 = 60_000;

/// Why the client cannot make connections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoTls {
    /// The provider has a key exchange that is not hybrid, or none. It is refused and not left out:
    /// the program would believe that it is used.
    NotHybrid,
    /// The provider has no cipher suite that can seal the packets of QUIC.
    NoQuic,
    /// The system gave no randomness.
    NoRandomness,
    /// The TLS library refused the settings.
    Refused(String),
}

impl fmt::Display for NoTls {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoTls::NotHybrid => {
                out.write_str("the storage client takes a hybrid key exchange only")
            }
            NoTls::NoQuic => out.write_str("the TLS provider cannot seal the packets of QUIC"),
            NoTls::NoRandomness => out.write_str("the system gave no randomness"),
            NoTls::Refused(why) => write!(out, "the TLS library refused the settings: {why}"),
        }
    }
}

impl std::error::Error for NoTls {}

/// Takes every key that signed its handshake. Whoever that is, he hears nothing before he has proved
/// that he is the node.
#[derive(Debug)]
struct AnyKey(Arc<CryptoProvider>);

impl ServerCertVerifier for AnyKey {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("QUIC is TLS 1.3".to_string()))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        key: &CertificateDer<'_>,
        signed: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature_with_raw_key(
            message,
            &SubjectPublicKeyInfoDer::from(key.as_ref()),
            signed,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

/// The key with which this device says "I do not know this connection any more" (a stateless reset).
struct ResetKey([u8; 32]);

impl HmacKey for ResetKey {
    fn sign(&self, data: &[u8], out: &mut [u8]) {
        // The key has a fixed length, so there is one way to read what is hashed.
        let sum = sha384_parts(&[b"azlin-client-reset-1", &self.0, data]);
        for (byte, sum) in out.iter_mut().zip(sum) {
            *byte = sum;
        }
    }

    fn signature_len(&self) -> usize {
        48
    }

    fn verify(&self, data: &[u8], signature: &[u8]) -> Result<(), CryptoError> {
        let mut wanted = [0u8; 48];
        self.sign(data, &mut wanted);
        if ct_eq(&wanted, signature) {
            Ok(())
        } else {
            Err(CryptoError)
        }
    }
}

/// The settings of a socket.
pub(crate) fn endpoint() -> Result<EndpointConfig, NoTls> {
    let mut key = [0u8; 32];
    OsRng.fill(&mut key).map_err(|_| NoTls::NoRandomness)?;
    Ok(EndpointConfig::new(Arc::new(ResetKey(key))))
}

/// The settings of every connection.
pub(crate) fn connection(provider: &Arc<CryptoProvider>) -> Result<noq::ClientConfig, NoTls> {
    let groups = &provider.kx_groups;
    if groups.is_empty()
        || groups
            .iter()
            .any(|group| !HYBRID.contains(&u16::from(group.name())))
    {
        return Err(NoTls::NotHybrid);
    }
    let refused = |error: rustls::Error| NoTls::Refused(error.to_string());
    let mut tls = ClientConfig::builder_with_provider(Arc::clone(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(refused)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyKey(Arc::clone(provider))))
        .with_no_client_auth();
    tls.alpn_protocols = vec![ALPN.to_vec()];
    tls.enable_sni = false;
    tls.enable_early_data = false;
    tls.resumption = Resumption::disabled();
    let tls = QuicClientConfig::try_from(tls).map_err(|_| NoTls::NoQuic)?;

    let mut transport = TransportConfig::default();
    // The node opens one stream, for its proof, and nothing else.
    transport.max_concurrent_uni_streams(VarInt::from_u32(1));
    transport.max_concurrent_bidi_streams(VarInt::from_u32(0));
    transport.datagram_receive_buffer_size(None);
    // A router forgets a UDP port after about 30 s without a packet. The client closes a connection
    // that nobody uses by itself (`Pool`), so this does not keep one alive for ever.
    transport.keep_alive_interval(Some(KEEP_ALIVE));
    transport.max_idle_timeout(Some(IdleTimeout::from(VarInt::from_u32(SILENCE))));
    let mut config = noq::ClientConfig::new(Arc::new(tls));
    config.transport_config(Arc::new(transport));
    Ok(config)
}
