//! A [`Site`] of the virtual network (a provider simulator, the Cloudflare simulator) on a real
//! port of the loopback, served by the HTTP server of the signer crate. This is the reverse of
//! [`crate::handler_site`]: there a handler of that server is a site, here a site is a handler.
//!
//! The `Host` header of the request becomes the host of the call's address, so that a simulator
//! that answers for two hosts (the provider's API host and its page host) tells them apart the
//! same way on a socket as on the virtual network.

use std::{net::TcpListener, sync::Arc};

use azul_storage::transport::{CallLimits, HttpCall, Method};
use azworkspace_signer::http::{Handler, Request, Response, Server, ServerConfig};

use crate::net::Site;

/// A site as a handler of the HTTP server.
pub struct SiteHandler {
    site: Arc<dyn Site>,
}

impl SiteHandler {
    /// A handler that gives every request to `site`.
    #[must_use]
    pub fn new(site: Arc<dyn Site>) -> SiteHandler {
        SiteHandler { site }
    }
}

impl Handler for SiteHandler {
    fn handle(&self, request: &Request, _now_secs: u64) -> Response {
        let Some(method) = Method::parse(&request.method) else {
            return Response::bytes(405, "text/plain", Vec::new());
        };
        let host = request.header("host").unwrap_or("localhost");
        let target = if request.query.is_empty() { request.path.clone() } else { format!("{}?{}", request.path, request.query) };
        let headers: Vec<(String, String)> = request.headers.iter().filter(|(n, _)| n != "content-type").cloned().collect();
        let call = HttpCall {
            method,
            url: format!("https://{host}{target}"),
            headers,
            body: request.body.clone(),
            content_type: request.header("content-type").unwrap_or_default().to_string(),
            limits: CallLimits::json(),
        };
        let reply = self.site.handle(&call, &request.path, &request.query);
        Response { status: reply.status, headers: reply.headers, body: reply.body }
    }
}

/// Serves `site` on a free port of `127.0.0.1`.
///
/// # Errors
///
/// No port could be bound, or the server thread could not be started.
pub fn serve(site: Arc<dyn Site>) -> std::io::Result<Server> {
    serve_handler(Arc::new(SiteHandler::new(site)))
}

/// Serves `handler` on a free port of `127.0.0.1` (the signing service itself, or a site).
///
/// # Errors
///
/// No port could be bound, or the server thread could not be started.
pub fn serve_handler(handler: Arc<dyn Handler>) -> std::io::Result<Server> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    Server::start(listener, handler, ServerConfig::default())
}
