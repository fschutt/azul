//! The way to the databases and to the payment companies: one request with TLS inside the sandbox.
//!
//! The payments take a transport that may wait ([`HttpPost`], [`AcmeHttp`]). Here a request is over before the call comes
//! back, so each of these futures is ready at once ([`at_once`]).

use std::future::{ready, Future};
use std::pin::pin;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use azlin_fn::ureq::http::{Request, Response};
use azlin_fn::ureq::{AsSendBody, Body, Error};
use azlin_fn::{Failed, Https, Refused, Wrong};
use azlin_proto::acme::{AcmeHttp, BoxFut, HttpRequest, Reply, MAX_REPLY_BYTES};
use azlin_proto::hrana::HttpPost;

/// How long a request may take that says nothing about it. The function ends after a minute.
const USUAL: Duration = Duration::from_secs(20);

/// The longest answer of a database.
const MOST_ROWS: u64 = 4 * 1024 * 1024;

/// The way out of the sandbox.
pub struct Web {
    https: Https,
}

impl Web {
    /// `without_hybrid`: the hosts that lack the hybrid key exchange, each with the reason why they are asked all the same.
    ///
    /// # Errors
    ///
    /// A host or a reason is empty.
    pub fn new<'a>(
        without_hybrid: impl IntoIterator<Item = (&'a String, &'a String)>,
    ) -> Result<Web, Wrong> {
        let mut https = Https::new();
        for (host, reason) in without_hybrid {
            https = https.also_without_hybrid(host, reason)?;
        }
        Ok(Web { https })
    }

    fn exchange(&self, asked: HttpRequest<'_>, most: u64) -> Result<Reply, String> {
        let mut request = Request::builder().method(asked.method).uri(asked.url);
        if let Some(kind) = asked.content_type {
            request = request.header("Content-Type", kind);
        }
        if let Some(kind) = asked.accept {
            request = request.header("Accept", kind);
        }
        if let Some(token) = asked.bearer {
            request = request.header("Authorization", format!("Bearer {token}"));
        }
        for (name, value) in &asked.headers {
            request = request.header(*name, value);
        }
        let limit = asked.timeout.unwrap_or(USUAL);
        let unwritable = |_| format!("{}: this cannot be asked", origin(asked.url));
        match asked.body {
            Some(body) => self.run(request.body(body).map_err(unwritable)?, limit, most),
            None => self.run(request.body(()).map_err(unwritable)?, limit, most),
        }
        .map_err(|error| match self.https.why(origin(asked.url), &error) {
            Failed(text) | Refused(text) => text,
        })
    }

    fn run(
        &self,
        request: Request<impl AsSendBody>,
        limit: Duration,
        most: u64,
    ) -> Result<Reply, Error> {
        let agent = self.https.agent(&request.uri().to_string());
        let request = agent
            .configure_request(request)
            // An answer that refuses is an answer: the caller reads why.
            .http_status_as_error(false)
            .timeout_global(Some(limit))
            .build();
        read(agent.run(request)?, most)
    }
}

fn read(mut answer: Response<Body>, most: u64) -> Result<Reply, Error> {
    let headers = answer
        .headers()
        .iter()
        .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_string())))
        .collect();
    Ok(Reply {
        status: answer.status().as_u16(),
        headers,
        body: answer.body_mut().with_config().limit(most).read_to_vec()?,
    })
}

/// `https://api.stripe.com` of `https://api.stripe.com/v1/checkout/sessions/cs_1`. The rest names an order, and a line of the
/// log has a time beside it.
fn origin(url: &str) -> &str {
    let start = url.find("://").map_or(0, |at| at + 3);
    let end = url[start..]
        .find(['/', '?', '#'])
        .map_or(url.len(), |at| start + at);
    &url[..end]
}

impl HttpPost for Web {
    fn post_json<'a>(
        &'a self,
        url: &'a str,
        bearer: Option<&'a str>,
        body: Vec<u8>,
    ) -> BoxFut<'a, Result<(u16, Vec<u8>), String>> {
        let asked = HttpRequest {
            method: "POST",
            url,
            body: Some(body),
            content_type: Some("application/json"),
            accept: None,
            bearer,
            headers: Vec::new(),
            timeout: Some(azlin_token::DB_TIMEOUT_SECS.to_duration()),
        };
        let answer = self.exchange(asked, MOST_ROWS);
        Box::pin(ready(answer.map(|reply| (reply.status, reply.body))))
    }
}

impl AcmeHttp for Web {
    fn send<'a>(&'a self, asked: HttpRequest<'a>) -> BoxFut<'a, Result<Reply, String>> {
        Box::pin(ready(self.exchange(asked, MAX_REPLY_BYTES.get())))
    }
}

/// The answer of `work`, whose requests go over [`Web`].
///
/// # Errors
///
/// It waits for something else. Nothing here would wake it up again, so the call fails.
pub fn at_once<T>(work: impl Future<Output = T>) -> Result<T, Wrong> {
    match pin!(work).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(done) => Ok(done),
        Poll::Pending => Err(Failed(
            "the program waits for something that never comes".into(),
        )),
    }
}

#[cfg(test)]
#[path = "web_test.rs"]
mod tests;
