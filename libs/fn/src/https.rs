//! HTTPS to the hosts that `reach` of the function names.
//!
//! The connection is encrypted inside the program. The proxy that lets it out sees the name of the host, which has to be one of `reach`, and passes the rest
//! on as bytes that it cannot read.

use std::{
    fmt,
    io::{Read, Write},
    net::TcpStream,
};

use azlin_tls::{agents::Agents, trust::Trust, unix_now, ClientTls};
use ureq::{
    config::Config,
    http::Uri,
    tls::TlsConfig,
    unversioned::{
        resolver::{ResolvedSocketAddrs, Resolver},
        transport::{Buffers, ConnectionDetails, Connector, LazyBuffers, NextTimeout, RustlsConnector, Transport},
    },
    Agent, Error,
};

use crate::{network, Failed, Wrong};

/// The most addresses of one host that are tried.
const MOST_ADDRESSES: usize = 8;

/// A client for HTTPS. The requests are the ones of [`ureq`](crate::ureq).
///
/// ```no_run
/// use azlin_fn::{variable, Call, Https, Wrong};
/// use serde_json::{json, Value};
///
/// /// With `"reach": ["https://api.pay.example"]` in `azproxy.json`.
/// fn checkout_begin(call: &Call) -> Result<Value, Wrong> {
///     let (web, url) = (Https::new(), "https://api.pay.example/v1/orders");
///     let key = variable!(call, "PAY_KEY")?;
///     let mut answer = web.agent(url).post(url).header("Authorization", format!("Bearer {key}")).send_json(&call.input).map_err(|error| web.why(url, &error))?;
///     let order: Value = answer.body_mut().read_json()?;
///     Ok(json!({ "redirect": order["url"] }))
/// }
/// ```
///
/// - An answer with a status from 400 on is an error. `http_status_as_error(false)` at a request gives the answer instead.
/// - A redirect is an answer like any other and is not followed: the key of a request goes to the host that was asked and to nobody else.
/// - `send_json` writes the JSON with line breaks. A request whose body is signed makes the text first, signs it and sends the same text:
///   `let body = call.input.to_string();`, then `.header("X-Signature", sign(&body)).send(&body)`.
/// - How long all of it may take is `time` in the `limits` of the function. The time limits of `ureq` do nothing here.
#[derive(Clone, Debug)]
pub struct Https {
    trust: Trust,
    tls: ClientTls,
}

impl Default for Https {
    fn default() -> Https {
        Https::new()
    }
}

impl Https {
    /// A client that believes the certificate authorities that browsers believe. It only talks to a host with a hybrid key exchange, which nobody can open
    /// later with a quantum computer either.
    #[must_use]
    pub fn new() -> Https {
        Https { trust: Trust::public(), tls: ClientTls::strict() }
    }

    /// A client that believes the authorities `roots` (each a certificate as PEM) and no other: for a host whose certificate comes from an authority of its own.
    ///
    /// # Errors
    ///
    /// [`Failed`] for a text that is no certificate, with its place in the list.
    pub fn believing(roots: &[String]) -> Result<Https, Wrong> {
        Ok(Https { trust: Trust::of(Some(roots), &[]).map_err(Failed)?, tls: ClientTls::strict() })
    }

    /// Also talks to `host` when that host only knows the older key exchange. Whoever records such a connection today may read it one day, so `reason` is a line
    /// of the log each time.
    ///
    /// # Errors
    ///
    /// [`Failed`] for an empty host or an empty reason.
    pub fn also_without_hybrid(self, host: &str, reason: &str) -> Result<Https, Wrong> {
        let tls = self.tls.allowing(host, reason, "the program of the site", unix_now()).map_err(|error| Failed(format!("{host} cannot be allowed: {error}")))?;
        Ok(Https { tls, ..self })
    }

    /// The agent for a request to `url`: `web.agent(url).get(url).call()`.
    #[must_use]
    pub fn agent(&self, url: &str) -> Agent {
        self.agents().for_url(url)
    }

    /// Why a request to `url` failed, for the log: a host that only knows the older key exchange is named with what it lacks.
    #[must_use]
    pub fn why(&self, url: &str, error: &Error) -> Wrong {
        Failed(format!("{url}: {}", self.agents().describe(url, error)))
    }

    fn agents(&self) -> Agents {
        Agents::trusting(&self.trust, self.tls.clone(), agent_with)
    }
}

fn agent_with(tls: TlsConfig) -> Agent {
    let config = Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        // It is read from the variables of the program otherwise.
        .proxy(None)
        .max_redirects(0)
        // The sandbox cannot say whether an open connection is still good, so each request has its own.
        .max_idle_connections(0)
        .build();
    Agent::with_parts(config, WayOut.chain(RustlsConnector::default()), Names)
}

/// The names of the hosts, as the sandbox knows them.
#[derive(Debug)]
struct Names;

impl Resolver for Names {
    fn resolve(&self, uri: &Uri, _: &Config, _: NextTimeout) -> Result<ResolvedSocketAddrs, Error> {
        let host = uri.host().ok_or(Error::HostNotFound)?.trim_start_matches('[').trim_end_matches(']');
        let mut addresses = self.empty();
        for address in network::addresses_of(host, uri.port_u16().unwrap_or(443))?.into_iter().take(MOST_ADDRESSES) {
            addresses.push(address);
        }
        Ok(addresses)
    }
}

/// Opens the connections, in the way of [`connect`](crate::connect).
#[derive(Debug)]
struct WayOut;

impl Connector for WayOut {
    type Out = Line;

    fn connect(&self, details: &ConnectionDetails, _: Option<()>) -> Result<Option<Line>, Error> {
        let stream = network::connect_to_one_of(&details.addrs)?;
        Ok(Some(Line { stream, buffers: LazyBuffers::new(details.config.input_buffer_size(), details.config.output_buffer_size()) }))
    }
}

/// One open connection. The one of `ureq` sets a time limit on the socket, and this target has none to set.
struct Line {
    stream: TcpStream,
    buffers: LazyBuffers,
}

impl fmt::Debug for Line {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Line").finish_non_exhaustive()
    }
}

impl Transport for Line {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, _: NextTimeout) -> Result<(), Error> {
        self.stream.write_all(&self.buffers.output()[..amount])?;
        Ok(())
    }

    fn await_input(&mut self, _: NextTimeout) -> Result<bool, Error> {
        let amount = self.stream.read(self.buffers.input_append_buf())?;
        self.buffers.input_appended(amount);
        Ok(amount > 0)
    }

    fn is_open(&mut self) -> bool {
        false
    }
}

#[cfg(test)]
#[path = "https_test.rs"]
mod tests;
