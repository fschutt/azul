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

/// The code a refused connection carries in its diagnostic and in the logs.
pub(crate) const REFUSAL_CODE: &str = "tls-no-post-quantum-group";

/// The groups the client offers, as the diagnostic says them.
pub(crate) const HYBRID_GROUPS_TEXT: &str = "SecP384r1MLKEM1024 (0x11ed), X25519MLKEM768 (0x11ec)";

/// The most hosts one allowance names; a longer list is cut and a diagnostic says so.
pub(crate) const MAX_TLS_CLASSICAL_HOSTS: usize = 64;

/// The hosts a caller named as reachable with a classical key exchange group, and why.
///
/// Every connection of the engine offers the post-quantum hybrid groups only. A host that has none
/// is refused ([`TlsRefused`]), unless the caller named it here: an exact host name, `*.suffix`
/// (every name below `suffix`, not `suffix` itself) or `*` (any host, for a tool that talks to the
/// public web). Each name comes with the caller's reason, and every connection that uses the
/// allowance is logged through [`azul_core::diagnostics`].
#[derive(Debug)]
pub(crate) struct ClassicalHosts {
    names: Vec<String>,
    reason: String,
    setting: &'static str,
}

impl ClassicalHosts {
    /// The allowance of `hosts`, or `None` when there is none: an empty list, or a list without a
    /// reason (an allowance nobody explained is not taken, and the diagnostic says so). `setting` is
    /// the name of the caller's setting, for the diagnostics.
    pub(crate) fn named(
        hosts: &[azul_css::AzString],
        reason: &str,
        setting: &'static str,
    ) -> Option<Arc<Self>> {
        let mut names: Vec<String> = hosts
            .iter()
            .map(|host| host.as_str().trim().to_ascii_lowercase())
            .filter(|host| !host.is_empty())
            .collect();
        if names.is_empty() {
            return None;
        }
        if reason.trim().is_empty() {
            azul_core::diagnostics::emit(format!(
                "[azul][tls] {setting} names {} host(s) without a reason: the allowance is not \
                 taken, and those hosts need a post-quantum hybrid key exchange group ({REFUSAL_CODE})",
                names.len()
            ));
            return None;
        }
        if names.len() > MAX_TLS_CLASSICAL_HOSTS {
            azul_core::diagnostics::emit(format!(
                "[azul][tls] {setting} names {} hosts, above the limit {MAX_TLS_CLASSICAL_HOSTS}: \
                 only the first {MAX_TLS_CLASSICAL_HOSTS} are taken",
                names.len()
            ));
            names.truncate(MAX_TLS_CLASSICAL_HOSTS);
        }
        Some(Arc::new(Self {
            names,
            reason: reason.trim().to_owned(),
            setting,
        }))
    }

    /// Whether the allowance names `host` (a name or an address; brackets and a trailing dot are
    /// ignored, the case too).
    pub(crate) fn names(&self, host: &str) -> bool {
        let host = host
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .trim_end_matches('.')
            .to_ascii_lowercase();
        !host.is_empty() && self.names.iter().any(|name| name_matches(name, &host))
    }

    /// Says through the diagnostics that a connection to `host` may take a classical group.
    pub(crate) fn announce(&self, host: &str) {
        azul_core::diagnostics::emit(format!(
            "[azul][tls] {host}: classical key exchange groups are allowed after the hybrid ones \
             ({}; reason: {}; allowed by {}; weaker-allowed)",
            self.names.join(", "),
            self.reason,
            self.setting
        ));
    }
}

/// Whether `name` (an exact name, `*.suffix` or `*`) matches `host` (lowercase, no dot at the end).
fn name_matches(name: &str, host: &str) -> bool {
    if name == "*" {
        return true;
    }
    match name.strip_prefix("*.") {
        // A label, a dot and the suffix: at least one character before the dot.
        Some(suffix) if !suffix.is_empty() && !suffix.contains('*') => host
            .strip_suffix(suffix)
            .and_then(|head| head.strip_suffix('.'))
            .is_some_and(|label| !label.is_empty()),
        Some(_) => false,
        None => !name.contains('*') && name == host,
    }
}

/// Why a connection was refused before it sent anything: the host took no hybrid group, or the
/// request left the hosts its allowance names. Carried inside a ureq error ([`ureq::Error::Other`])
/// from the transport up to `map_ureq_error`, which makes it a `HttpError::TlsError`.
#[derive(Debug)]
pub(crate) enum TlsRefused {
    /// The handshake with the host failed with an alert that says no group (or version) was
    /// shared, while only the hybrid groups were offered.
    NoGroup { host: String },
    /// A request that was allowed classical groups for its first host went on (a redirect) to a
    /// host the allowance does not name; it is refused without a connection.
    NotNamed { host: String },
}

impl std::fmt::Display for TlsRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoGroup { host } => write!(
                f,
                "{REFUSAL_CODE}: {host} does not take a key exchange group with a post-quantum part \
                 ({HYBRID_GROUPS_TEXT}), and this client does not fall back to a classical group. \
                 The connection was refused and nothing was sent. Only a host that cannot do better \
                 may be named in tls_classical_hosts (HttpRequestConfig::with_tls_classical_hosts, or \
                 HttpClientConfig::with_tls_classical_hosts for a pooled client), with the reason: \
                 that is a weaker choice, logged on every use"
            ),
            Self::NotNamed { host } => write!(
                f,
                "{REFUSAL_CODE}: the request went on to {host}, which the allowance for classical key \
                 exchange groups of this request does not name, so it only offers {host} the hybrid \
                 groups ({HYBRID_GROUPS_TEXT}). The connection was refused. Name the host in \
                 tls_classical_hosts as well, or send the request to it directly"
            ),
        }
    }
}

impl std::error::Error for TlsRefused {}

/// Whether `error` is the answer of a host that shares no group (or no version) with a client that
/// offers hybrid groups only: the alerts a server sends then, and the client's own check of the
/// answer.
pub(crate) fn is_missing_group(error: &ureq::Error) -> bool {
    use rustls::{AlertDescription, Error as Rustls};
    let missing = |e: &Rustls| {
        matches!(
            e,
            Rustls::AlertReceived(
                AlertDescription::HandshakeFailure
                    | AlertDescription::InsufficientSecurity
                    | AlertDescription::ProtocolVersion
                    | AlertDescription::IllegalParameter
            ) | Rustls::PeerIncompatible(_)
        )
    };
    match error {
        ureq::Error::Io(io) => io
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<Rustls>())
            .is_some_and(missing),
        ureq::Error::Rustls(e) => missing(e),
        _ => false,
    }
}

#[cfg(test)]
#[path = "http_tls_test.rs"]
mod http_tls_test;
