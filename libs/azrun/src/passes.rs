//! Which headers of a visitor an app gets.
//!
//! Two rules. The first lets through what is known: a name of letters, digits and `-`, and nothing else. PHP and other programs make one name of
//! `X-Real-Ip`, `X_Real_Ip` and `X.Real.Ip`, so with any other sign a visitor could write a header a second time that the proxy has set or
//! removed. Browsers and services send no such names, and other proxies drop them too.
//!
//! The second is a list of what a visitor must not say, by kinds and not by single names. It cannot be a list of what he may say: the pages of an app and
//! the services that call it send names of their own (`X-WP-Nonce`, `X-CSRF-Token`, `HX-Request`, `Stripe-Signature`), and an app without them breaks in ways
//! that nobody finds. What the list holds is what a server in front of an app says of a visitor, and here we are that server:
//!
//! - who he is (his address, the user, the certificate that a front server has checked),
//! - which address he asked for, when it is another one than in the first line,
//! - what the parts of a program say to each other (`X-Middleware-...`), and what is only between two connections.
//!
//! A header with a proof in it (`Authorization`, a token, a signature) passes: the app checks it.

use crate::http::Request;

/// What belongs to one connection, and what the proxy writes anew or answers itself.
static OURS: [&str; 20] = [
    "accept-encoding", "connection", "content-length", "cookie", "expect", "forwarded", "host", "keep-alive", "proxy", "range", "te", "trailer", "transfer-encoding", "upgrade", "via", "x-forwarded", "x-request-id", "front-end-https", "base-url",
    "x-sendfile-type",
];
/// Names that begin so. The ones of the proxy and of the runner are among them.
static STARTS: [&str; 35] = [
    // Between two connections, and between our own parts.
    "proxy-", "x-proxy-", "x-azrun-", "x-azproxy-", "x-accel-",
    // Who the visitor is, as a front server says it.
    "forwarded-", "x-forwarded-", "x-real-", "x-remote-", "remote-", "x-cluster-", "x-envoy-", "x-client-cert", "x-client-dn", "x-client-verify", "x-ssl-", "ssl-", "x-tls-", "x-auth-request-", "x-authenticated-", "x-webauth-", "x-amzn-oidc-", "x-ms-client-principal", "x-goog-authenticated-",
    "x-goog-iap-", "cf-access-", "cf-connecting-",
    // Which address he asked for.
    "x-original-", "x-originating-", "x-rewrite-", "x-host", "x-http-host", "x-http-destination", "x-invoke-", "x-middleware-",
];
/// The parts of a name that say it holds the address of a machine: `Client-IP`, `True-Client-IP`, `CF-Connecting-IPv6`, `X-Azure-ClientIP`.
static ADDRESSES: [&str; 10] = ["ip", "ips", "ipv4", "ipv6", "clientip", "realip", "remoteip", "socketip", "remoteaddr", "ipaddress"];
/// Which address and which way, in one word.
static ADDRESS_ASKED: [&str; 6] = ["x-url", "x-url-scheme", "x-scheme", "x-script-name", "x-matched-path", "x-port"];
/// They change the method that the app sees.
static METHODS: [&str; 3] = ["x-http-method", "x-http-method-override", "x-method-override"];

/// Whether the app gets the header `name` of this request.
#[must_use]
pub fn passes(name: &str, request: &Request) -> bool {
    if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-') {
        return false;
    }
    let lower = name.to_ascii_lowercase();
    if METHODS.contains(&lower.as_str()) {
        // Old networks let only GET and POST through, so pages send a POST that means a PUT. Whoever asks with GET wants to read, and what is
        // kept for GET must not be the answer to something else.
        return request.method == "POST";
    }
    if lower.starts_with("if-") {
        return lower == "if-none-match" || lower == "if-modified-since";
    }
    !(OURS.contains(&lower.as_str())
        || ADDRESS_ASKED.contains(&lower.as_str())
        || STARTS.iter().any(|start| lower.starts_with(start))
        || lower.split('-').any(|part| ADDRESSES.contains(&part)))
}

#[cfg(test)]
#[path = "passes_test.rs"]
mod tests;
