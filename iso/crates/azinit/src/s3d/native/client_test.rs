//! A client for the tests of the door. It asks by hand, byte by byte, so that a test can also do what
//! no honest client does. The client of the apps is `libs/storage-client`.

use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use azlin_proto::contract4::native::{ResponsePrefix, Status, RESPONSE_PREFIX_BYTES};
use azlin_wire::open::ALPN;
use azlin_wire::question::Question;
use noq::crypto::rustls::QuicClientConfig;
use noq::{Connection, ConnectionError, Endpoint, RecvStream, SendStream, TransportConfig, VarInt};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::Resumption;
use rustls::crypto::{verify_tls13_signature_with_raw_key, CryptoProvider};
use rustls::pki_types::{CertificateDer, ServerName, SubjectPublicKeyInfoDer, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};

use super::between::EXPORTER_BYTES;

/// The label of the tests that open a door without the keys of a node.
pub(crate) const LABEL: &[u8] = b"EXPORTER-azlin-test";

/// How long a test waits for what has to come.
pub(crate) const SOON: Duration = Duration::from_secs(20);

/// Takes every key: which node it is says the proof that follows.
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
        Err(rustls::Error::General("TLS 1.2".to_string()))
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

/// An answer that came whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Got {
    pub(crate) status: Status,
    pub(crate) header: Vec<u8>,
    pub(crate) body: Vec<u8>,
}

/// One connection to a door.
pub(crate) struct Client {
    // the socket of the connection
    _endpoint: Endpoint,
    pub(crate) connection: Connection,
}

impl Client {
    /// Connects, and reads nothing yet.
    pub(crate) async fn connect(to: SocketAddr) -> Result<Client, ConnectionError> {
        Client::connect_with(to, crate::s3d::cluster::tls::hybrid_provider()).await
    }

    pub(crate) async fn connect_with(
        to: SocketAddr,
        provider: CryptoProvider,
    ) -> Result<Client, ConnectionError> {
        let provider = Arc::new(provider);
        let mut tls = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AnyKey(provider)))
            .with_no_client_auth();
        tls.alpn_protocols = vec![ALPN.to_vec()];
        tls.enable_sni = false;
        tls.resumption = Resumption::disabled();
        let mut config = noq::ClientConfig::new(Arc::new(QuicClientConfig::try_from(tls).unwrap()));
        let mut transport = TransportConfig::default();
        transport.max_concurrent_uni_streams(VarInt::from_u32(1));
        config.transport_config(Arc::new(transport));
        let endpoint = Endpoint::client(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
        let connection = endpoint.connect_with(config, to, "node").unwrap().await?;
        Ok(Client {
            _endpoint: endpoint,
            connection,
        })
    }

    /// The proof that the node sends first.
    pub(crate) async fn proof(&self) -> Vec<u8> {
        let proof = async {
            let mut stream = self.connection.accept_uni().await.unwrap();
            stream.read_to_end(64 << 10).await.unwrap()
        };
        tokio::time::timeout(SOON, proof).await.unwrap()
    }

    pub(crate) fn exporter(&self, label: &[u8]) -> [u8; EXPORTER_BYTES] {
        let mut value = [0; EXPORTER_BYTES];
        self.connection
            .export_keying_material(&mut value, label, b"")
            .unwrap();
        value
    }

    /// Opens a stream and writes `bytes` on it.
    pub(crate) async fn begin(&self, bytes: &[u8]) -> (SendStream, RecvStream) {
        let (mut send, receive) = self.connection.open_bi().await.unwrap();
        send.write_all(bytes).await.unwrap();
        (send, receive)
    }

    /// Asks one question and waits for the whole answer.
    pub(crate) async fn ask(&self, question: impl Into<Question>, body: &[u8]) -> Got {
        self.ask_bytes(&written(question, body)).await
    }

    /// The same with bytes that need not be a question.
    pub(crate) async fn ask_bytes(&self, bytes: &[u8]) -> Got {
        let asked = async {
            let (mut send, receive) = self.connection.open_bi().await.unwrap();
            // the node may answer and stop the rest before all of it was sent
            let _ = send.write_all(bytes).await;
            let _ = send.finish();
            answer(receive).await.expect("an answer that came whole")
        };
        tokio::time::timeout(SOON, asked).await.expect("an answer")
    }

    /// With which code the node closed the connection.
    pub(crate) async fn closed_with(&self) -> u64 {
        let end = tokio::time::timeout(SOON, self.connection.closed()).await;
        match end.expect("the end of the connection") {
            ConnectionError::ApplicationClosed(close) => {
                assert!(close.reason.is_empty(), "the reason says something");
                close.error_code.into_inner()
            }
            other => panic!("{other}"),
        }
    }
}

/// A question as it goes over the wire.
pub(crate) fn written(question: impl Into<Question>, body: &[u8]) -> Vec<u8> {
    let mut bytes = question.into().start().unwrap();
    bytes.extend_from_slice(body);
    bytes
}

/// Reads one answer to its end. `None`: it was cut.
pub(crate) async fn answer(mut from: RecvStream) -> Option<Got> {
    let all = from.read_to_end(256 << 20).await.ok()?;
    let prefix = ResponsePrefix::parse(&all).unwrap();
    let end = RESPONSE_PREFIX_BYTES + prefix.header_len as usize;
    Some(Got {
        status: prefix.status,
        header: all[RESPONSE_PREFIX_BYTES..end].to_vec(),
        body: all[end..].to_vec(),
    })
}
