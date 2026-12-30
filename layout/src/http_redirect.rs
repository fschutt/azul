//! Where an answer sends a request, and what goes along.
//!
//! A server that an app trusts can answer "look over there", and "there" may be anybody's. A header that the app set by itself, such as
//! `X-Api-Key: 1234`, is meant for the server the app named; it stays behind when the redirect leaves that server.

use alloc::{
    format,
    string::{String, ToString},
};

use azul_core::url::Url;

use crate::http::{HttpHeader, HttpMethod};

/// How many redirects one request follows.
pub(crate) const MOST_REDIRECTS: usize = 10;

/// The headers that say nothing about who asks. They go to every server.
const FOR_EVERY_SERVER: [&str; 9] = [
    "accept",
    "accept-language",
    "cache-control",
    "if-match",
    "if-modified-since",
    "if-none-match",
    "if-range",
    "if-unmodified-since",
    "range",
];

/// What to do with an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    /// It is the answer to the request, also when its status is 3xx.
    Answer,
    /// Ask there.
    Follow(Hop),
    /// It points to a place where the request does not go: why, in words.
    Refused(String),
}

/// The next request of a redirect. It has no body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hop {
    pub url: String,
    pub method: HttpMethod,
    pub to: To,
}

/// Whose server a redirect leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum To {
    /// The one that was asked.
    SameServer,
    /// Another one: a different host or port.
    AnotherServer,
}

impl To {
    /// The same server only when both ways lead to it.
    pub(crate) const fn and(self, next: Self) -> Self {
        match (self, next) {
            (Self::SameServer, Self::SameServer) => Self::SameServer,
            (Self::AnotherServer, Self::SameServer | Self::AnotherServer)
            | (Self::SameServer, Self::AnotherServer) => Self::AnotherServer,
        }
    }

    /// Whether `header`, which the app set for its own server, goes along. Cookies and passwords never do, and what describes the
    /// body does not, as there is none.
    pub(crate) fn takes(self, header: &HttpHeader) -> bool {
        let name = header.name.as_str().to_ascii_lowercase();
        if matches!(
            name.as_str(),
            "authorization" | "cookie" | "proxy-authorization" | "transfer-encoding"
        ) || name.starts_with("content-")
        {
            return false;
        }
        match self {
            Self::SameServer => true,
            Self::AnotherServer => FOR_EVERY_SERVER.contains(&name.as_str()),
        }
    }
}

/// What the answer `status` with the header `Location: <location>` asks for, after `method` was sent to `asked`.
///
/// - 301, 302, 303: `HEAD` stays `HEAD`, everything else becomes `GET`.
/// - 307, 308 keep the method. A request with a body, and a `DELETE`, is not sent a second time: the 307 is the answer.
/// - From `https` to `http` is refused: whoever sits on the way could write the answer.
pub(crate) fn step(status: u16, method: HttpMethod, asked: &str, location: Option<&str>) -> Step {
    let Some(location) = location else {
        return Step::Answer;
    };
    let method = match status {
        301..=303 if method == HttpMethod::Head => HttpMethod::Head,
        301..=303 => HttpMethod::Get,
        307 | 308 if method.takes_body() || method == HttpMethod::Delete => return Step::Answer,
        307 | 308 => method,
        _ => return Step::Answer,
    };
    let from = match Url::parse(asked) {
        Ok(url) => url,
        Err(e) => {
            return Step::Refused(format!(
                "a redirect from an address that cannot be read ({})",
                e.message.as_str()
            ))
        }
    };
    let next = match from.join(location) {
        Ok(url) => url,
        Err(e) => {
            return Step::Refused(format!(
                "a redirect to an address that cannot be read ({})",
                e.message.as_str()
            ))
        }
    };
    if !next.is_https() && !next.is_http() {
        return Step::Refused(format!(
            "a redirect to {}:, which is no web address",
            next.scheme.as_str()
        ));
    }
    if from.is_https() && next.is_http() {
        return Step::Refused(format!(
            "a redirect from https to http ({})",
            next.host.as_str()
        ));
    }
    // `http://a.example` to `https://a.example` is the same server, better protected.
    let upgraded = from.is_http()
        && next.is_https()
        && from.effective_port() == 80
        && next.effective_port() == 443;
    let to =
        if from.host == next.host && (from.effective_port() == next.effective_port() || upgraded) {
            To::SameServer
        } else {
            To::AnotherServer
        };
    Step::Follow(Hop {
        url: next.href.as_str().to_string(),
        method,
        to,
    })
}

/// `url` as an error or a log may show it: without a name and password (`https://me:secret@host/`), and without what follows the `?`,
/// where many servers take a key.
pub(crate) fn shown(url: &str) -> String {
    let end = url.find(['?', '#']).unwrap_or(url.len());
    let (address, rest) = url.split_at(end);
    let mark = if rest.starts_with('?') { "?..." } else { "" };
    let Some((scheme, after)) = address.split_once("://") else {
        return format!("{address}{mark}");
    };
    let (server, path) = after.split_at(after.find(['/', '\\']).unwrap_or(after.len()));
    let host = server.rsplit_once('@').map_or(server, |(_, host)| host);
    format!("{scheme}://{host}{path}{mark}")
}

#[cfg(test)]
#[path = "http_redirect_test.rs"]
mod tests;
