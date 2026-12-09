//! Any [`Handler`] of the signer crate's HTTP server as a [`Site`] on the virtual network. The signing
//! service (and its static pages: the logo and the return page) answer the app's real client
//! (`azworkspace_core::signer_client::HttpSigner`) without a socket.

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use azul_storage::transport::{HttpCall, HttpReply};
use azworkspace_signer::http::{Handler, Request};

use crate::net::Site;

/// A handler behind a host of the virtual network.
pub struct HandlerSite {
    handler: Arc<dyn Handler>,
    client: String,
}

impl HandlerSite {
    /// A site whose requests are counted as coming from `client` (the rate limit's key).
    #[must_use]
    pub fn new(handler: Arc<dyn Handler>, client: &str) -> HandlerSite {
        HandlerSite { handler, client: client.to_string() }
    }
}

impl Site for HandlerSite {
    fn handle(&self, call: &HttpCall, path: &str, query: &str) -> HttpReply {
        let mut headers: Vec<(String, String)> = call.headers.iter().map(|(n, v)| (n.to_ascii_lowercase(), v.clone())).collect();
        if !call.content_type.is_empty() {
            headers.push(("content-type".to_string(), call.content_type.clone()));
        }
        let request = Request {
            method: format!("{:?}", call.method).to_ascii_uppercase(),
            path: path.to_string(),
            query: query.to_string(),
            headers,
            body: call.body.clone(),
            client: self.client.clone(),
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let response = self.handler.handle(&request, now);
        HttpReply { status: response.status, headers: response.headers, body: if request.method == "HEAD" { Vec::new() } else { response.body } }
    }
}
