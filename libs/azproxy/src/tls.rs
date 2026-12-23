//! HTTPS: the certificates, the TLS 1.3 server and its connections are those of `azlin-tls-server` (shared with the web backend of azul).
//! This file puts the settings of azproxy ([`Limits`]) and its failures around them, and names no TLS crate.

use std::sync::Arc;

use azdrive_cli::tools::exit::{self, Failure};
use azlin_tls_server::{Caps, Refused};

pub use azlin_tls_server::{names_host, Came, Certificates, Left, Loaded, Policy, Servers, Shake, Step, TlsConfig, TlsStream, Wire, HSTS_SECONDS, SESSION_CACHE, START_SLACK_SECONDS};

use crate::limits::Limits;

/// A refusal as a failure of the command line; a cap is named with the setting that raises it.
fn failure(exit: i32, refused: Refused) -> Failure {
    let message = match refused.cap {
        Some(cap) => format!("{} (setting {cap})", refused.message),
        None => refused.message,
    };
    Failure::new(exit, refused.code, message)
}

/// Reads and checks a chain and a key ([`azlin_tls_server::load`]). The key exchange `policy` takes no part in this: the key signs with the
/// same algorithms under both, and the argument stays so that the callers name the policy the proxy runs with. A site is a host name, so a
/// certificate that names addresses only is refused here.
///
/// # Errors
///
/// An integrity failure (65) with a sentence for each way the pair is not usable; its code is
/// `certificate-bad`, `certificate-too-big`, `certificate-expired` or `certificate-key`.
pub fn load(chain_pem: &[u8], key_pem: &[u8], limits: &Limits, _policy: Policy, now: u64) -> Result<Loaded, Failure> {
    let caps = Caps { chain_bytes: limits.chain_bytes, chain_certs: limits.chain_certs, key_bytes: limits.key_bytes };
    let loaded = azlin_tls_server::load(chain_pem, key_pem, &caps, now).map_err(|refused| failure(exit::INTEGRITY, refused))?;
    if loaded.facts.names.is_empty() {
        return Err(Failure::new(exit::INTEGRITY, "certificate-bad", "the certificate names no host (it has no subjectAltName with DNS names)"));
    }
    Ok(loaded)
}

/// The first host of the leaf certificate of a chain that can be the name of a site (an exact name, not a wildcard),
/// whether or not the certificate is still valid: where a proxy of the first version, which had one certificate and no
/// host, finds the name of its only site.
#[must_use]
pub fn first_host(chain_pem: &[u8]) -> Option<String> {
    azlin_tls_server::leaf_names(chain_pem).into_iter().find(|name| !name.starts_with("*.") && crate::store::valid_site_name(name))
}

/// The names of the two protocols in the handshake.
pub(crate) static H2: &[u8] = b"h2";
pub(crate) static HTTP_1: &[u8] = b"http/1.1";

/// Whether the client of this connection chose HTTP/2.
#[must_use]
pub fn is_h2(stream: &TlsStream) -> bool {
    stream.protocol() == Some(H2)
}

/// A TLS 1.3 server over `certificates`, offering HTTP/1.1 only ([`azlin_tls_server::server_config`]). A visitor who comes back is known by a
/// ticket that he holds ([`crate::tickets`]).
///
/// # Errors
///
/// A failure (1) if the provider does not take the setup, which a test of every build would have shown.
pub fn server_config(certificates: Arc<Certificates>, policy: Policy) -> Result<TlsConfig, Failure> {
    server_config_with(certificates, policy, &Arc::default())
}

/// [`server_config`] with tickets whose keys somebody else holds, too: the link to the other servers of the network.
///
/// # Errors
///
/// As [`server_config`].
pub fn server_config_with(certificates: Arc<Certificates>, policy: Policy, tickets: &Arc<crate::tickets::Tickets>) -> Result<TlsConfig, Failure> {
    let ticketer = Arc::clone(tickets) as Arc<dyn rustls::server::ProducesTickets>;
    let servers = azlin_tls_server::server_config(certificates, policy).map_err(|refused| failure(exit::FAILED, refused))?;
    Ok(Arc::new(servers.with_tickets(&ticketer)))
}

#[cfg(test)]
#[path = "tls_test.rs"]
mod tests;
