//! The local stack: the lab of [`crate::lab`] with real sockets. The test DNS server, the signing
//! service and the provider simulator each listen on a port of `127.0.0.1`; the app reaches them
//! over [`LoopbackTransport`], with the names it uses in production (`api.cloudflare.com`,
//! `dash.cloudflare.com`, `workspace.azlin.io`) routed to those ports.
//!
//! [`LocalConfig`] is the one object that says where the stack is: the address of the signing
//! service, the resolver, and the routed names. Production code has none of this: it builds
//! `HttpSigner::production` (https only), the system's resolvers and the real transport. This
//! object is only read from a file the stack wrote, and it refuses anything that is not on this
//! machine, so that a copy of it cannot send a call to the internet.

use std::{net::SocketAddr, sync::Arc};

use azul_storage::transport::{HttpCall, HttpReply, Transport};
use azworkspace_core::{dns::MicroDns, signer_client::HttpSigner};
use azworkspace_signer::http::Server;
use serde_json::{json, Value};

use crate::{
    cloudflare_sim::CloudflareSim,
    dc_sim::{Config, Flavour},
    lab::{Lab, DOMAIN, SERVER_IP},
    loopback::LoopbackTransport,
    net::Site,
    socket_site,
};

/// The format number of the file.
pub const FORMAT: u64 = 1;
/// The name of the signing service in the real world: the return page and the logo are asked there.
pub const SIGNER_HOST: &str = "workspace.azlin.io";
/// The host of the Cloudflare API.
pub const CLOUDFLARE_HOST: &str = "api.cloudflare.com";
/// The token of the Cloudflare account of the stack (a made-up word, valid only there).
pub const CLOUDFLARE_TOKEN: &str = "local-stack-cloudflare-token";

/// Where the local stack is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalConfig {
    /// The address the app posts the link to (`http://127.0.0.1:port/domainconnect/sign`).
    pub signer_url: String,
    /// The resolver: the test DNS server (`127.0.0.1:port`, UDP and TCP).
    pub resolver: SocketAddr,
    /// Names and the loopback address each is routed to.
    pub routes: Vec<(String, SocketAddr)>,
    /// The domain of the user in this stack.
    pub domain: String,
    /// The address of the mail server in this stack.
    pub server_ip: String,
    /// Which provider simulates the user's DNS host: `cloudflare`, `godaddy` or `other`.
    pub provider: String,
    /// A token that the Cloudflare API of the stack accepts, for the way with a token. The zone
    /// of the domain is in that account whatever the provider is.
    pub cloudflare_token: String,
}

/// Why a file is not a local configuration.
fn bad(what: &str) -> String {
    format!("not a local stack file: {what}")
}

impl LocalConfig {
    /// The file the stack writes and a test reads.
    #[must_use]
    pub fn to_json(&self) -> String {
        let routes: Vec<Value> = self.routes.iter().map(|(host, address)| json!({ "host": host, "address": address.to_string() })).collect();
        let value = json!({
            "format": FORMAT,
            "note": "A local stack of Azlin Workspace: everything is on this machine. Nothing here is a real service.",
            "signer_url": self.signer_url,
            "resolver": self.resolver.to_string(),
            "routes": routes,
            "domain": self.domain,
            "server_ip": self.server_ip,
            "provider": self.provider,
            "cloudflare_token": self.cloudflare_token,
        });
        serde_json::to_string_pretty(&value).unwrap_or_default()
    }

    /// Reads the file. Everything in it must be on this machine.
    ///
    /// # Errors
    ///
    /// The text is not the file of a stack, or it names an address outside the loopback.
    pub fn from_json(text: &str) -> Result<LocalConfig, String> {
        let value: Value = serde_json::from_str(text).map_err(|e| bad(&e.to_string()))?;
        if value.get("format").and_then(Value::as_u64) != Some(FORMAT) {
            return Err(bad("format"));
        }
        let text_of = |name: &str| value.get(name).and_then(Value::as_str).map(str::to_string).ok_or_else(|| bad(name));
        let loopback = |name: &str, text: &str| -> Result<SocketAddr, String> {
            let address: SocketAddr = text.parse().map_err(|_| bad(&format!("{name} {text:?} is not an address")))?;
            if address.ip().is_loopback() {
                Ok(address)
            } else {
                Err(bad(&format!("{name} {address} is not on the loopback")))
            }
        };
        let signer_url = text_of("signer_url")?;
        let endpoints = azworkspace_core::cloudflare::Endpoints::local(&signer_url);
        if !signer_url.starts_with("http://") || !endpoints.allows(&signer_url) {
            return Err(bad("signer_url is not http on the loopback"));
        }
        let resolver = loopback("resolver", &text_of("resolver")?)?;
        let mut routes = Vec::new();
        for route in value.get("routes").and_then(Value::as_array).ok_or_else(|| bad("routes"))? {
            let host = route.get("host").and_then(Value::as_str).filter(|h| !h.is_empty() && h.len() <= 253).ok_or_else(|| bad("a route without a host"))?;
            let address = route.get("address").and_then(Value::as_str).ok_or_else(|| bad("a route without an address"))?;
            routes.push((host.to_ascii_lowercase(), loopback("a route", address)?));
        }
        Ok(LocalConfig { signer_url, resolver, routes, domain: text_of("domain")?,
            server_ip: text_of("server_ip")?,
            provider: text_of("provider")?,
            cloudflare_token: text_of("cloudflare_token")?,
        })
    }

    /// The client of the stack: routed names go to their ports.
    ///
    /// # Errors
    ///
    /// A route is not on the loopback (does not happen for a value that was read with [`LocalConfig::from_json`]).
    pub fn transport(&self) -> Result<LoopbackTransport, String> {
        let mut transport = LoopbackTransport::new();
        for (host, address) in &self.routes {
            transport = transport.with_route(host, *address)?;
        }
        Ok(transport)
    }

    /// The app's client of the signing service, pointed at the stack.
    ///
    /// # Errors
    ///
    /// See [`LocalConfig::transport`].
    pub fn signer(&self) -> Result<HttpSigner, String> {
        let http: Arc<dyn Transport> = Arc::new(self.transport()?);
        Ok(HttpSigner::local(http, &self.signer_url))
    }

    /// The app's DNS client, pointed at the test DNS server of the stack.
    #[must_use]
    pub fn dns(&self) -> MicroDns {
        MicroDns { timeout_secs: 2, ..MicroDns::direct(vec![self.resolver.to_string()]) }
    }
}

/// Gives the calls whose path starts with `prefix` to `first` and every other call to `rest`:
/// the Cloudflare API and the Cloudflare Domain Connect API are one host.
struct ByPrefix {
    prefix: String,
    first: Arc<dyn Site>,
    rest: Arc<dyn Site>,
}

impl Site for ByPrefix {
    fn handle(&self, call: &HttpCall, path: &str, query: &str) -> HttpReply {
        if path.starts_with(&self.prefix) {
            self.first.handle(call, path, query)
        } else {
            self.rest.handle(call, path, query)
        }
    }
}

/// The running stack. Dropping it stops the servers.
pub struct LocalStack {
    pub lab: Lab,
    pub config: LocalConfig,
    /// The Cloudflare API of the stack: its zone is the user's domain, its records are mirrored
    /// into the test DNS server.
    pub cloudflare: Arc<CloudflareSim>,
    _servers: Vec<Server>,
}

impl LocalStack {
    /// Starts the stack with this provider.
    ///
    /// # Errors
    ///
    /// A port could not be bound or the signing service could not be set up.
    pub fn start(provider: Config) -> Result<LocalStack, String> {
        let flavour = format!("{:?}", provider.flavour).to_ascii_lowercase();
        let (api_host, api_path, ux_host) = (provider.api_host.to_ascii_lowercase(), provider.api_path.clone(), provider.ux_host.to_ascii_lowercase());
        let is_cloudflare = provider.flavour == Flavour::Cloudflare;
        let lab = Lab::new(provider)?;
        let listen = |what: &str, result: std::io::Result<Server>| result.map_err(|e| format!("{what} cannot listen: {e}"));

        let cloudflare = Arc::new(CloudflareSim::new());
        cloudflare.add_token(CLOUDFLARE_TOKEN);
        cloudflare.add_zone(DOMAIN, "active");
        cloudflare.mirror_into(lab.zone.clone(), 0);

        let signer_server = listen("the signing service", socket_site::serve_handler(lab.signer.clone()))?;
        let provider_site: Arc<dyn Site> = Arc::new(lab.provider.clone());
        let provider_server = listen("the provider simulator", socket_site::serve(provider_site.clone()))?;
        let mut routes = vec![(SIGNER_HOST.to_string(), signer_server.address()), (ux_host, provider_server.address())];
        let mut servers = vec![signer_server, provider_server];
        let cloudflare_site: Arc<dyn Site> = cloudflare.clone();
        let signer_url = format!("http://{}/domainconnect/sign", servers[0].address());
        if is_cloudflare {
            // One host, two APIs: the settings of Domain Connect and the zones and records.
            let both: Arc<dyn Site> = Arc::new(ByPrefix { prefix: api_path, first: provider_site, rest: cloudflare_site });
            let server = listen("the Cloudflare API", socket_site::serve(both))?;
            routes.push((api_host, server.address()));
            servers.push(server);
        } else {
            routes.push((api_host, servers[1].address()));
            let server = listen("the Cloudflare API", socket_site::serve(cloudflare_site))?;
            routes.push((CLOUDFLARE_HOST.to_string(), server.address()));
            servers.push(server);
        }
        let config = LocalConfig {
            signer_url,
            resolver: lab.server.address(),
            routes,
            domain: DOMAIN.to_string(),
            server_ip: SERVER_IP.to_string(),
            provider: flavour,
            cloudflare_token: CLOUDFLARE_TOKEN.to_string(),
        };
        Ok(LocalStack { lab, config, cloudflare, _servers: servers })
    }
}
