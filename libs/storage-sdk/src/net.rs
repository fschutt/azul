//! How a request of the engine reaches the network: through the HTTP client of the host program.
//!
//! The host sends one request and answers what came back ([`HttpSender`]). Everything that has to be
//! decided about a request is decided here, once for every host: which servers it may go to, how long it
//! may take, how much its answer may weigh, and that no secret of its URL gets into an error.

use std::{sync::Arc, time::Duration};

use azul_storage::{
    scrub::scrub_url,
    transport::DNS_FAILED,
    trust::{self, TrustClass},
    HttpCall, HttpReply, Transport,
};

/// One request, as the client of the host sends it: with these headers and to this URL, and nowhere else.
/// Its signature is for that one address, so a redirect is an answer and is not followed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpRequest {
    /// The verb: `GET`, `HEAD`, `PUT`, `POST` or `DELETE`.
    pub method: &'static str,
    /// The URL. It may hold a signature: no log.
    pub url: String,
    /// The headers, without `Host` and `Content-Type`.
    pub headers: Vec<(String, String)>,
    /// The body, empty for none.
    pub body: Vec<u8>,
    /// The type of the body, empty for none.
    pub content_type: String,
    /// How many seconds the whole request may take.
    pub timeout_secs: u64,
    /// How many seconds sending the body may take. 0: as long as the whole request.
    pub send_timeout_secs: u64,
    /// How many seconds the body of the answer may take. 0: as long as the whole request.
    pub recv_timeout_secs: u64,
    /// The most bytes of the answer. A longer one is an error, never cut. 0: no limit.
    pub max_answer: u64,
}

/// What a server answered, whatever its status.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HttpAnswer {
    /// The status.
    pub status: u16,
    /// The headers.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Vec<u8>,
}

/// Why there is no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HttpFailure {
    /// The name of the server did not resolve.
    NoSuchHost(String),
    /// It took too long.
    TimedOut,
    /// Anything else, as a sentence.
    Other(String),
}

/// The HTTP client of the host program. It blocks until the answer is there.
pub trait HttpSender: Send + Sync {
    /// Sends `request` once.
    ///
    /// # Errors
    ///
    /// When no answer came. A status like 404 is an answer.
    fn send(&self, request: HttpRequest) -> Result<HttpAnswer, HttpFailure>;
}

/// [`HttpSender`] for the engine.
pub(crate) struct HostTransport(pub(crate) Arc<dyn HttpSender>);

/// Whole seconds, at least one: 0 stands for "no limit".
fn secs(time: Duration) -> u64 {
    time.as_secs().saturating_add(u64::from(time.subsec_nanos() > 0)).max(1)
}

impl Transport for HostTransport {
    fn trust_class(&self) -> TrustClass {
        TrustClass::Foreign
    }

    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        trust::admits(self.trust_class(), &call.url, trust::test_build())?;
        let budget = call.budget();
        let request = HttpRequest {
            method: call.method.as_str(),
            url: call.url.clone(),
            headers: call.headers.clone(),
            body: call.body.clone(),
            content_type: call.content_type.clone(),
            timeout_secs: secs(budget.overall),
            send_timeout_secs: budget.send_body.map_or(0, secs),
            recv_timeout_secs: budget.recv_body.map_or(0, secs),
            max_answer: if budget.max_answer == u64::MAX { 0 } else { budget.max_answer },
        };
        match self.0.send(request) {
            Ok(answer) => Ok(HttpReply { status: answer.status, headers: answer.headers, body: answer.body }),
            // The client may name the URL it tried.
            Err(HttpFailure::NoSuchHost(why)) => Err(format!("{DNS_FAILED}: {}", scrub_url(&why))),
            Err(HttpFailure::TimedOut) => Err(String::from("timed out")),
            Err(HttpFailure::Other(why)) => Err(scrub_url(&why)),
        }
    }
}

#[cfg(test)]
#[path = "net_test.rs"]
mod net_test;
