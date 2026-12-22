//! The Web Key Directory (draft-koch-openpgp-webkey-service): the key of an address, asked from the
//! domain of the address over HTTPS.
//!
//! The question tells the domain, and whoever watches the line, that somebody wants to write to the
//! address. So nothing here asks by itself: the app asks when the person writes an encrypted message to
//! somebody without a key, or presses the button. Never while a message is read.

use azul_crypto::compat::wkd_local_part_hash;

use crate::{
    address,
    engine::{Cert, Engine},
    error::{cap, Error},
    limits::Limits,
};

/// The two places a directory can be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    /// `openpgpkey.<domain>`: asked first.
    pub advanced: Url,
    /// The domain itself: asked only when the name `openpgpkey.<domain>` does not exist.
    pub direct: Url,
}

/// An `https` address, in its parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    pub host: String,
    /// The path and the query, from the first slash on.
    pub path: String,
}

impl Url {
    #[must_use]
    pub fn text(&self) -> String {
        format!("https://{}{}", self.host, self.path)
    }

    /// Reads an absolute `https` address without a user, a port or a fragment.
    fn parse(text: &str) -> Option<Url> {
        let rest = text.get(..8).filter(|s| s.eq_ignore_ascii_case("https://")).and_then(|_| text.get(8..))?;
        let slash = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (host, path) = rest.split_at(slash);
        let path = path.split('#').next().unwrap_or_default();
        let path = if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
        is_host(host).then(|| Url { host: host.to_ascii_lowercase(), path })
    }
}

/// Whether the text is a full domain name in ASCII: at least two labels, the last one no number. An IP
/// address, `localhost` and a name with a port are not asked.
fn is_host(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    host.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && labels.last().is_some_and(|l| !l.bytes().all(|b| b.is_ascii_digit()))
}

/// z-base-32 of whole bytes, without padding.
#[must_use]
pub fn zbase32(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 32] = b"ybndrfg8ejkmcpqxot1uwisza345h769";
    let mut out = String::with_capacity(bytes.len() * 8 / 5 + 1);
    let (mut held, mut bits) = (0u32, 0u32);
    let mut push = |index: u32| out.push(char::from(LETTERS.get((index & 31) as usize).copied().unwrap_or(b'y')));
    for b in bytes {
        held = held << 8 | u32::from(*b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            push(held >> bits);
        }
        held &= (1 << bits) - 1;
    }
    if bits > 0 {
        push(held << (5 - bits));
    }
    out
}

/// Where the key of an address is asked for.
///
/// # Errors
///
/// `Refused` for an address without a public domain name. A domain with letters outside ASCII is refused
/// as well until the app hands in its ASCII form.
pub fn places(address: &str) -> Result<Places, Error> {
    let address = address.trim();
    address::normal(address).ok_or(Error::Refused("address"))?;
    let (local, domain) = address.split_once('@').ok_or(Error::Refused("address"))?;
    let domain = domain.to_ascii_lowercase();
    if !is_host(&domain) {
        return Err(Error::Refused("domain"));
    }
    let hash = zbase32(&wkd_local_part_hash(local.to_ascii_lowercase().as_bytes()));
    // The local part as it was typed, percent-encoded: a directory may tell capitals apart.
    let plain: String = local
        .bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") })
        .collect();
    Ok(Places {
        advanced: Url { host: format!("openpgpkey.{domain}"), path: format!("/.well-known/openpgpkey/{domain}/hu/{hash}?l={plain}") },
        direct: Url { host: domain, path: format!("/.well-known/openpgpkey/hu/{hash}?l={plain}") },
    })
}

/// What a server answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The name does not exist (the DNS says so; a time-out does not).
    NoSuchName,
    /// A response: its status, its `Location` and at most `limit` + 1 bytes of its body.
    Response { status: u16, location: Option<String>, body: Vec<u8> },
    /// No answer: no connection, no valid certificate.
    Failed,
}

/// The app's HTTPS client: one GET, no redirect followed, no cookies, the certificate checked, no
/// `Referer`, at most `limit` + 1 bytes read.
pub trait Fetch {
    fn get(&mut self, url: &Url, limit: usize) -> Answer;
}

/// Redirects within one host that are followed.
const REDIRECTS: usize = 2;

/// The key of `address` from the directory of its domain, reduced to that address; `None` when the
/// directory has none.
///
/// # Errors
///
/// `Refused` for an address without a directory, for a redirect to another host, and for an answer that
/// has no key with the address. `TooLarge` for an answer above the cap. `Io` when nothing answered.
pub fn look_up(address: &str, fetch: &mut dyn Fetch, engine: &dyn Engine, limits: &Limits) -> Result<Option<Cert>, Error> {
    let places = places(address)?;
    let answer = match ask(&places.advanced, fetch, limits)? {
        // Only a name that does not exist allows the direct place. An error of the first one must not lead
        // to the second: that would let anyone who can disturb the first choose the place.
        Answer::NoSuchName => ask(&places.direct, fetch, limits)?,
        answer => answer,
    };
    let body = match answer {
        Answer::Response { status: 200, body, .. } => body,
        Answer::Response { status: 404 | 410, .. } => return Ok(None),
        Answer::Response { .. } | Answer::NoSuchName | Answer::Failed => return Err(Error::Io(std::io::ErrorKind::NotConnected)),
    };
    if body.is_empty() {
        return Ok(None);
    }
    let certs = engine.public_keys(&body, limits)?;
    cap("keys", certs.len(), limits.keys_in_file)?;
    // The newest key with the address; what else the server put there is dropped.
    let newest = certs.into_iter().filter(|cert| cert.has_address(address)).max_by_key(|cert| (!cert.revoked, cert.created));
    newest.map(|cert| engine.only_address(&cert, address, limits)).transpose()?.map_or(Err(Error::Refused("user-id")), |cert| Ok(Some(cert)))
}

/// One place, with redirects inside its host.
fn ask(place: &Url, fetch: &mut dyn Fetch, limits: &Limits) -> Result<Answer, Error> {
    let mut url = place.clone();
    for _ in 0..=REDIRECTS {
        let answer = fetch.get(&url, limits.wkd_answer);
        let Answer::Response { status, location, body } = &answer else {
            return Ok(answer);
        };
        if !matches!(status, 301 | 302 | 303 | 307 | 308) {
            cap("wkd-answer", body.len(), limits.wkd_answer)?;
            return Ok(answer);
        }
        let to = location.as_deref().ok_or(Error::Malformed("redirect"))?;
        let next =
            if to.starts_with('/') && !to.starts_with("//") { Some(Url { host: url.host.clone(), path: to.to_string() }) } else { Url::parse(to) };
        url = next.filter(|next| next.host == place.host && is_path(&next.path)).ok_or(Error::Refused("redirect"))?;
    }
    Err(Error::Refused("redirect"))
}

fn is_path(path: &str) -> bool {
    path.len() <= 2048 && path.bytes().all(|b| b.is_ascii_graphic())
}

#[cfg(test)]
#[path = "wkd_test.rs"]
mod wkd_test;
