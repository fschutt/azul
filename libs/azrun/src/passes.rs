//! Which headers of a visitor an app gets.
//!
//! There are two rules.
//!
//! 1. A header name consists of letters, digits and `-`; every other header is dropped. PHP turns `X-Real-Ip`, `X_Real_Ip` and `X.Real.Ip` into the same
//!    variable, so a visitor could use `X_Real_Ip` to overwrite the address that the proxy sets. Other proxies drop such names too.
//! 2. Headers that a server in front of an app uses to describe a visitor are dropped, because here azproxy is that server:
//!    - who the visitor is: `X-Real-IP`, `X-Remote-User`, `SSL-Client-Verify`;
//!    - which address he asked for: `X-Forwarded-Host`, `X-Original-URL`, `X-Script-Name`;
//!    - messages between the parts of one program (`X-Middleware-Subrequest`) and headers of a single connection (`Connection`, `TE`).
//!
//! Every other header passes. Pages and services send names of their own that an app needs, such as `X-CSRF-Token`, `HX-Request` or `Stripe-Signature`.
//! Headers with a proof in them (`Authorization`, a token, a signature) pass as well: the app checks them.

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
