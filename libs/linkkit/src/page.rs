//! A link that opens in a browser, and that no server opens: `<page>#m=<address>&k=<key>`, or `<page>#l=<address>&k=<key>`.
//!
//! The page is a set of static files that any web server can hold. That server never gets the key, but it sends the
//! code that works with the key: whoever holds it could send another code. Everything behind the `#` stays in the browser:
//! `m` is where the sealed list of the files is downloaded (a signed address of the bucket, good for some days), `k`
//! is the key. A link that lasts longer has `l` in place of `m`: a server that signs a new address whenever the link is
//! opened, and that is told as little as the bucket. With a password there is `p` too: the salt and the cost of the password hash. Then the key of the
//! list is made of `k` and the password, and whoever has the link alone opens nothing.
//!
//! What a holder can do: whoever has the whole link and no password can guess, at the cost of Argon2id for each
//! guess, because no server counts. The bucket sees which sealed objects are fetched, never a name or a key.

use azlin_linkpass::{answer, register, Challenge};
pub use azlin_linkpass::PassError;
use azul_crypto::{pwhash::KdfCost, Policy, Rng};
use zeroize::Zeroizing;

use crate::{open_key, UrlError, BASE_MAX};

/// The longest link of this kind that is read: a signed address with a session token has some thousand bytes.
pub const PAGE_LINK_MAX: usize = 32 * 1024;

/// The cost of the password. It is worked out in a browser, also on a phone, where a tab does not get the 512 MiB of
/// `azul_crypto::pwhash::COST_PHONE`. Whoever guesses needs the whole link first: the password is mixed with its key.
pub const COST_PAGE: KdfCost = KdfCost { memory_kib: 128 * 1024, passes: 3, lanes: 4 };
/// The most memory a link may ask of the browser that opens it, in KiB.
const MEMORY_MAX_KIB: u32 = 512 * 1024;
/// The shortest password of such a link, in characters: no server counts the guesses.
pub const PASSWORD_MIN: usize = 8;

/// A link to the page.
#[derive(Clone, PartialEq, Eq)]
pub struct PageLink {
    /// Where the sealed list is, or who says where ([`PageLink::served`]).
    pub list: String,
    /// Whether [`PageLink::list`] is a server that is asked for the address of the list, and for those of the files.
    pub served: bool,
    key: Zeroizing<[u8; 32]>,
    password: Option<Challenge>,
}

impl core::fmt::Debug for PageLink {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "PageLink(password: {})", self.password.is_some())
    }
}

/// The secrets of a new link: the key that goes into it, and the key its list is sealed with.
pub struct NewKeys {
    url_key: Zeroizing<[u8; 32]>,
    password: Option<Challenge>,
    /// What seals the list.
    pub list_key: Zeroizing<[u8; 32]>,
}

impl NewKeys {
    /// New keys, for a link with a password when there is one.
    ///
    /// # Errors
    ///
    /// [`PassError::Length`] for a password under [`PASSWORD_MIN`] characters or one that is too long (its text names the
    /// shorter length of the links that a server watches), and without random bytes.
    pub fn new(password: Option<&str>, rng: &mut dyn Rng) -> Result<NewKeys, PassError> {
        let mut url_key = Zeroizing::new([0u8; 32]);
        rng.fill(url_key.as_mut_slice()).map_err(azul_crypto::CryptoError::from)?;
        let Some(password) = password else {
            return Ok(NewKeys { list_key: url_key.clone(), url_key, password: None });
        };
        if password.chars().count() < PASSWORD_MIN {
            return Err(PassError::Length);
        }
        let (record, answer) = register(&Policy::strongest(), password, &url_key, COST_PAGE, rng)?;
        let list_key = open_key(&url_key, Some(&answer.open_key), None)?;
        Ok(NewKeys { url_key, password: Some(record.challenge()), list_key })
    }

    /// The link to the list at `list`; `served`: to a server that says where the list is.
    #[must_use]
    pub fn link(&self, list: &str, served: bool) -> PageLink {
        PageLink { list: list.to_string(), served, key: self.url_key.clone(), password: self.password }
    }
}

impl PageLink {
    /// Reads the part of a link behind its `#`, or a whole link.
    ///
    /// # Errors
    ///
    /// What is wrong with it. The error never holds the text.
    pub fn parse(text: &str) -> Result<PageLink, UrlError> {
        let text = text.trim();
        if text.len() > PAGE_LINK_MAX {
            return Err(UrlError::TooLong);
        }
        let fragment = text.split_once('#').map_or(text, |(_, fragment)| fragment);
        let (mut list, mut key, mut password) = (None, None, None);
        for (name, value) in fragment.split('&').filter_map(|part| part.split_once('=')) {
            match name {
                "m" | "l" => list = Some((percent_decode(value).ok_or(UrlError::BadBase)?, name == "l")),
                "k" => key = Some(value),
                "p" => password = Some(challenge_of(value).ok_or(UrlError::BadKey)?),
                _ => {}
            }
        }
        let (list, served) = list.filter(|(list, _)| !list.is_empty()).ok_or(UrlError::NoId)?;
        let key = key.filter(|key| !key.is_empty()).ok_or(UrlError::NoKey)?;
        let key = key_of(key).ok_or(UrlError::BadKey)?;
        Ok(PageLink { list, served, key, password })
    }

    /// The whole link, to the page at the address `page`. A secret.
    ///
    /// # Errors
    ///
    /// [`UrlError::BadBase`] for an address with a `#` or none at all.
    pub fn to_text(&self, page: &str) -> Result<Zeroizing<String>, UrlError> {
        if page.is_empty() || page.len() > BASE_MAX || page.contains('#') || page.chars().any(char::is_control) {
            return Err(UrlError::BadBase);
        }
        let name = if self.served { 'l' } else { 'm' };
        let mut out = Zeroizing::new(format!("{page}#{name}={}&k={}", percent_encode(&self.list), to_hex(self.key.as_slice())));
        if let Some(Challenge { salt, cost }) = &self.password {
            out.push_str(&format!("&p={}.{}.{}.{}", to_hex(salt), cost.memory_kib, cost.passes, cost.lanes));
        }
        Ok(out)
    }

    /// Whether the link needs a password.
    #[must_use]
    pub fn needs_password(&self) -> bool {
        self.password.is_some()
    }

    /// The key that opens the list. A wrong password gives a key too: it opens nothing.
    ///
    /// # Errors
    ///
    /// [`PassError::Length`] for a password of a length that none has, and a cost over the caps.
    pub fn list_key(&self, password: Option<&str>) -> Result<Zeroizing<[u8; 32]>, PassError> {
        match (&self.password, password) {
            (None, _) => Ok(self.key.clone()),
            (Some(challenge), Some(password)) => {
                let answer = answer(&Policy::strongest(), password, &self.key, challenge)?;
                Ok(open_key(&self.key, Some(&answer.open_key), None)?)
            }
            (Some(_), None) => Err(PassError::Length),
        }
    }
}

fn key_of(text: &str) -> Option<Zeroizing<[u8; 32]>> {
    let bytes = Zeroizing::new(from_hex(text)?);
    <[u8; 32]>::try_from(bytes.as_slice()).ok().map(Zeroizing::new)
}

fn challenge_of(text: &str) -> Option<Challenge> {
    let mut parts = text.split('.');
    let salt = <[u8; 16]>::try_from(from_hex(parts.next()?)?.as_slice()).ok()?;
    let mut number = || parts.next()?.parse::<u32>().ok();
    let cost = KdfCost { memory_kib: number()?, passes: number()?, lanes: number()? };
    (parts.next().is_none() && cost.memory_kib <= MEMORY_MAX_KIB).then_some(Challenge { salt, cost })
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok()).collect()
}

/// Everything but letters, digits and `-._~` as `%XX`.
fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3 / 2);
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(byte) = bytes.get(at) {
        if *byte == b'%' {
            let digits = text.get(at + 1..at + 3).filter(|digits| digits.bytes().all(|b| b.is_ascii_hexdigit()))?;
            out.push(u8::from_str_radix(digits, 16).ok()?);
            at += 3;
        } else {
            out.push(*byte);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
#[path = "page_test.rs"]
mod page_test;
