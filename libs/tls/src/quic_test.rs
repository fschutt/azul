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

/// The numbers of the classical groups in the registry of TLS: P-256, P-384, P-521, X25519 and X448. A recorded connection with one of them can be read by
/// whoever has a quantum computer later.
#[test]
fn no_classical_group_is_in_it() {
    let offered = groups(&quic_provider());
    assert!(!offered.is_empty(), "an endpoint without a group connects to nobody");
    for classical in [0x0017, 0x0018, 0x0019, 0x001D, 0x001E] {
        assert!(!offered.contains(&classical), "the classical group {classical:#06x} is offered");
    }
    // and nothing that is neither: every group is one of the hybrids of ML-KEM
    assert!(offered.iter().all(|group| [0x11EB, 0x11EC, 0x11ED].contains(group)), "{offered:x?}");
}
