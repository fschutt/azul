//! The ureq agents of a client with a [`ClientTls`] policy (feature `ureq`).
//!
//! One agent offers the hybrid groups only. A second one, built only when the caller named at least
//! one host ([`ClientTls::allowing`]), also offers the classical groups its allowances name. A request
//! goes to the second agent only for a host with an active allowance, and announces the use. Every
//! other host, the whole Azlin service included, goes to the first. A ureq agent has one TLS
//! provider, so a policy for each host takes two agents.
//!
//! One limit: an agent follows a redirect on its own, so a request that starts at a host with an
//! allowance and is redirected to another host stays on the second agent, which offers that host the
//! classical groups too. A caller that follows redirects from such a host builds its agents with the
//! redirects off and follows them with [`Agents::for_url`] for each hop.

use std::{
    fmt,
    sync::{Arc, Mutex, PoisonError},
};

use rustls::crypto::CryptoProvider;

use crate::{
    announce,
    trust::{Blocked, Trust},
    unix_now, ClientTls, TlsRefusal,
};

/// ureq's default connector chain (a CONNECT proxy, then TCP) with one TLS configuration for the
/// agent and the key exchange memory of `hosts` hosts (the owner's fork of `rustls-rustcrypto`):
/// `ureq::Agent::with_parts(config, connector(64), resolver)`. A host that knows `X25519MLKEM768`
/// only costs its `HelloRetryRequest` once for the agent, and not for every request.
pub use rustls_rustcrypto::ureq_connector::connector;

/// The agents of one client. A clone shares the connection pools.
///
/// When the person blocks an authority while the program runs, the agents are made anew: the old ones hold open connections and
/// remember TLS sessions, and neither asks about a key again. A request that is on its way goes on.
#[derive(Clone)]
pub struct Agents {
    make: Arc<dyn Fn(Arc<CryptoProvider>) -> ureq::Agent + Send + Sync>,
    made: Arc<Mutex<Made>>,
    tls: ClientTls,
    /// Why no server is believed ([`Agents::following`]).
    unreadable: Option<String>,
}

struct Made {
    /// The turn of the list they were made in ([`Blocked::turn`]).
    turn: u64,
    strict: ureq::Agent,
    relaxed: Option<ureq::Agent>,
}

impl Made {
    fn new(tls: &ClientTls, make: &dyn Fn(Arc<CryptoProvider>) -> ureq::Agent) -> Made {
        Made {
            turn: tls.turn(),
            strict: make(Arc::new(tls.strict_provider())),
            relaxed: tls.relaxed_provider_at(unix_now()).map(|provider| make(Arc::new(provider))),
        }
    }
}

impl fmt::Debug for Agents {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Agents").field("tls", &self.tls).field("unreadable", &self.unreadable).finish_non_exhaustive()
    }
}

impl Agents {
    /// The agents for `tls`: `make` builds one agent around the provider it is given (the
    /// caller's roots, timeouts, resolver and connector). It is called once for the strict
    /// provider, once more for the relaxed one when `tls` has an active allowance, and again when what is blocked changed.
    #[must_use]
    pub fn new(tls: ClientTls, make: impl Fn(Arc<CryptoProvider>) -> ureq::Agent + Send + Sync + 'static) -> Agents {
        Agents { made: Arc::new(Mutex::new(Made::new(&tls, &make))), make: Arc::new(make), tls, unreadable: None }
    }

    /// The agents of a client that believes what `trust` says: `make` builds one agent around the TLS configuration
    /// it is given, with the roots and without the blocked keys. The way for every client of ours that talks to
    /// the public web or to a server the person names (`trust_gate.rs`): neither half can be left out.
    ///
    /// `trust` is an error when what the person set cannot be read ([`Trust::of_this_person`]): no server is
    /// believed then, and [`Agents::describe`] says why. Requests without TLS go on.
    #[must_use]
    pub fn following(
        trust: Result<Trust, String>,
        tls: ClientTls,
        make: impl Fn(ureq::tls::TlsConfig) -> ureq::Agent + Send + Sync + 'static,
    ) -> Agents {
        let (trust, unreadable) = match trust {
            Ok(trust) => (trust, None),
            Err(why) => (Trust { blocked: Blocked::everything(), ..Trust::public() }, Some(why)),
        };
        let Trust { roots, blocked } = trust;
        let agents = Agents::new(tls.blocking(blocked), move |provider| {
            make(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::Rustls)
                    .unversioned_rustls_crypto_provider(provider)
                    .root_certs(roots.clone())
                    .build(),
            )
        });
        Agents { unreadable, ..agents }
    }

    /// [`Agents::following`] for a client that has its `trust` from somewhere else (its app, a test's root).
    #[must_use]
    pub fn trusting(trust: &Trust, tls: ClientTls, make: impl Fn(ureq::tls::TlsConfig) -> ureq::Agent + Send + Sync + 'static) -> Agents {
        Agents::following(Ok(trust.clone()), tls, make)
    }

    /// The agents of a client that has no allowance: the hosts of the Azlin service, and every
    /// client that never reaches a host that has no hybrid group.
    #[must_use]
    pub fn strict(make: impl Fn(Arc<CryptoProvider>) -> ureq::Agent + Send + Sync + 'static) -> Agents {
        Agents::new(ClientTls::strict(), make)
    }

    /// Why no server is believed now: what the person has blocked cannot be read.
    #[must_use]
    pub fn unreadable(&self) -> Option<String> {
        self.unreadable.clone().or_else(|| self.tls.blocked.unreadable())
    }

    /// The policy.
    #[must_use]
    pub fn policy(&self) -> &ClientTls {
        &self.tls
    }

    /// The agent for a request to `url`: the relaxed one for a host with an active allowance (the
    /// use is announced), the strict one for every other host and for a URL with no host.
    #[must_use]
    pub fn for_url(&self, url: &str) -> ureq::Agent {
        self.agent_for_host(&host_of(url).unwrap_or_default())
    }

    /// The agent for a request to `host`: the relaxed one for a host with an active allowance (the
    /// use is announced), the strict one for every other host.
    #[must_use]
    pub fn agent_for_host(&self, host: &str) -> ureq::Agent {
        let mut made = self.made.lock().unwrap_or_else(PoisonError::into_inner);
        if made.turn != self.tls.turn() {
            *made = Made::new(&self.tls, &*self.make);
        }
        let Some(relaxed) = made.relaxed.as_ref().filter(|_| !host.is_empty()) else {
            return made.strict.clone();
        };
        match self.tls.groups_for(host).rule_use {
            Some(used) => {
                announce(&used);
                relaxed.clone()
            }
            None => made.strict.clone(),
        }
    }

    /// The refusal of the host of `url`, when `error` says it took none of the hybrid groups.
    #[must_use]
    pub fn refusal(&self, url: &str, error: &ureq::Error) -> Option<TlsRefusal> {
        let host = host_of(url)?;
        let found = match error {
            ureq::Error::Rustls(found) => found,
            ureq::Error::Io(io) => io.get_ref()?.downcast_ref::<rustls::Error>()?,
            _ => return None,
        };
        self.tls.explain(&host, found)
    }

    /// The words for `error` of a request to `url`: the refusal (the host and the groups) when the
    /// host took no hybrid group, else the error as it is.
    #[must_use]
    pub fn describe(&self, url: &str, error: &ureq::Error) -> String {
        match (self.refusal(url, error), self.unreadable()) {
            (Some(refusal), _) => refusal.to_string(),
            (None, Some(why)) if error.to_string().contains("invalid peer certificate") => why,
            (None, _) => self.tls.with_the_list(error.to_string()),
        }
    }
}

/// The host a URL names, as ureq reads it: `None` for a URL that has none.
#[must_use]
pub fn host_of(url: &str) -> Option<String> {
    let uri: ureq::http::Uri = url.parse().ok()?;
    uri.host().map(|host| host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase())
}

#[cfg(test)]
#[path = "agents_test.rs"]
mod agents_test;
