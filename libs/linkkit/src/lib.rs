//! Azlin linkkit: the client side of links: the URL, its key, and the key that opens a link.
//!
//! A link is `<base>/l/<id>#<key>`. The base is the service (`https://drive.azlin.io`) or a folder
//! that stands in for one (`folder:/srv/files`). The id has 60 random bits and names the link to
//! the server. The key has 256 random bits and is behind the `#`: a browser does not send that
//! part, and the programs that use this crate never do.
//!
//! What opens the content is [`open_key`]: made of the key of the URL, and of what else the sender
//! asked for: the password ([`azlin-linkpass`](../azlin_linkpass/index.html)), and a key that is
//! sealed to the devices of the named people ("only this person can open it"). Whoever lacks one of
//! the parts has a key that opens nothing.
//!
//! A link of another kind opens in a browser, and no server looks at it: [`page`].
//!
//! # What a holder and the server can do
//!
//! - The server knows the id, the sizes, the times and the options. It never sees the key, so it
//!   reads no content, no file name and no title.
//! - Whoever has the whole URL opens a link for `anyone`. Treat it as a secret.
//! - A link for named people opens on their devices only. A URL that is passed on opens nothing.
//! - Content that somebody has downloaded stays with them. Revoking stops new downloads.

#![forbid(unsafe_code)]

pub mod page;

use azlin_links::PublicLinkId;
use azul_crypto::kdf::{kdf, Context};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use zeroize::{Zeroize as _, Zeroizing};

/// The longest URL that is read.
pub const URL_MAX: usize = 8192;
/// The most bytes of a base.
pub const BASE_MAX: usize = 4096;

const OPEN_KEY: Context = Context("azlin-linkkit open key v1");

/// Why a text is no link.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum UrlError {
    /// It is longer than [`URL_MAX`].
    #[error("a link has at most {URL_MAX} bytes")]
    TooLong,
    /// The part `/l/<id>` is missing or no id.
    #[error("this is not a link: it has no link id")]
    NoId,
    /// The key behind `#` is missing: a link that was copied without its key.
    #[error("the key of this link is missing: it is the part behind #")]
    NoKey,
    /// The key behind `#` is damaged.
    #[error("the key of this link is damaged: copy the whole link")]
    BadKey,
    /// The base is empty, too long, or has a `#`.
    #[error("the address in front of the link id cannot be used")]
    BadBase,
}

/// A link with its key.
#[derive(Clone, PartialEq, Eq)]
pub struct LinkUrl {
    base: String,
    id: PublicLinkId,
    key: Zeroizing<[u8; 32]>,
}

impl core::fmt::Debug for LinkUrl {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "LinkUrl({}/l/{}#...)", self.base, self.id)
    }
}

impl LinkUrl {
    /// The link `id` of the service `base` with its key.
    ///
    /// # Errors
    ///
    /// [`UrlError::BadBase`].
    pub fn new(base: &str, id: PublicLinkId, key: [u8; 32]) -> Result<LinkUrl, UrlError> {
        let base = base.trim_end_matches('/');
        if base.is_empty() || base.len() > BASE_MAX || base.contains('#') || base.chars().any(char::is_control) {
            return Err(UrlError::BadBase);
        }
        Ok(LinkUrl { base: base.to_string(), id, key: Zeroizing::new(key) })
    }

    /// Reads a link.
    ///
    /// # Errors
    ///
    /// What is wrong with it. The error never holds the text.
    pub fn parse(text: &str) -> Result<LinkUrl, UrlError> {
        let text = text.trim();
        if text.len() > URL_MAX {
            return Err(UrlError::TooLong);
        }
        let (address, key) = match text.split_once('#') {
            Some((address, key)) => (address, Some(key)),
            None => (text, None),
        };
        let (base, id) = address.rsplit_once("/l/").ok_or(UrlError::NoId)?;
        let id = id.parse::<PublicLinkId>().map_err(|_| UrlError::NoId)?;
        let key = key.filter(|key| !key.is_empty()).ok_or(UrlError::NoKey)?;
        let mut bytes = URL_SAFE_NO_PAD.decode(key).map_err(|_| UrlError::BadKey)?;
        let fixed = <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| UrlError::BadKey);
        bytes.zeroize();
        LinkUrl::new(base, id, fixed?)
    }

    /// The service of the link.
    #[must_use]
    pub fn base(&self) -> &str {
        &self.base
    }

    /// The id: what the server is asked for.
    #[must_use]
    pub fn id(&self) -> PublicLinkId {
        self.id
    }

    /// The key of the URL.
    #[must_use]
    pub fn key(&self) -> &[u8; 32] {
        &self.key
    }

    /// The whole link. A secret.
    #[must_use]
    pub fn to_text(&self) -> Zeroizing<String> {
        let key = Zeroizing::new(URL_SAFE_NO_PAD.encode(self.key.as_slice()));
        Zeroizing::new(format!("{}#{}", self.without_key(), key.as_str()))
    }

    /// The link without its key, to pass the key on another way.
    #[must_use]
    pub fn without_key(&self) -> String {
        format!("{}/l/{}", self.base, self.id)
    }
}

/// The key that opens a link's content: from the key of the URL, the key the password gives and
/// the key sealed to the named people. A part that is given and one that is not give different keys.
///
/// # Errors
///
/// What azlin-crypto says.
pub fn open_key(
    url_key: &[u8; 32],
    password: Option<&[u8; 32]>,
    person: Option<&[u8; 32]>,
) -> Result<Zeroizing<[u8; 32]>, azul_crypto::CryptoError> {
    let none = [0u8; 32];
    let has = [u8::from(password.is_some()), u8::from(person.is_some())];
    let mut out = Zeroizing::new([0u8; 32]);
    let parts: [&[u8]; 4] = [&has, url_key, password.unwrap_or(&none), person.unwrap_or(&none)];
    kdf(&OPEN_KEY, &parts, out.as_mut_slice())?;
    Ok(out)
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;
