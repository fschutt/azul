//! The provider for QUIC, which iroh runs on.
//!
//! The provider of the rest of the tree cannot do QUIC: none of its cipher suites says how a packet is sealed (`quic: None` in
//! `rustls-rustcrypto-azul` 0.1.5), so an iroh endpoint with it does not even start. What decides whether a recorded connection can be read later is the
//! key exchange, and that is the strict one here as everywhere: the hybrid groups and nothing else. Only the sealing of the packets, with a key that this
//! exchange made, is done by ring, which iroh brings and does it with anyway.
//!
//! An endpoint with this provider connects to none without a hybrid group, a relay over HTTPS included: the server of `iroh-relay` 1.6.0 does its TLS with the
//! groups of ring, which are classical, so it is not reached as it is.

use rustls::crypto::CryptoProvider;

use crate::strict_provider;

/// [`strict_provider`] for an endpoint of QUIC: the same key exchange groups, TLS 1.3 only, and cipher suites that seal the packets of QUIC.
#[must_use]
pub fn quic_provider() -> CryptoProvider {
    let mut cipher_suites = rustls::crypto::ring::default_provider().cipher_suites;
    cipher_suites.retain(|suite| suite.tls13().is_some_and(|suite| suite.quic.is_some()));
    CryptoProvider { cipher_suites, ..strict_provider() }
}

#[cfg(test)]
#[path = "quic_test.rs"]
mod tests;
