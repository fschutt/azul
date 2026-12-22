//! Links that open in a browser: a page on another host reads objects through signed addresses (presigned GETs), and a
//! browser hands it the bytes only when the answer says so (CORS).
//!
//! Every page may, because the address is the permission: whoever has it gets the object without a browser too. The
//! answers carry no cookie and take none, so nothing is given to a page that its address does not give. A request that
//! is signed in its headers gets no such answer: a page holds no keys, and none is meant to.
//!
//! What a refusal says is readable as well, so that a page can tell a link that is over from no connection.

use http::{header, HeaderMap, HeaderValue, Method, StatusCode};

use super::auth::is_presigned;

/// How long a browser remembers the answer to [`preflight`], in seconds.
const REMEMBER: &str = "3600";

/// Whether a page may read the answer to this request: a GET or HEAD with a signed address.
pub fn may_read(method: &Method, query: Option<&str>) -> bool {
    matches!(*method, Method::GET | Method::HEAD) && is_presigned(query)
}

/// Says in an answer that every page may read it.
pub fn let_read(headers: &mut HeaderMap) {
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    // Without these a page sees neither how long a part is nor where it lies.
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("content-length, content-range, etag"),
    );
}

/// The answer to the question a browser asks before a GET with a header of its own (`Range`, in older browsers): for a
/// signed address only. Nothing is looked up for it, so it says nothing of what is there.
pub fn preflight<B>(req: &http::Request<B>) -> Option<s3s::HttpResponse> {
    let wanted = req.headers().get(header::ACCESS_CONTROL_REQUEST_METHOD)?;
    let reads = matches!(wanted.as_bytes(), b"GET" | b"HEAD");
    if req.method() != Method::OPTIONS || !reads || !is_presigned(req.uri().query()) {
        return None;
    }
    let mut answer = http::Response::new(s3s::Body::empty());
    *answer.status_mut() = StatusCode::NO_CONTENT;
    let headers = answer.headers_mut();
    let_read(headers);
    headers.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, HEAD"));
    headers.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("range"));
    headers.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static(REMEMBER));
    Some(answer)
}

#[cfg(test)]
#[path = "pages_tests.rs"]
mod pages_tests;
