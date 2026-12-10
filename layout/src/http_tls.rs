//! TLS for the HTTP agents of the engine: the connector with one rustls configuration for the
//! life of an agent, and the memory of the key exchange group each host took.
//!
//! The client offers the post-quantum hybrid groups first and sends the key share of the first one
//! only. A server that knows another group answers with a `HelloRetryRequest`, which costs one round
//! trip. rustls remembers the group the last handshake of a server name ended with and starts the
//! next one with it, but only in the session store of the configuration it connects with. ureq builds
//! a new configuration for every request that has settings of its own (every request here has: the
//! timeouts), so the memory was lost with each request, and the root store was parsed again too.
//!
//! The memory (`kx_memory`) and the ureq connector (`ureq_connector`) are in the provider crate
//! `rustls-rustcrypto-azul`, where the mail client, the bridge and the other HTTP clients of the
//! workspace use them as well. This module is what the engine adds: the limit of hosts
//! ([`capped_hosts`]) and the diagnostic of a full memory ([`azul_core::diagnostics`], said once).
//!
//! The memory belongs to the connector, so to the agent, so to the `HttpClient` that owns the pool.
//! A request without a client makes a new agent and so has no memory.

use std::sync::Arc;

use rustls_rustcrypto::kx_memory::{Notice, RememberingSessions, KX_HINT_LIFETIME};
use rustls_rustcrypto::ureq_connector::MemoryTlsConnector;

use crate::http::MAX_TLS_MEMORY_HOSTS;

/// The setting of `hosts` as the number of hosts a client remembers: at most
/// [`MAX_TLS_MEMORY_HOSTS`]; a larger request is capped and said.
pub(crate) fn capped_hosts(requested: u32) -> usize {
    if requested > MAX_TLS_MEMORY_HOSTS {
        azul_core::diagnostics::emit(format!(
            "[azul][tls] HttpClientConfig::tls_memory_hosts is {requested}, above the limit \
             {MAX_TLS_MEMORY_HOSTS}: the client remembers {MAX_TLS_MEMORY_HOSTS} hosts"
        ));
        return MAX_TLS_MEMORY_HOSTS as usize;
    }
    requested as usize
}

/// What the memory of an HTTP client says about itself.
fn say(notice: &Notice) {
    // `Notice` may get more variants: what this client does not know it does not say.
    let Notice::Full {
        capacity,
        forgotten,
    } = notice
    else {
        return;
    };
    azul_core::diagnostics::emit(format!(
        "[azul][tls] the key exchange memory of an HTTP client is full ({capacity} hosts); \
         {forgotten} is forgotten to make room, and is offered the strongest group first again \
         (one extra round trip if it knows another). The limit is \
         HttpClientConfig::tls_memory_hosts. This is said once per client."
    ));
}

/// The TLS connector of an agent that remembers the key exchange group of `hosts` hosts (0: none)
/// for 24 hours each, and says through the diagnostics when its memory is full.
pub(crate) fn memory_connector(hosts: usize) -> MemoryTlsConnector {
    let sessions = RememberingSessions::new(hosts, KX_HINT_LIFETIME).with_notice(Arc::new(say));
    MemoryTlsConnector::with_sessions(Arc::new(sessions))
}

#[cfg(test)]
#[path = "http_tls_test.rs"]
mod http_tls_test;
