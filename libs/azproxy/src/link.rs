//! The public link of a page: what the proxy follows.
//!
//! ```text
//! https://drive.azlin.io/l/abcdefghijkl#pk=9f2c...64 hexadecimal digits...
//! ```
//!
//! The path is `/l/` and the id of the link (12 characters of `a` to `z` and `2` to `7`) or its slug (3 to 64
//! characters of `a` to `z`, `0` to `9` and `-`): the shape of `libs/links/src/id.rs`, written here again so that the
//! proxy does not carry the crates of the server side. The fragment holds `pk`, the public key of the publisher: the
//! one key that may have signed every file of this page. The proxy keeps that key and the link without its fragment.
//! Any other part of the fragment (the share key of a link that is also opened by people) is never read and never
//! kept. A link with no `pk` is refused: the proxy does not learn a publisher from the first file it sees.
//!
//! Plain `http` is taken for a host on this computer only (`127.0.0.1`, `[::1]`, `localhost`): the test beds. A link
//! on any other host is `https`.

use azlin_sdt::text::unhex;

/// The most bytes of a link as the person gives it.
pub const LINK_MAX: usize = 2048;

/// The most bytes of a host name.
pub const HOST_MAX: usize = 253;

/// A public link without its fragment: where the proxy asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicLink {
    /// `https://host` or `https://host:port` (or `http://` for this computer), lower case.
    pub origin: String,
    /// The id or the slug.
    pub id: String,
}

impl PublicLink {
    /// The address the proxy asks: no query, no fragment.
    #[must_use]
    pub fn endpoint(&self) -> String {
        format!("{}/l/{}", self.origin, self.id)
    }

    /// The host and port of the link, for the lines of the status.
    #[must_use]
    pub fn host(&self) -> &str {
        self.origin.split_once("://").map_or(self.origin.as_str(), |(_, rest)| rest)
    }

    /// Reads the address of a link without a fragment (the line of the place file).
    ///
    /// # Errors
    ///
    /// The sentence that says what is wrong with the address.
    pub fn parse_endpoint(text: &str) -> Result<PublicLink, String> {
        if text.contains('#') {
            return Err("the address holds a fragment (#...)".to_string());
        }
        let (link, _) = parse(text)?;
        Ok(link)
    }
}

fn loopback(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "[::1]" | "localhost")
}

pub(crate) fn valid_host(host: &str) -> bool {
    if host.starts_with('[') {
        return host == "[::1]";
    }
    !host.is_empty() && host.len() <= HOST_MAX && !host.starts_with(['-', '.']) && !host.ends_with(['-', '.']) && !host.contains("..") && host.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-' || byte == b'.')
}

/// 12 characters of the base32 alphabet, or a readable name.
fn valid_id(id: &str) -> bool {
    let base32 = id.len() == 12 && id.bytes().all(|byte| byte.is_ascii_lowercase() || (b'2'..=b'7').contains(&byte));
    let slug = (3..=64).contains(&id.len())
        && id.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !id.starts_with('-')
        && !id.ends_with('-')
        && !id.contains("--");
    // A slug of 12 characters of the id alphabet is an id: `/l/<x>` is one or the other (libs/links/src/id.rs).
    base32 || slug
}

/// Reads a link as the person gives it.
///
/// # Errors
///
/// The sentence that says what is wrong: too long, no `https`, a user name in it, a host that is no host, a path
/// that is not `/l/<id>`, a query, no `pk`, a `pk` that is no key.
pub fn parse(text: &str) -> Result<(PublicLink, Option<[u8; 32]>), String> {
    let text = text.trim();
    if text.len() > LINK_MAX {
        return Err(format!("the link is over {LINK_MAX} bytes"));
    }
    if text.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("the link has a space or a control character in it".to_string());
    }
    let (rest, fragment) = match text.split_once('#') {
        Some((rest, fragment)) => (rest, Some(fragment)),
        None => (text, None),
    };
    let (scheme, rest) = rest.split_once("://").ok_or("the link does not begin with https://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "https" && scheme != "http" {
        return Err("the link does not begin with https://".to_string());
    }
    if rest.contains('?') {
        return Err("the link has a query (?...): a link for the proxy has none".to_string());
    }
    let (authority, path) = rest.split_once('/').map_or((rest, ""), |(authority, path)| (authority, path));
    if authority.contains('@') {
        return Err("the link has a user name in it".to_string());
    }
    let authority = authority.to_ascii_lowercase();
    let (host, port) = if let Some(end) = authority.find("]:") {
        (&authority[..=end], Some(&authority[end + 2..]))
    } else if authority.starts_with('[') {
        (authority.as_str(), None)
    } else {
        match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority.as_str(), None),
        }
    };
    if !valid_host(host) {
        return Err(format!("{host:?} is not a host name (lower case letters, digits, - and .)"));
    }
    if scheme == "http" && !loopback(host) {
        return Err("the link is plain http on a host that is not this computer: a link is https".to_string());
    }
    if let Some(port) = port {
        if port.is_empty() || port.len() > 5 || !port.bytes().all(|byte| byte.is_ascii_digit()) || port.parse::<u32>().ok().filter(|port| (1..=65_535).contains(port)).is_none() {
            return Err(format!("the port {port:?} is a number from 1 to 65535"));
        }
    }
    let id = path.strip_prefix("l/").ok_or("the path of the link is /l/ and the id of the link")?;
    if !valid_id(id) {
        return Err(format!("{id:?} is not the id of a link (12 characters of a-z and 2-7) or a slug (3 to 64 characters of a-z, 0-9 and -)"));
    }
    let origin = format!("{scheme}://{authority}");
    let publisher = match fragment {
        None => None,
        Some(fragment) => {
            let mut found = None;
            for part in fragment.split('&') {
                if let Some(value) = part.strip_prefix("pk=") {
                    if found.is_some() {
                        return Err("the link has two pk in its fragment".to_string());
                    }
                    found = Some(unhex::<32>(&value.to_ascii_lowercase()).ok_or("pk in the fragment of the link is 64 hexadecimal digits (the public key of the publisher)")?);
                }
            }
            found
        }
    };
    Ok((PublicLink { origin, id: id.to_string() }, publisher))
}

/// Reads a link that must name its publisher.
///
/// # Errors
///
/// As [`parse`], and the sentence for a link with no `pk`.
pub fn parse_pinned(text: &str) -> Result<(PublicLink, [u8; 32]), String> {
    let (link, publisher) = parse(text)?;
    let publisher = publisher.ok_or("the link has no publisher key: a link for azproxy ends with #pk= and the 64 hexadecimal digits of the public key that signs the page")?;
    Ok((link, publisher))
}

#[cfg(test)]
#[path = "link_test.rs"]
mod tests;
