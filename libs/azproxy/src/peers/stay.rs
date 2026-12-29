//! A visitor who has a cookie of the app stays with the server that ran the app when it set the cookie.
//!
//! Every server of a network runs an app that keeps nothing in folders of its own. Many such apps still know their visitors on one server only: PHP
//! writes its sessions into files, other programs keep them in memory. A visitor who signed in on one server and is answered by another one looks signed
//! out there, and his cart is empty. So the answer that brings a cookie of the app brings one more, with a mark of the server, and the requests that
//! come with it go to that server while it can answer ([`super::choose`]).
//!
//! The mark decides about the place only, and only among the servers that may run the app anyway: a visitor who makes one up gains nothing by it.

use std::io::{self, Write};

use azrun::http::Request;
use azul_crypto::compat::sha256;

use crate::visitor::COOKIE_PREFIX;

/// The name of the cookie. No page is another one because of it ([`crate::kept::rules::HARMLESS_COOKIES`]).
pub static COOKIE: &str = "azp-at";
/// The cookies of the proxy itself say nothing of a visitor whom the app knows.
static OURS: &str = "azp-";
/// Thirty days: longer than an app keeps a visitor whom it has not seen, and each new cookie of the app begins it again.
const SECONDS: u64 = 30 * 86_400;

/// The mark of the server with the key `id`: the servers of the network know whose it is, and a visitor learns no name.
#[must_use]
pub fn mark_of(id: &str) -> String {
    azlin_sdt::text::hex(&sha256(format!("{COOKIE} {id}").as_bytes())[..6])
}

/// The mark that a visitor brings.
#[must_use]
pub fn mark_in(request: &Request) -> Option<&str> {
    let cookies = request.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("cookie")).flat_map(|(_, value)| value.split(';'));
    cookies.filter_map(|pair| pair.trim().split_once('=')).find(|(name, _)| *name == COOKIE).map(|(_, mark)| mark)
}

/// Whether the head of an answer sets a cookie of the app.
fn sets_one(head: &[u8]) -> bool {
    let end = head.windows(4).position(|four| four == b"\r\n\r\n").unwrap_or(head.len());
    let text = String::from_utf8_lossy(&head[..end]);
    let mut cookies = text.lines().filter_map(|line| line.split_once(':')).filter(|(name, _)| name.eq_ignore_ascii_case("set-cookie")).map(|(_, value)| value.trim_start());
    cookies.any(|cookie| !cookie.starts_with(OURS) && !cookie.starts_with(COOKIE_PREFIX))
}

/// The way of an answer to the visitor, with the mark of the server that gives it when the app sets a cookie.
pub struct Marked<'a> {
    inner: &'a mut dyn Write,
    /// The line of the head, until the head came.
    line: Option<String>,
}

impl<'a> Marked<'a> {
    /// `server` is the key of the one that runs the app; `None` for an app that has one server, which its visitors reach anyway.
    pub fn new(inner: &'a mut dyn Write, server: Option<&str>, is_secure: bool) -> Marked<'a> {
        let line = server.map(|id| format!("Set-Cookie: {COOKIE}={}; Max-Age={SECONDS}; Path=/; HttpOnly; SameSite=Lax{}\r\n", mark_of(id), if is_secure { "; Secure" } else { "" }));
        Marked { inner, line }
    }
}

impl Write for Marked<'_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        // The head comes in one piece; a `100 Continue` may come before it.
        if !buffer.is_empty() && !buffer.starts_with(b"HTTP/1.1 1") {
            if let Some(line) = self.line.take().filter(|_| sets_one(buffer)) {
                let first = buffer.windows(2).position(|two| two == b"\r\n").map_or(buffer.len(), |at| at + 2);
                // In one piece again: what reads the head behind this looks at the whole of it.
                self.inner.write_all(&[&buffer[..first], line.as_bytes(), &buffer[first..]].concat())?;
                return Ok(buffer.len());
            }
        }
        self.inner.write_all(buffer)?;
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
#[path = "stay_test.rs"]
mod tests;
