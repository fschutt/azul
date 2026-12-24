//! The share link of a Link page, read into the part the workspace keeps and the part it does not.
//!
//! A share link opens a page without an account: `https://<viewer>/<path>#k=<64 hex digits>`,
//! or `<viewer>#m=<address of the list>&k=<64 hex digits>`. Everything after the `#` is the part
//! that opens the page, and it never goes to a server. That part is NOT kept in the saved
//! workspace. The workspace keeps what the person needs to recognise the link: where it points
//! ([`ShareLink::visible`]), the place that stores the page ([`ShareLink::store`]), the last four
//! digits of the key ([`ShareLink::tail`]) and the day it was made. [`parse_share_link`] gives the
//! caller the part that opens the page as a [`SharePart`], to go into the key store and nowhere
//! else.
//!
//! No network here: the link is read, never opened.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{
    dns::normalize_name,
    limits::Limits,
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// How many hex digits a key has.
const KEY_HEX: usize = 64;
/// How many of its last digits are kept to recognise a link.
const TAIL: usize = 4;

/// What the workspace keeps of a share link: nothing that opens the page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareLink {
    /// The link up to the `#`: `https://view.example.org/s/ab12`.
    pub visible: String,
    /// The last four digits of the key, so that two links can be told apart.
    pub tail: String,
    /// The host that stores the page.
    pub store: String,
    /// The day the link was made or pasted (a day number).
    pub made_on: u32,
}

/// The part of a share link after the `#`. Whoever has it opens the page. It is handed to the
/// caller to keep in the key store; it is not saved, not printed and not part of any words. The
/// text is wiped when the value is dropped.
#[derive(Clone, PartialEq, Eq)]
pub struct SharePart {
    fragment: Secret,
}

impl SharePart {
    /// The text after the `#`, for the one place that keeps it.
    #[must_use]
    pub fn fragment(&self) -> &str {
        self.fragment.expose()
    }

    /// The same text as a secret, for the key store.
    #[must_use]
    pub fn secret(&self) -> &Secret {
        &self.fragment
    }

    /// The whole link again, from the visible part and this one.
    #[must_use]
    pub fn link(&self, visible: &str) -> Secret {
        Secret::from_string(format!("{visible}#{}", self.fragment.expose()))
    }
}

impl fmt::Debug for SharePart {
    /// Never the text: its length only.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SharePart({} characters)", self.fragment.expose().chars().count())
    }
}

/// What the name of every share part in the key store starts with.
pub const SHARE_STORE_PREFIX: &str = "azlin-workspace-page-";

/// The name the part that opens the page of `page` has in the key store.
#[must_use]
pub fn share_store_name(page: &str) -> String {
    format!("{SHARE_STORE_PREFIX}{page}")
}

fn refuse(key: &str) -> Words {
    Words::new(key)
}

/// The text of `%`-escapes decoded; `None` for a bad escape or a result that is no text.
pub(crate) fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = text.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// `text` as a name a visitor can type: lower case, at least two labels, no IP address, no
/// underscore. `None` for anything else.
pub(crate) fn public_name(text: &str, limits: &Limits) -> Option<String> {
    let host = normalize_name(text, limits).ok()?;
    let last = host.rsplit('.').next().unwrap_or_default();
    (host.contains('.') && !host.contains('_') && !last.bytes().all(|b| b.is_ascii_digit())).then_some(host)
}

/// The host of an `https://` address: no user name, no IP address, at least two labels.
fn https_host(address: &str, limits: &Limits) -> Outcome<String> {
    let lower = address.to_ascii_lowercase();
    let rest = lower.strip_prefix("https://").ok_or_else(|| refuse("azworkspace-pages-link-not-https"))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        return Err(refuse("azworkspace-pages-link-credentials"));
    }
    let host = match authority.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => host,
        Some(_) => return Err(refuse("azworkspace-pages-link-host")),
        None => authority,
    };
    public_name(host, limits).ok_or_else(|| refuse("azworkspace-pages-link-host"))
}

/// Reads a pasted share link.
///
/// Returns what the workspace keeps ([`ShareLink`], with `today` as its day) and the part that
/// opens the page ([`SharePart`]).
///
/// # Errors
///
/// The refusals are words, and none of them holds any part of the link: it is empty
/// (`azworkspace-pages-link-empty`), longer than `limits.link_chars`
/// (`-link-too-long`), has a space or a control character (`-link-spaces`), is not an `https://`
/// address (`-link-not-https`), has a user name in it (`-link-credentials`), has a host that is
/// no name (`-link-host`), has a `?` before the `#` (`-link-query`: what opens the page belongs
/// after the `#`), has no `#` (`-link-no-key`), has no key of 64 hex digits (`-link-key`), or
/// names a list address that is not an `https://` address (`-link-manifest`).
pub fn parse_share_link(text: &str, today: u32, limits: &Limits) -> Outcome<(ShareLink, SharePart)> {
    let link = text.trim();
    if link.is_empty() {
        return Err(refuse("azworkspace-pages-link-empty"));
    }
    if link.chars().count() > limits.link_chars {
        return Err(Words::new("azworkspace-pages-link-too-long").arg("max", limits.link_chars));
    }
    if link.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(refuse("azworkspace-pages-link-spaces"));
    }
    let own_host = https_host(link, limits)?;
    let (visible, fragment) = link.split_once('#').ok_or_else(|| refuse("azworkspace-pages-link-no-key"))?;
    if visible.contains('?') {
        return Err(refuse("azworkspace-pages-link-query"));
    }
    let mut key: Option<&str> = None;
    let mut manifest: Option<String> = None;
    for pair in fragment.split('&') {
        match pair.split_once('=') {
            Some(("k", value)) => key = Some(value),
            Some(("m", value)) => manifest = Some(percent_decode(value).ok_or_else(|| refuse("azworkspace-pages-link-manifest"))?),
            _ => {}
        }
    }
    let key = key.filter(|k| k.len() == KEY_HEX && k.bytes().all(|b| b.is_ascii_hexdigit())).ok_or_else(|| refuse("azworkspace-pages-link-key"))?;
    let store = match manifest {
        Some(address) => https_host(&address, limits).map_err(|_| refuse("azworkspace-pages-link-manifest"))?,
        None => own_host,
    };
    let tail = key[KEY_HEX - TAIL..].to_ascii_lowercase();
    let visible = visible.trim_end_matches('/').to_string();
    Ok((ShareLink { visible, tail, store, made_on: today }, SharePart { fragment: Secret::new(fragment) }))
}

#[cfg(test)]
#[path = "page_link_test.rs"]
mod page_link_test;
