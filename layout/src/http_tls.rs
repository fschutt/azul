//! TLS for the HTTP agents of the engine: one rustls client configuration for the life of an agent,
//! and the memory of the key exchange group each host took.
//!
//! The client offers the post-quantum hybrid groups first and sends the key share of the first one
//! only. A server that knows another group answers with a `HelloRetryRequest`, which costs one round
//! trip. rustls remembers the group the last handshake of a server name ended with and starts the
//! next one with it, but only in the session store of the configuration it connects with. ureq builds
//! a new configuration for every request that has settings of its own (every request here has: the
//! timeouts), so the memory was lost with each request, and the root store was parsed again too.
//!
//! The agents are made with [`MemoryTlsConnector`] instead of ureq's TLS connector. It builds the
//! configuration once, and the session store of that configuration is [`RememberingSessions`]:
//!
//! - A host is remembered only after a handshake with it ended (rustls tells the store then).
//! - At most `hosts` are remembered; the one set longest ago is forgotten for a new one, and the
//!   first time that happens is said once ([`azul_core::diagnostics`]).
//! - A host is remembered for [`KX_HINT_LIFETIME`] (24 hours). After that the first group of the
//!   provider (the strongest) is offered again, so a server that learned it is found again.
//!
//! The memory belongs to the connector, so to the agent, so to the `HttpClient` that owns the pool.
//! A request without a client makes a new agent and so has no memory.

use std::collections::HashMap;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rustls::client::{
    ClientSessionMemoryCache, ClientSessionStore, Resumption, Tls12ClientSessionValue,
    Tls13ClientSessionValue,
};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection, NamedGroup, RootCertStore, StreamOwned};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, LazyBuffers, NextTimeout, RustlsConnector, Transport,
    TransportAdapter,
};
use ureq::Error;

use crate::http::MAX_TLS_MEMORY_HOSTS;

/// How long a host's group is trusted before the strongest group is offered again.
pub(crate) const KX_HINT_LIFETIME: Duration = Duration::from_hours(24);

/// The tickets rustls keeps per host (its own limit, see `ClientSessionMemoryCache::new`).
const TICKETS_PER_HOST: usize = 8;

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

/// A group a host took, when it was set, and its place in the order of setting.
#[derive(Debug, Clone, Copy)]
struct Hint {
    group: NamedGroup,
    set: Instant,
    order: u64,
}

/// What the memory holds, behind its lock.
#[derive(Debug, Default)]
struct Hints {
    by_host: HashMap<ServerName<'static>, Hint>,
    /// The order of the next hint set.
    counter: u64,
    /// Hosts forgotten to make room.
    evicted: u64,
    /// Whether the first eviction was said.
    said: bool,
}

/// The key exchange group each host took in its last handshake: bounded, and forgetting.
#[derive(Debug)]
pub(crate) struct KxMemory {
    capacity: usize,
    lifetime: Duration,
    hints: Mutex<Hints>,
}

impl KxMemory {
    /// A memory of at most `capacity` hosts (0 remembers none), each kept for `lifetime`.
    pub(crate) fn new(capacity: usize, lifetime: Duration) -> Self {
        Self {
            capacity,
            lifetime,
            hints: Mutex::new(Hints::default()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Hints> {
        // A hint is a hint: whatever a panicking thread left is as good as any.
        self.hints.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Remember that `host` took `group`, at `now`.
    pub(crate) fn remember(&self, host: ServerName<'static>, group: NamedGroup, now: Instant) {
        if self.capacity == 0 {
            return;
        }
        let mut said_for = None;
        {
            let mut hints = self.lock();
            hints.counter += 1;
            let order = hints.counter;
            if !hints.by_host.contains_key(&host) && hints.by_host.len() >= self.capacity {
                // What is out of date goes first; if that frees nothing, the oldest hint goes.
                let lifetime = self.lifetime;
                hints
                    .by_host
                    .retain(|_, hint| now.saturating_duration_since(hint.set) < lifetime);
                if hints.by_host.len() >= self.capacity {
                    let oldest = hints
                        .by_host
                        .iter()
                        .min_by_key(|(_, hint)| hint.order)
                        .map(|(name, _)| name.clone());
                    if let Some(oldest) = oldest {
                        hints.by_host.remove(&oldest);
                        hints.evicted += 1;
                        if !hints.said {
                            hints.said = true;
                            said_for = Some(oldest);
                        }
                    }
                }
            }
            hints.by_host.insert(
                host,
                Hint {
                    group,
                    set: now,
                    order,
                },
            );
        }
        if let Some(forgotten) = said_for {
            azul_core::diagnostics::emit(format!(
                "[azul][tls] the key exchange memory of an HTTP client is full ({} hosts); \
                 {} is forgotten to make room, and is offered the strongest group first again \
                 (one extra round trip if it knows another). The limit is \
                 HttpClientConfig::tls_memory_hosts. This is said once per client.",
                self.capacity,
                forgotten.to_str()
            ));
        }
    }

    /// The group `host` took, unless it was set `lifetime` or longer before `now`.
    pub(crate) fn recall(&self, host: &ServerName<'_>, now: Instant) -> Option<NamedGroup> {
        if self.capacity == 0 {
            return None;
        }
        let key = host.to_owned();
        let mut hints = self.lock();
        let hint = *hints.by_host.get(&key)?;
        let expired = now.saturating_duration_since(hint.set) >= self.lifetime;
        if expired {
            hints.by_host.remove(&key);
        }
        drop(hints);
        (!expired).then_some(hint.group)
    }

    /// How many hosts are remembered now.
    #[cfg(test)]
    pub(crate) fn hosts(&self) -> usize {
        self.lock().by_host.len()
    }

    /// How many hosts were forgotten to make room.
    #[cfg(test)]
    pub(crate) fn evicted(&self) -> u64 {
        self.lock().evicted
    }
}

/// The session store of the agent's configuration: rustls' own memory for tickets, and a
/// [`KxMemory`] for the groups.
pub(crate) struct RememberingSessions {
    memory: KxMemory,
    tickets: ClientSessionMemoryCache,
}

impl RememberingSessions {
    /// A store for `hosts` hosts, groups kept for `lifetime`.
    pub(crate) fn new(hosts: usize, lifetime: Duration) -> Self {
        Self {
            memory: KxMemory::new(hosts, lifetime),
            tickets: ClientSessionMemoryCache::new(hosts.saturating_mul(TICKETS_PER_HOST)),
        }
    }

    #[cfg(test)]
    pub(crate) fn memory(&self) -> &KxMemory {
        &self.memory
    }
}

impl fmt::Debug for RememberingSessions {
    // The tickets hold key material of sessions: they are not printed.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RememberingSessions")
            .field("memory", &self.memory)
            .finish_non_exhaustive()
    }
}

impl ClientSessionStore for RememberingSessions {
    fn set_kx_hint(&self, server_name: ServerName<'static>, group: NamedGroup) {
        self.memory.remember(server_name, group, Instant::now());
    }

    fn kx_hint(&self, server_name: &ServerName<'_>) -> Option<NamedGroup> {
        self.memory.recall(server_name, Instant::now())
    }

    fn set_tls12_session(&self, server_name: ServerName<'static>, value: Tls12ClientSessionValue) {
        self.tickets.set_tls12_session(server_name, value);
    }

    fn tls12_session(&self, server_name: &ServerName<'_>) -> Option<Tls12ClientSessionValue> {
        self.tickets.tls12_session(server_name)
    }

    fn remove_tls12_session(&self, server_name: &ServerName<'static>) {
        self.tickets.remove_tls12_session(server_name);
    }

    fn insert_tls13_ticket(
        &self,
        server_name: ServerName<'static>,
        value: Tls13ClientSessionValue,
    ) {
        self.tickets.insert_tls13_ticket(server_name, value);
    }

    fn take_tls13_ticket(
        &self,
        server_name: &ServerName<'static>,
    ) -> Option<Tls13ClientSessionValue> {
        self.tickets.take_tls13_ticket(server_name)
    }
}

/// The configuration built from the first request's TLS settings, and a hash of them.
#[derive(Debug)]
struct Built {
    settings: u64,
    config: Arc<ClientConfig>,
}

fn hash_of(tls: &TlsConfig) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    tls.hash(&mut hasher);
    hasher.finish()
}

/// ureq's TLS connector with one long-lived configuration and the memory of [`RememberingSessions`].
///
/// It takes what the engine's agents use: rustls, pinned or listed root certificates, no client
/// certificate, verification on. Everything else (verification switched off, the Mozilla or platform
/// roots, a client certificate, settings that differ from the first request's) goes to ureq's own
/// connector, so it works as it always did, without the memory.
#[derive(Debug)]
pub(crate) struct MemoryTlsConnector {
    sessions: Arc<RememberingSessions>,
    built: Mutex<Option<Built>>,
    own: RustlsConnector,
}

impl MemoryTlsConnector {
    /// A connector remembering `hosts` hosts (0: none).
    pub(crate) fn new(hosts: usize) -> Self {
        Self::with_lifetime(hosts, KX_HINT_LIFETIME)
    }

    pub(crate) fn with_lifetime(hosts: usize, lifetime: Duration) -> Self {
        Self {
            sessions: Arc::new(RememberingSessions::new(hosts, lifetime)),
            built: Mutex::new(None),
            own: RustlsConnector::default(),
        }
    }

    /// The configuration for `tls`, built on first use; `None` where this connector does not serve
    /// the settings.
    fn config_for(&self, tls: &TlsConfig) -> Result<Option<Arc<ClientConfig>>, Error> {
        let RootCerts::Specific(certs) = tls.root_certs() else {
            return Ok(None);
        };
        if tls.provider() != TlsProvider::Rustls
            || tls.client_cert().is_some()
            || tls.disable_verification()
        {
            return Ok(None);
        }
        let settings = hash_of(tls);
        let mut built = self.built.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(built) = built.as_ref() {
            return Ok((built.settings == settings).then(|| built.config.clone()));
        }
        let provider = tls
            .unversioned_rustls_crypto_provider()
            .clone()
            .unwrap_or_else(|| Arc::new(rustls_rustcrypto::provider_hybrid()));
        let mut roots = RootCertStore::empty();
        let _ = roots
            .add_parsable_certificates(certs.iter().map(|cert| CertificateDer::from(cert.der())));
        let mut config = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(rustls::ALL_VERSIONS)
            .map_err(Error::Rustls)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        config.enable_sni = tls.use_sni();
        config.resumption = Resumption::store(self.sessions.clone());
        let config = Arc::new(config);
        *built = Some(Built {
            settings,
            config: config.clone(),
        });
        drop(built);
        Ok(Some(config))
    }

    /// The memory behind the configuration.
    #[cfg(test)]
    pub(crate) fn sessions(&self) -> &Arc<RememberingSessions> {
        &self.sessions
    }
}

impl<In: Transport> Connector<In> for MemoryTlsConnector {
    type Out = Box<dyn Transport>;

    fn connect(
        &self,
        details: &ConnectionDetails<'_>,
        chained: Option<In>,
    ) -> Result<Option<Self::Out>, Error> {
        let Some(transport) = chained else {
            // Nothing below made a connection: there is nothing to wrap.
            return Ok(None);
        };
        // Only HTTPS over a transport that is not TLS already is wrapped.
        if !details.needs_tls() || transport.is_tls() {
            return Ok(Some(Box::new(transport)));
        }
        let Some(config) = self.config_for(details.config.tls_config())? else {
            return Ok(self
                .own
                .connect(details, Some(transport))?
                .map(|out| -> Box<dyn Transport> { Box::new(out) }));
        };
        let host = details
            .uri
            .host()
            .unwrap_or_default()
            .trim_start_matches('[')
            .trim_end_matches(']');
        let name = ServerName::try_from(host)
            .map_err(|_| Error::Tls("the host name is not a valid TLS server name"))?
            .to_owned();
        let connection = ClientConnection::new(config, name).map_err(Error::Rustls)?;
        let below: Box<dyn Transport> = Box::new(transport);
        let stream = StreamOwned {
            conn: connection,
            sock: TransportAdapter::new(below, details.current_time.clone()),
        };
        let buffers = LazyBuffers::new(
            details.config.input_buffer_size(),
            details.config.output_buffer_size(),
        );
        Ok(Some(Box::new(MemoryTlsTransport { buffers, stream })))
    }
}

/// A TLS transport over the transport below it (the same as ureq's, on [`MemoryTlsConnector`]'s
/// configuration).
struct MemoryTlsTransport {
    buffers: LazyBuffers,
    stream: StreamOwned<ClientConnection, TransportAdapter>,
}

impl Transport for MemoryTlsTransport {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), Error> {
        self.stream.sock.set_timeout(timeout);
        let output = &self.buffers.output()[..amount];
        self.stream.write_all(output)?;
        Ok(())
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, Error> {
        self.stream.sock.set_timeout(timeout);
        let input = self.buffers.input_append_buf();
        let amount = self.stream.read(input)?;
        self.buffers.input_appended(amount);
        Ok(amount > 0)
    }

    fn is_open(&mut self) -> bool {
        self.stream.sock.get_mut().is_open()
    }

    fn is_tls(&self) -> bool {
        true
    }
}

impl fmt::Debug for MemoryTlsTransport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MemoryTlsTransport")
            .field("chained", &self.stream.sock.inner())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
#[path = "http_tls_test.rs"]
mod http_tls_test;
