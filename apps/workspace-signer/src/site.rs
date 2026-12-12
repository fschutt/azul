//! The static part of `workspace.azlin.io`: the logo that the templates name, the page the provider
//! sends the browser back to, and a short front page. The files are the ones the owner puts on
//! the static host in production (`site/`, with its `_headers`); the signer serves the same bytes
//! with the same headers, so that the local stack and a small installation without a static host
//! behave like the real site.
//!
//! The return page has no script, does not read the query and does not say whether the user
//! approved or cancelled: it cannot know, and the app trusts only DNS.

/// One file of the site.
#[derive(Clone, Copy, Debug)]
pub struct File {
    pub content_type: &'static str,
    pub body: &'static str,
    /// The `Cache-Control` of the answer.
    pub cache: &'static str,
}

/// The logo: `/logo.svg`.
pub static LOGO: File = File { content_type: "image/svg+xml", body: include_str!("../site/logo.svg"), cache: "public, max-age=86400" };
/// The return page: `/domainconnect/done`.
pub static DONE: File = File { content_type: "text/html; charset=utf-8", body: include_str!("../site/domainconnect/done.html"), cache: "no-store" };
/// The front page: `/`.
pub static INDEX: File = File { content_type: "text/html; charset=utf-8", body: include_str!("../site/index.html"), cache: "no-store" };

/// The headers of every file, as in `site/_headers`.
pub static SECURITY_HEADERS: [(&str, &str); 5] = [
    ("X-Content-Type-Options", "nosniff"),
    ("Referrer-Policy", "no-referrer"),
    ("X-Frame-Options", "DENY"),
    (
        "Content-Security-Policy",
        "default-src 'none'; img-src 'self'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
    ),
    ("Permissions-Policy", "camera=(), microphone=(), geolocation=()"),
];

/// The file for a path, if the site has one.
#[must_use]
pub fn file_for(path: &str) -> Option<&'static File> {
    match path {
        "/" | "/index.html" => Some(&INDEX),
        "/logo.svg" => Some(&LOGO),
        "/domainconnect/done" => Some(&DONE),
        _ => None,
    }
}
