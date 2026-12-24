//! Deploy keys: a key that puts versions of ONE site on its servers over HTTPS, for a program that has no login on a server (a CI job).
//!
//! - [`list`]: the keys of a site, in one text that the owner signs and every server of the site holds.
//! - [`ticket`]: what a key signs for one upload.
//! - [`door`]: the address that takes an upload.
//! - [`take`]: what a server does with it: the rules, the previews, what waits for a person.
//! - [`share`]: how a server that was off gets what the others took.
//! - [`owner`], [`command`]: the owner's computer. [`send`]: the computer that has the key.
//!
//! **What a key is.** A publisher key of its own ([`azlin_sdt::keys::OwnerKeys`]), so a version that it signed says which key that was. It is not
//! the publisher that the site is pinned to, and a version of it never moves that pin.
//!
//! **What a stolen key can do.** Change what its one site shows, and nothing else: a version of a key asks for nothing that the owner did not let
//! on the site himself ([`take::let_by_owner`]). For a site with an app that includes the program of the app, which reads the secrets and the
//! database that the site has already. A key that may make previews makes none of a site with an app. The owner stops a key with the next
//! list; what is live then stays live, and its previews close.
//!
//! **What a stranger hears.** Until the signature of a listed key is checked, every request to the address gets the same 404, on a site with
//! keys and on one without.

use azlin_sdt::{
    keys::OwnerKeys,
    suite::KEY_BYTES,
    text::{hex, unhex},
    Suite,
};
use azul_crypto::{hash::blake3_256, Rng};
use zeroize::Zeroizing;

use crate::records::Refusal;

pub mod command;
#[cfg(feature = "server")]
pub mod door;
pub mod list;
pub mod owner;
pub mod room;
pub mod send;
pub mod share;
pub mod take;
pub mod ticket;

/// The address that takes an upload ([`door`]), on every site.
pub static PATH: &str = "/.well-known/azproxy-deploy";
/// The first word of the text of a key: a scanner for secrets finds it by this.
pub static SECRET_WORD: &str = "azlin-deploy-1";

/// The secret half of a deploy key, with the site that it is for.
#[derive(Clone)]
pub struct Secret {
    pub site: String,
    suite: Suite,
    seed: Zeroizing<[u8; KEY_BYTES]>,
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Secret({})", self.site)
    }
}

fn refused(text: &str) -> Refusal {
    Refusal::new("deploy-key", text)
}

impl Secret {
    /// A new key for `site`.
    ///
    /// # Errors
    ///
    /// `deploy-key` when the random source does not answer.
    pub fn generate(site: &str, rng: &mut dyn Rng) -> Result<Secret, Refusal> {
        let suite = Suite::DEFAULT;
        let mut seed = Zeroizing::new([0u8; KEY_BYTES]);
        suite.random(rng, &mut *seed).map_err(|_| refused("the random source failed"))?;
        Ok(Secret { site: site.to_string(), suite, seed })
    }

    /// The text of the key, one line: `azlin-deploy-1:HOST:SUITE:SEED`.
    #[must_use]
    pub fn to_text(&self) -> Zeroizing<String> {
        let seed = Zeroizing::new(hex(&*self.seed));
        Zeroizing::new(format!("{SECRET_WORD}:{}:{}:{}", self.site, self.suite.id(), *seed))
    }

    /// Reads the text of a key. White space around it is no part of it (a secret of a forge often ends with a line break).
    ///
    /// # Errors
    ///
    /// `deploy-key` for text that is no key. The text is in no message.
    pub fn from_text(text: &str) -> Result<Secret, Refusal> {
        let parts: Vec<&str> = text.trim().split(':').collect();
        let [word, site, suite, seed] = parts.as_slice() else { return Err(refused("this is no deploy key: it is one line that begins with azlin-deploy-1")) };
        if *word != SECRET_WORD || !crate::store::valid_site_name(site) {
            return Err(refused("this is no deploy key: it is one line that begins with azlin-deploy-1"));
        }
        let suite = suite.parse().ok().and_then(|id| Suite::from_id(id).ok()).filter(|suite| *suite == Suite::DEFAULT).ok_or_else(|| refused("this deploy key is of a kind that this program does not know: update azproxy"))?;
        let seed = Zeroizing::new(unhex::<KEY_BYTES>(seed).ok_or_else(|| refused("this deploy key is not whole"))?);
        Ok(Secret { site: (*site).to_string(), suite, seed })
    }

    #[must_use]
    pub fn suite(&self) -> Suite {
        self.suite
    }

    pub(crate) fn seed(&self) -> &[u8; KEY_BYTES] {
        &self.seed
    }

    /// The keys that a package is signed with. The two halves that only the old container needs are made of the seed, so that a key stays one
    /// short line.
    ///
    /// # Errors
    ///
    /// `deploy-key` when the signature role refuses the seed.
    pub fn keys(&self) -> Result<OwnerKeys, Refusal> {
        let part = |label: &str| Zeroizing::new(blake3_256(&[label.as_bytes(), &self.seed[..]].concat()));
        let (root, slot) = (part("azproxy deploy key root"), part("azproxy deploy key slot"));
        let text = Zeroizing::new(format!("{}\nsuite {}\nroot {}\nslot {}\nsigning {}\n", azlin_sdt::keys::OWNER_HEADER, self.suite.id(), hex(&*root), hex(&*slot), hex(&*self.seed)));
        OwnerKeys::from_text(&text).map_err(|error| refused(&error.detail))
    }

    /// The id of the key: what the list and every version of it name.
    ///
    /// # Errors
    ///
    /// As [`Secret::keys`].
    pub fn id(&self) -> Result<[u8; 32], Refusal> {
        let public = self.suite.signer_public(&self.seed).map_err(|error| refused(&error.detail))?;
        Ok(self.suite.publisher_id(&public))
    }
}

/// The digits of an id that are shown.
const SHOWN_DIGITS: usize = 12;

/// An id as a person reads it.
#[must_use]
pub fn short(id: &[u8; 32]) -> String {
    hex(id).chars().take(SHOWN_DIGITS).collect()
}

#[cfg(all(test, unix))]
#[path = "bed_test.rs"]
mod bed;
#[cfg(all(test, unix))]
#[path = "mod_test.rs"]
mod tests;
