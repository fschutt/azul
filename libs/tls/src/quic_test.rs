//! The provider of an endpoint has the key exchange of every other client, and suites that can seal the packets of QUIC.

use rustls::{crypto::CryptoProvider, CipherSuite};

use super::*;

fn groups(provider: &CryptoProvider) -> Vec<u16> {
    provider.kx_groups.iter().map(|group| u16::from(group.name())).collect()
}

#[test]
fn the_key_exchange_is_the_strict_one_and_every_suite_does_quic() {
    let provider = quic_provider();
    assert_eq!(groups(&provider), groups(&strict_provider()));
    assert!(provider.cipher_suites.iter().all(|suite| suite.tls13().is_some_and(|suite| suite.quic.is_some())), "TLS 1.3 with QUIC, nothing else");
    // The first packets of every connection are sealed with this one, by the standard.
    assert!(provider.cipher_suites.iter().any(|suite| suite.suite() == CipherSuite::TLS13_AES_128_GCM_SHA256));
}
