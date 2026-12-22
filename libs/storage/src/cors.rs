//! A page on another host reads objects of a bucket through signed addresses (`crate::sharing`). Two parties have to
//! agree: the bucket's answer says that the page may read it (CORS), and the page's own policy says that it may ask
//! that host. [`page_may_read`] and [`policy_lets`] look at both as a browser would, before anybody gets a link.

// panic = "abort" in every shipped profile, and this module reads bytes other people wrote: no
// unwrap, expect, panic, todo or unreachable in its shipped code (ARCH28 RF50).
#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unreachable, clippy::todo, clippy::unimplemented)
)]

use crate::{transport::CallLimits, DriveError, HttpCall, Method, S3Drive, Transport};

/// The origin of the page at the address `page` (`https://host` or `https://host:port`), as a browser names it.
/// `None` for an address without a secure host; plain `http` only on this computer, for a look.
#[must_use]
pub fn origin_of(page: &str) -> Option<String> {
    let (scheme, rest) = page.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next().filter(|host| !host.is_empty())?;
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    let good = host.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']'));
    let here = matches!(name, "localhost" | "127.0.0.1" | "[::1]") || name.ends_with(".localhost");
    let scheme = scheme.to_ascii_lowercase();
    (good && (scheme == "https" || (scheme == "http" && here))).then(|| format!("{scheme}://{}", host.to_ascii_lowercase()))
}

/// Whether a browser would hand what lies at the signed address `url` to a page of `origin`. One byte is asked for.
///
/// # Errors
///
/// No answer, or one that is none: a link to such an address opens nothing.
pub fn page_may_read(transport: &dyn Transport, url: &str, origin: &str) -> Result<bool, DriveError> {
    let headers = vec![(String::from("origin"), origin.to_string()), (String::from("range"), String::from("bytes=0-0"))];
    let call = HttpCall {
        method: Method::Get,
        url: url.to_string(),
        headers,
        body: Vec::new(),
        content_type: String::new(),
        limits: CallLimits::json(),
    };
    let reply = transport.send(&call).map_err(DriveError::Transport)?;
    if !reply.is_success() {
        return Err(S3Drive::failure_of(&reply, None));
    }
    let said = reply.header("access-control-allow-origin").map(str::trim);
    Ok(said.is_some_and(|said| said == "*" || said.eq_ignore_ascii_case(origin)))
}

/// Whether a page with the `Content-Security-Policy` `policy` may fetch from the host of `url`: what its
/// `connect-src` names, or its `default-src` when it has none. A page without a policy may.
#[must_use]
pub fn policy_lets(policy: Option<&str>, url: &str) -> bool {
    let Some(policy) = policy else { return true };
    let directive = |name: &str| {
        let mut all = policy.split(';').map(str::trim);
        all.find_map(|one| {
            let (first, rest) = one.split_once(char::is_whitespace).unwrap_or((one, ""));
            first.eq_ignore_ascii_case(name).then_some(rest)
        })
    };
    let Some(sources) = directive("connect-src").or_else(|| directive("default-src")) else { return true };
    let Some(origin) = origin_of(url) else { return false };
    let (scheme, host) = origin.split_once("://").unwrap_or_default();
    sources.split_whitespace().any(|source| {
        let source = source.to_ascii_lowercase();
        if source == "*" || source.strip_suffix(':') == Some(scheme) {
            return true;
        }
        let named = match source.split_once("://") {
            Some((of, named)) if of == scheme => named,
            Some(_) => return false,
            None => source.as_str(),
        };
        let named = named.trim_end_matches('/');
        // `*.example.com` is every host below it, and not itself.
        named.strip_prefix('*').map_or(named == host, |end| end.starts_with('.') && host.ends_with(end))
    })
}

/// The policy that a page carries in itself, in a `<meta>` as our page has it: on a web server that sends no header
/// it is the only one, and a browser keeps both.
#[must_use]
pub fn policy_in(html: &str) -> Option<&str> {
    const META: &str = "<meta http-equiv=\"Content-Security-Policy\" content=\"";
    html.split_once(META)?.1.split_once('"').map(|(policy, _)| policy)
}

#[cfg(test)]
#[path = "cors_test.rs"]
mod cors_test;
