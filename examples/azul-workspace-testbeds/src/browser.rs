//! The user's browser, as far as the Domain Connect page needs it: open a link, read the forms of
//! the page, press a button (a POST), and see where the answer sends it (`Location`). It goes
//! through the same [`Transport`] seam as the app's calls, so on the virtual network no socket is
//! involved, and over [`crate::loopback::LoopbackTransport`] a real one is.

use std::time::Duration;

use azul_storage::transport::{CallLimits, ExpectedBody, HttpCall, Method, RequestTimeout, Transport};

use crate::net::split_url;

/// What the browser got.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    /// The address of the page.
    pub url: String,
    pub status: u16,
    /// Where a 3xx sends the browser.
    pub location: Option<String>,
    pub body: String,
}

impl Page {
    /// The `action` of each form of the page, as written (a path or a whole address).
    #[must_use]
    pub fn forms(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = self.body.as_str();
        while let Some(at) = rest.find("action=\"") {
            let after = &rest[at + 8..];
            let Some(end) = after.find('"') else { break };
            out.push(after[..end].to_string());
            rest = &after[end..];
        }
        out
    }

    /// The first form whose action ends with `suffix` (`approve`, `cancel`), as a whole address.
    #[must_use]
    pub fn form_ending(&self, suffix: &str) -> Option<String> {
        self.forms().into_iter().find(|f| f.ends_with(suffix)).map(|f| resolve(&self.url, &f))
    }
}

/// `action` against the address of the page: a whole address stays, a path gets the page's origin.
#[must_use]
pub fn resolve(page_url: &str, action: &str) -> String {
    if action.contains("://") {
        return action.to_string();
    }
    match split_url(page_url) {
        Some((scheme, host, _, _)) => format!("{scheme}://{host}{action}"),
        None => action.to_string(),
    }
}

/// The browser.
pub struct Browser<'a> {
    net: &'a dyn Transport,
}

impl<'a> Browser<'a> {
    /// A browser that goes through `net`.
    #[must_use]
    pub fn new(net: &'a dyn Transport) -> Browser<'a> {
        Browser { net }
    }

    fn call(&self, method: Method, url: &str) -> Result<Page, String> {
        let call = HttpCall {
            method,
            url: url.to_string(),
            headers: vec![("Accept".to_string(), "text/html".to_string())],
            body: Vec::new(),
            content_type: String::new(),
            limits: CallLimits { timeout: RequestTimeout::Overall(Duration::from_secs(20)), answer: ExpectedBody::Json { max: 1024 * 1024 } },
        };
        let reply = self.net.send(&call)?;
        Ok(Page {
            url: url.to_string(),
            status: reply.status,
            location: reply.header("Location").map(str::to_string),
            body: String::from_utf8_lossy(&reply.body).into_owned(),
        })
    }

    /// Opens `url`.
    ///
    /// # Errors
    ///
    /// The network failed (the transport's text).
    pub fn get(&self, url: &str) -> Result<Page, String> {
        self.call(Method::Get, url)
    }

    /// Presses a button: a POST to `url`.
    ///
    /// # Errors
    ///
    /// The network failed (the transport's text).
    pub fn post(&self, url: &str) -> Result<Page, String> {
        self.call(Method::Post, url)
    }
}
