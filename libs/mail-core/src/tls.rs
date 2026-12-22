//! What the mail connections trust: the IMAP sync's TLS, STARTTLS of direct delivery and of a
//! relay, signed-in submission.
//!
//! The host hands in the roots its app trusts as PEM text, one certificate each: AzMail the
//! app's set (`TrustRoots::get_certificates_pem`, the public roots unless the user pinned or
//! distrusted some), the Azlin Bridge the set of its config. Without them the Mozilla roots
//! apply. An account's extra certificate (a test server's) is trusted on top of either.

use std::{
    fmt,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use azlin_tls::{trust::Blocked, ClientTls, TlsRefusal};
use lettre::transport::smtp::client::TlsParameters;
use rustls::client::Resumption;
use rustls::pki_types::{pem::PemObject, CertificateDer};
use rustls_rustcrypto::kx_memory::{Notice, RememberingSessions, KX_HINT_LIFETIME};

/// How many hosts a [`TlsMemory`] remembers the key exchange group of: the IMAP, SMTP and
/// submission servers of one account.
pub const TLS_MEMORY_HOSTS: usize = 64;

/// The key exchange group each mail host took in its last handshake, kept for the life of the
/// program's account object and not for one connection.
///
/// The configurations of the mail connections are built anew for each sync and each send (the
/// roots can change in between), and rustls keeps its memory of a host's group per configuration.
/// A host that does not know the first hybrid group (most do not) then costs a
/// `HelloRetryRequest`, one round trip, on every connection. A [`TlsMemory`] is handed to each
/// configuration instead ([`client_config_remembering`]) and survives them.
///
/// It keeps the groups and no session ticket: every connection is verified in full against the
/// roots it is given, also after the user distrusted a root. It is bounded
/// ([`TLS_MEMORY_HOSTS`]) and forgets a host after 24 hours. A copy shares the memory. There is no
/// global memory: the account object that makes connections owns one.
///
/// Signed-in submission goes through lettre, which builds its own rustls configuration and takes
/// no store. For it the memory keeps the lettre parameters of each outgoing server
/// ([`TlsMemory::submission_parameters`]), built once for the roots they were made for.
///
/// The memory also carries the TLS policy of the account's connections ([`ClientTls`]): the hybrid
/// key exchange groups for every host, and a classical group only for a host the account names
/// ([`TlsMemory::with_policy`]). A host that takes no hybrid group is refused, with its name and
/// the groups in the error ([`refusal_of`]).
#[derive(Clone)]
pub struct TlsMemory {
    sessions: Arc<RememberingSessions>,
    submission: Arc<Mutex<Vec<Submission>>>,
    tls: ClientTls,
}

/// Who named the allowances of [`TlsMemory::new`].
const PRESET_SET_BY: &str = "azlin-mail-core: the account presets";

/// The IMAP and POP3 servers of the account presets ([`crate::account::provider_for`]) that take no
/// hybrid key exchange group, and why. A client that offered only those was refused by each on
/// 14 December 2026. The outgoing servers of the presets are not here: signed-in submission cannot
/// take a classical group for one host ([`crate::submit`]), so naming them could only turn a
/// working connection into a refused one.
static PRESET_CLASSICAL: [(&str, &str); 2] = [
    (
        "outlook.office365.com",
        "Microsoft's IMAP and POP3 server (the Outlook preset) answers TLS 1.2 only: a TLS 1.3 \
         client got a protocol version alert",
    ),
    (
        "imap.mail.me.com",
        "Apple's IMAP server (the iCloud preset) answered a client that offers only hybrid key \
         exchange groups with a handshake failure",
    ),
];

/// The hybrid groups for every host, and nothing believed that a key has signed which the person has blocked: the roots
/// come from the app and hold no intermediates.
fn strict() -> ClientTls {
    ClientTls::strict().blocking(Blocked::of_this_person())
}

/// The policy of a new memory: the hybrid groups for every host, and a classical group for the
/// servers of [`PRESET_CLASSICAL`] and for none else. Each is named with its reason, and the reason
/// is written to the log with every connection that uses one.
fn preset_policy() -> ClientTls {
    let now = azlin_tls::unix_now();
    PRESET_CLASSICAL.iter().fold(strict(), |policy, (host, reason)| {
        let kept = policy.clone();
        policy.allowing(host, reason, PRESET_SET_BY, now).unwrap_or(kept)
    })
}

/// The host name a connection takes when the server is not known before it (direct delivery to the
/// recipient's mail server): only an allowance for every host (`*`) applies to it.
pub const ANY_HOST: &str = "*";

/// The lettre parameters of one outgoing server, and what they were made from.
struct Submission {
    host: String,
    roots: Option<Vec<String>>,
    extra_ca: Option<Vec<u8>>,
    parameters: TlsParameters,
}

impl TlsMemory {
    /// An empty memory, with the hybrid groups for every host and a classical group for the IMAP
    /// and POP3 servers of the presets that take no hybrid one ([`PRESET_CLASSICAL`]).
    #[must_use]
    pub fn new() -> Self {
        Self::with_lifetime(KX_HINT_LIFETIME)
    }

    /// An empty memory that forgets a host after `lifetime` (tests pass a short one).
    #[must_use]
    pub fn with_lifetime(lifetime: Duration) -> Self {
        Self {
            sessions: Arc::new(
                RememberingSessions::kx_only(TLS_MEMORY_HOSTS, lifetime).with_notice(Arc::new(say)),
            ),
            submission: Arc::new(Mutex::new(Vec::new())),
            tls: preset_policy(),
        }
    }

    /// The same memory with the TLS policy `tls`: the hosts it names (`ClientTls::allowing`, with a
    /// reason, from the account's settings) are reached with a classical group too. The memory is
    /// shared with the copies made before.
    #[must_use]
    pub fn with_policy(mut self, tls: ClientTls) -> Self {
        self.tls = tls;
        self
    }

    /// The TLS policy of the connections made with this memory.
    #[must_use]
    pub fn tls(&self) -> &ClientTls {
        &self.tls
    }

    /// How many hosts it remembers now.
    #[must_use]
    pub fn hosts(&self) -> usize {
        self.sessions.memory().hosts()
    }

    /// How many outgoing servers it keeps lettre parameters for now.
    #[must_use]
    pub fn submission_hosts(&self) -> usize {
        self.submission
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// The lettre parameters for the outgoing server `host`: the ones made before for the same
    /// `roots` and `extra_ca` (the bytes of the extra certificate), else those `build` makes,
    /// kept for the next send. A server with other roots than before gets new parameters, and the
    /// old ones are dropped with their sessions: a connection is never resumed under roots it
    /// was not verified with.
    ///
    /// # Errors
    ///
    /// What `build` returns.
    pub fn submission_parameters(
        &self,
        host: &str,
        roots: Option<&[String]>,
        extra_ca: Option<&[u8]>,
        build: impl FnOnce() -> Result<TlsParameters, String>,
    ) -> Result<TlsParameters, String> {
        let mut kept = self.submission.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(found) = kept.iter().find(|s| {
            s.host == host && s.roots.as_deref() == roots && s.extra_ca.as_deref() == extra_ca
        }) {
            return Ok(found.parameters.clone());
        }
        let parameters = build()?;
        kept.retain(|s| s.host != host);
        if kept.len() >= TLS_MEMORY_HOSTS {
            let forgotten = kept.remove(0);
            eprintln!(
                "[azmail][tls] the memory of the outgoing servers is full ({TLS_MEMORY_HOSTS} \
                 hosts); {} is forgotten to make room, and is offered the strongest group first \
                 again",
                forgotten.host
            );
        }
        kept.push(Submission {
            host: host.to_string(),
            roots: roots.map(<[String]>::to_vec),
            extra_ca: extra_ca.map(<[u8]>::to_vec),
            parameters: parameters.clone(),
        });
        drop(kept);
        Ok(parameters)
    }
}

/// What the memory says when it is full: said once by the memory itself.
fn say(notice: &Notice) {
    // `Notice` may get more variants: what this client does not know it does not say.
    let Notice::Full {
        capacity,
        forgotten,
    } = notice
    else {
        return;
    };
    eprintln!(
        "[azmail][tls] the key exchange memory of the mail connections is full ({capacity} hosts); \
         {forgotten} is forgotten to make room, and is offered the strongest group first again \
         (one extra round trip if it knows another)"
    );
}

impl fmt::Debug for TlsMemory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TlsMemory")
            .field("hosts", &self.hosts())
            .finish_non_exhaustive()
    }
}

impl Default for TlsMemory {
    fn default() -> Self {
        Self::new()
    }
}

/// A memory is a cache: it never makes two settings that hold one differ.
impl PartialEq for TlsMemory {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for TlsMemory {}

/// The roots the mail connections trust, PEM text (each entry one or more certificates):
/// exactly these, nothing of the Mozilla set. `None`: the Mozilla roots.
pub type TrustedRoots = Option<Vec<String>>;

/// The certificates of `pems`, each entry at least one; an entry that does not parse is an
/// error naming its place. A connection then fails: it never falls back to the Mozilla roots.
///
/// # Errors
///
/// As above.
pub fn certificates(pems: &[String]) -> Result<Vec<CertificateDer<'static>>, String> {
    let mut certs = Vec::new();
    for (i, pem) in pems.iter().enumerate() {
        let before = certs.len();
        for cert in CertificateDer::pem_slice_iter(pem.as_bytes()) {
            certs.push(cert.map_err(|e| format!("trusted root {i} does not parse: {e:?}"))?);
        }
        if certs.len() == before {
            return Err(format!("trusted root {i} holds no certificate"));
        }
    }
    Ok(certs)
}

/// The root store of `roots` (the Mozilla roots for `None`), with `extra_ca` on top.
///
/// # Errors
///
/// A root or the extra certificate that does not parse.
pub fn root_store(
    roots: Option<&[String]>,
    extra_ca: Option<&Path>,
) -> Result<rustls::RootCertStore, String> {
    let mut store = rustls::RootCertStore::empty();
    match roots {
        Some(pems) => {
            for cert in certificates(pems)? {
                store.add(cert).map_err(|e| format!("trusted root: {e}"))?;
            }
        }
        None => store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned()),
    }
    if let Some(path) = extra_ca {
        let cert = CertificateDer::from_pem_file(path)
            .map_err(|e| format!("the certificate file {}: {e}", path.display()))?;
        store
            .add(cert)
            .map_err(|e| format!("the certificate file {}: {e}", path.display()))?;
    }
    Ok(store)
}

/// A rustls client configuration trusting [`root_store`], with the pure-Rust crypto provider
/// (the one azul's HTTP client uses) and the hybrid key exchange groups only: what the IMAP sync
/// and micromail's STARTTLS take. It has the memory rustls gives every configuration, which ends
/// with the configuration: use [`client_config_remembering`] where a [`TlsMemory`] is at hand.
///
/// # Errors
///
/// As [`root_store`].
pub fn client_config(
    roots: Option<&[String]>,
    extra_ca: Option<&Path>,
) -> Result<Arc<rustls::ClientConfig>, String> {
    Ok(Arc::new(configuration(
        roots,
        extra_ca,
        Arc::new(strict().strict_provider()),
    )?))
}

/// [`client_config`] for the connection to `host`, whose key exchange memory is `memory`: the
/// next configuration made with it starts the handshake with the group each host took in the last
/// connection, whichever configuration that connection used. The groups are the hybrid ones, and
/// the classical groups of an allowance of the memory's policy that names `host` (logged on every
/// use). Pass [`ANY_HOST`] where the server is not known before the connection.
///
/// # Errors
///
/// As [`root_store`].
pub fn client_config_remembering(
    host: &str,
    roots: Option<&[String]>,
    extra_ca: Option<&Path>,
    memory: &TlsMemory,
) -> Result<Arc<rustls::ClientConfig>, String> {
    let mut config = configuration(roots, extra_ca, memory.tls.provider_for(host))?;
    config.resumption = Resumption::store(memory.sessions.clone());
    Ok(Arc::new(config))
}

/// The refusal of `host`, when `error` (an `io::Error` of a stream, a lettre error: anything with
/// a rustls error in its chain) says that the host took none of the hybrid groups and `memory`'s
/// policy has no allowance for it. Its text names the host, the groups and the setting.
#[must_use]
pub fn refusal_of(
    memory: &TlsMemory,
    host: &str,
    error: &(dyn std::error::Error + 'static),
) -> Option<TlsRefusal> {
    memory.tls.explain_chain(host, error)
}

/// The words for `error` of a connection to `host`: the refusal when the host took none of the
/// hybrid groups ([`refusal_of`]), else the error as it is.
#[must_use]
pub fn describe_error(
    memory: &TlsMemory,
    host: &str,
    error: &(dyn std::error::Error + 'static),
) -> String {
    memory.tls.describe(host, error)
}

fn configuration(
    roots: Option<&[String]>,
    extra_ca: Option<&Path>,
    provider: Arc<rustls::crypto::CryptoProvider>,
) -> Result<rustls::ClientConfig, String> {
    let store = root_store(roots, extra_ca)?;
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(store)
        .with_no_client_auth();
    Ok(config)
}

#[cfg(test)]
#[path = "tls_test.rs"]
mod tls_test;
