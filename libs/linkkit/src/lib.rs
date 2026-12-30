//! Azlin linkkit: the client side of links: the URL, its key, and the key that opens a link.
//!
//! A link is `<base>/l/<id>#<key>`. The base is the service (`https://drive.azlin.io`) or a folder
//! that stands in for one (`folder:/srv/files`). The id has 60 random bits and names the link to
//! the server; a readable name (`/l/offer-mueller`) can stand there instead. The key has 256 random
//! bits and is behind the `#`: a browser does not send that part, and the programs that use this
//! crate never do.
//!
//! A link of a storage that somebody else runs has the way there behind its key:
//! `#<key>&at=azlin://203.0.113.7:12611/<key of the server>?map=<root key>`. This is one server of
//! that storage, never a list of them. A link of a storage that the apps know already has none.
//!
//! What opens the content is [`open_key`]: made of the key of the URL, and of what else the sender
//! asked for: the password ([`azlin-linkpass`](../azlin_linkpass/index.html)), and a key that is
//! sealed to the devices of the named people ("only this person can open it"). Whoever lacks one of
//! the parts has a key that opens nothing.
//!
//! | module | what it does |
//! |---|---|
//! | [`make`] | making a link: its id, its keys, and the question to the storage |
//! | [`mine`] | the rows of "My links": the title, and the address to copy it again |
//! | [`own`] | the keys of a link for whoever manages it |
//! | [`visit`] | what a visitor asks, in which order, and what he sees; for the apps and for the page in a browser |
//! | [`request`] | where a visitor puts files, and the key to which he seals them |
//! | [`list`] | the sealed list of the shared files, and reading one of them |
//! | [`text`] | the title and the message |
//! | [`names`] | the names of the files as they are shown and saved |
//! | [`page`] | a link to a bucket of one's own, which no storage server has seen |
//! | `unpack` | the decoders of `azlin-compress` for the files of a link (feature `unpack`) |
//! | `testing` | a storage with one link, for the tests of other crates (feature `testing`) |
//!
//! # What a holder and the server can do
//!
//! - The server knows the id, the sizes, the times and the options. It never sees the key, so it
//!   reads no content, no file name and no title.
//! - Whoever has the whole URL opens a link for `anyone`. Treat it as a secret.
//! - A link for named people opens on their devices only. A URL that is passed on opens nothing.
//! - Content that somebody has downloaded stays with them. Revoking stops new downloads.

#![forbid(unsafe_code)]

pub mod list;
pub mod make;
pub mod mine;
pub mod names;
pub mod own;
pub mod page;
pub mod request;
mod sealed;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod text;
#[cfg(any(test, feature = "unpack"))]
pub mod unpack;
pub mod visit;

use azlin_cluster_map::address::{AzlinText, StorageAddress};
pub use azlin_links::{PublicLinkId, Slug};
use azlin_wire::verbs::AskedLink;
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
    /// Something stands behind the key that is not the way to one storage: the link was cut off, or a newer
    /// program made it.
    #[error("the end of this link cannot be read: copy the whole link")]
    BadEnd,
}

/// What stands between the key and the way to the storage.
const AT: &str = "&at=";

/// A link with its key.
#[derive(Clone, PartialEq, Eq)]
pub struct LinkUrl {
    base: String,
    asked: AskedLink,
    key: Zeroizing<[u8; 32]>,
    /// The way to the storage, when it is one that the apps do not know.
    at: Option<StorageAddress>,
}

/// The id or the readable name, as it stands in the address.
fn name_of(asked: &AskedLink) -> String {
    match asked {
        AskedLink::Id { link } => link.to_string(),
        AskedLink::Slug { slug } => slug.to_string(),
    }
}

/// The way to a storage behind the key.
fn storage_at(text: &str) -> Result<StorageAddress, UrlError> {
    match AzlinText::read(text) {
        Ok(AzlinText::Storage(storage)) => Ok(storage),
        Ok(
            AzlinText::Account(_)
            | AzlinText::Person(_)
            | AzlinText::Invited(_)
            | AzlinText::App(_),
        )
        | Err(_) => Err(UrlError::BadEnd),
    }
}

impl core::fmt::Debug for LinkUrl {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "LinkUrl({}/l/{}#...)", self.base, name_of(&self.asked))
    }
}

impl LinkUrl {
    /// The link `id` of the service `base` with its key.
    ///
    /// # Errors
    ///
    /// [`UrlError::BadBase`].
    pub fn new(base: &str, id: PublicLinkId, key: [u8; 32]) -> Result<LinkUrl, UrlError> {
        LinkUrl::of(base, AskedLink::Id { link: id }, key, None)
    }

    /// The same link with a readable name in place of its id. The key stays.
    #[must_use]
    pub fn named(mut self, slug: Slug) -> LinkUrl {
        self.asked = AskedLink::Slug { slug };
        self
    }

    /// The same link with the way to its storage, for one that the apps do not know.
    #[must_use]
    pub fn at_storage(mut self, storage: StorageAddress) -> LinkUrl {
        self.at = Some(storage);
        self
    }

    fn of(base: &str, asked: AskedLink, key: [u8; 32], at: Option<StorageAddress>) -> Result<LinkUrl, UrlError> {
        let base = base.trim_end_matches('/');
        if base.is_empty() || base.len() > BASE_MAX || base.contains('#') || base.chars().any(char::is_control) {
            return Err(UrlError::BadBase);
        }
        Ok(LinkUrl { base: base.to_string(), asked, key: Zeroizing::new(key), at })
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
        let (base, name) = address.rsplit_once("/l/").ok_or(UrlError::NoId)?;
        // A readable name is refused where it is made when it could be an id.
        let asked = match (name.parse::<PublicLinkId>(), name.parse::<Slug>()) {
            (Ok(link), _) => AskedLink::Id { link },
            (Err(_), Ok(slug)) => AskedLink::Slug { slug },
            (Err(_), Err(_)) => return Err(UrlError::NoId),
        };
        let (key, at) = match key.and_then(|end| end.split_once(AT)) {
            Some((key, at)) => (Some(key), Some(storage_at(at)?)),
            None => (key, None),
        };
        let key = key.filter(|key| !key.is_empty()).ok_or(UrlError::NoKey)?;
        let mut bytes = URL_SAFE_NO_PAD.decode(key).map_err(|_| UrlError::BadKey)?;
        let fixed = <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| UrlError::BadKey);
        bytes.zeroize();
        LinkUrl::of(base, asked, fixed?, at)
    }

    /// The service of the link.
    #[must_use]
    pub fn base(&self) -> &str {
        &self.base
    }

    /// What the server is asked for.
    #[must_use]
    pub fn asked(&self) -> &AskedLink {
        &self.asked
    }

    /// The id. `None` for a link with a readable name: its id is known when it is open.
    #[must_use]
    pub fn id(&self) -> Option<PublicLinkId> {
        match &self.asked {
            AskedLink::Id { link } => Some(*link),
            AskedLink::Slug { .. } => None,
        }
    }

    /// The way to the storage, when the link has one. It brings no trust: the app shows the person who runs that
    /// storage before it asks anything there.
    #[must_use]
    pub fn storage(&self) -> Option<&StorageAddress> {
        self.at.as_ref()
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
        let at = self.at.as_ref().map_or_else(String::new, |storage| format!("{AT}{storage}"));
        Zeroizing::new(format!("{}#{}{at}", self.without_key(), key.as_str()))
    }

    /// The link without its key, to pass the key on another way.
    #[must_use]
    pub fn without_key(&self) -> String {
        format!("{}/l/{}", self.base, name_of(&self.asked))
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
