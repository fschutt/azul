//! How a request leaves the process: one trait, so the sync is tested against a server in memory and the
//! apps go through [`crate::net`]. A transport follows no redirect and sends to the address it is given;
//! which hosts may see the password is decided in [`crate::client`].

use std::{fmt, time::Duration};

use crate::url::Url;

/// One request.
#[derive(Clone)]
pub struct Request {
    pub method: &'static str,
    pub url: Url,
    /// `Authorization` among them; never logged.
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
    /// Empty without a body.
    pub content_type: &'static str,
    /// The most bytes the answer may have; a bigger one is [`NetError::TooLarge`].
    pub max_answer: u64,
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let headers: Vec<(&str, &str)> = self
            .headers
            .iter()
            .map(|(name, value)| (*name, if name.eq_ignore_ascii_case("authorization") { "<hidden>" } else { value.as_str() }))
            .collect();
        f.debug_struct("Request")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("headers", &headers)
            .field("body_len", &self.body.len())
            .finish_non_exhaustive()
    }
}

/// The answer, whatever its status.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    /// The first header of this name, in any case.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// Why there was no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetError {
    /// No connection: the name does not resolve, nothing listens, the network is down.
    Offline(String),
    Timeout,
    /// The certificate is not the host's, is out of date, or nobody trusted signed it.
    Certificate(String),
    /// The host offers none of the key exchanges this client takes; an account may allow the older ones
    /// for this one host ([`crate::account::Account::older_encryption`]).
    OldEncryption(String),
    /// The answer has more bytes than the request allowed.
    TooLarge,
    Other(String),
}

impl fmt::Display for NetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NetError::Offline(why) => write!(f, "no connection: {why}"),
            NetError::Timeout => f.write_str("the server did not answer in time"),
            NetError::Certificate(why) => write!(f, "the certificate is not valid: {why}"),
            NetError::OldEncryption(host) => write!(f, "{host} has only an older encryption"),
            NetError::TooLarge => f.write_str("the answer is too large"),
            NetError::Other(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for NetError {}

/// The network. Blocking: call from a worker thread.
pub trait Http: Send + Sync {
    /// Sends one request and returns its answer; no redirect is followed.
    ///
    /// # Errors
    ///
    /// When there is no answer.
    fn send(&self, request: &Request) -> Result<Response, NetError>;
}

/// The seconds a `Retry-After` asks to wait (a number, or a date), at most a day.
#[must_use]
pub fn retry_after(value: &str, now_unix: u64) -> Option<Duration> {
    let value = value.trim();
    let seconds = match value.parse::<u64>() {
        Ok(seconds) => seconds,
        Err(_) => azul_storage::time::parse_http_date(value)?.saturating_sub(now_unix),
    };
    Some(Duration::from_secs(seconds.min(crate::limits::RETRY_AFTER_MAX_SECS)))
}
