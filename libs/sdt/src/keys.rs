//! The key files of azproxy: the owner's, and the proxy's. Both are small versioned texts, one `name
//! value` pair a line, read strictly: an unknown line, a repeated line, a version this build does not
//! know, or a suite it does not know is refused, never skipped. A key file names its suite by number, so
//! a later suite changes the file's `suite` line and nothing at a call site.
//!
//! The text is the owner's secret: a caller writes it to a file that only the owner can read (mode 0600)
//! and never puts it into an argument list or a log. [`OwnerKeys`] and [`BridgeKey`] wipe their bytes
//! when they are dropped and print nothing of them with `Debug`.
//!
//! Every secret is 32 bytes in every suite: the key pair of a key slot and the two signing keys of suite 3 are made from
//! the secret by `azlin-crypto` (see `suite.rs`), so the file is the same size whatever the suite. The public keys are
//! made when the keys are made or read and are kept with them, because those of suite 3 are large and take a moment.

use std::fmt;

use azul_crypto::rng::Rng;
use zeroize::Zeroizing;

use crate::{
    error::{Result, SdtError},
    suite::{Suite, DIGEST_BYTES, KEY_BYTES},
    text::{hex, unhex, unhex_vec},
};

/// The first line of an owner's key file.
pub const OWNER_HEADER: &str = "azproxy-owner-key 1";
/// The first line of the proxy's key file.
pub const BRIDGE_HEADER: &str = "azproxy-bridge-key 1";
/// The largest key file this build reads.
pub const MAX_KEY_FILE_BYTES: usize = 1024;

/// The owner's keys: the root key `SK` of the site, the secret of the owner's own key slot, and the
/// seed that signs a build.
pub struct OwnerKeys {
    pub suite: Suite,
    pub root: Zeroizing<[u8; KEY_BYTES]>,
    pub slot_secret: Zeroizing<[u8; KEY_BYTES]>,
    pub signing_seed: Zeroizing<[u8; KEY_BYTES]>,
    slot_public: Vec<u8>,
    publisher: [u8; DIGEST_BYTES],
}

impl fmt::Debug for OwnerKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OwnerKeys(..)")
    }
}

/// The proxy's key: the secret of its key slot.
pub struct BridgeKey {
    pub suite: Suite,
    pub slot_secret: Zeroizing<[u8; KEY_BYTES]>,
    slot_public: Vec<u8>,
}

impl fmt::Debug for BridgeKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BridgeKey(..)")
    }
}

fn random_key(suite: Suite, rng: &mut dyn Rng) -> Result<Zeroizing<[u8; KEY_BYTES]>> {
    let mut key = Zeroizing::new([0u8; KEY_BYTES]);
    suite.random(rng, &mut *key)?;
    Ok(key)
}

impl OwnerKeys {
    /// The keys with these secrets, and their public keys.
    fn assemble(suite: Suite, root: Zeroizing<[u8; KEY_BYTES]>, slot_secret: Zeroizing<[u8; KEY_BYTES]>, signing_seed: Zeroizing<[u8; KEY_BYTES]>) -> Result<OwnerKeys> {
        let slot_public = suite.slot_public(&slot_secret)?;
        let publisher = suite.publisher_id(&suite.signer_public(&signing_seed)?);
        Ok(OwnerKeys { suite, root, slot_secret, signing_seed, slot_public, publisher })
    }

    /// New random keys under `suite`.
    ///
    /// # Errors
    ///
    /// `sdt-rng` when the random source fails.
    pub fn generate(suite: Suite, rng: &mut dyn Rng) -> Result<OwnerKeys> {
        let root = random_key(suite, rng)?;
        let slot_secret = random_key(suite, rng)?;
        let signing_seed = random_key(suite, rng)?;
        OwnerKeys::assemble(suite, root, slot_secret, signing_seed)
    }

    /// The public key of the owner's slot ([`Suite::slot_public_bytes`] long).
    #[must_use]
    pub fn slot_public(&self) -> Vec<u8> {
        self.slot_public.clone()
    }

    /// The id of the publisher that these keys sign as: what a link pins (`#pk=`) and a proxy keeps. For suite 1 it is the public
    /// key that checks the signatures, for suite 3 a hash of the two (`Suite::publisher_id`).
    #[must_use]
    pub fn publisher(&self) -> [u8; DIGEST_BYTES] {
        self.publisher
    }

    /// The text of the key file.
    #[must_use]
    pub fn to_text(&self) -> Zeroizing<String> {
        let mut text = Zeroizing::new(String::new());
        text.push_str(OWNER_HEADER);
        text.push('\n');
        text.push_str(&format!("suite {}\n", self.suite.id()));
        text.push_str(&format!("root {}\n", hex(&*self.root)));
        text.push_str(&format!("slot {}\n", hex(&*self.slot_secret)));
        text.push_str(&format!("signing {}\n", hex(&*self.signing_seed)));
        text
    }

    /// Reads the text of a key file.
    ///
    /// # Errors
    ///
    /// `sdt-key-file` for a file that is not exactly an owner's key file (the diagnostic names the
    /// line), `sdt-reject-suite` for a suite this build does not know.
    pub fn from_text(text: &str) -> Result<OwnerKeys> {
        let mut lines = Lines::new(text, OWNER_HEADER)?;
        let suite = lines.suite()?;
        let root = lines.key("root")?;
        let slot_secret = lines.key("slot")?;
        let signing_seed = lines.key("signing")?;
        lines.end()?;
        OwnerKeys::assemble(suite, root, slot_secret, signing_seed)
    }
}

impl BridgeKey {
    /// A new random key under `suite`.
    ///
    /// # Errors
    ///
    /// `sdt-rng` when the random source fails.
    pub fn generate(suite: Suite, rng: &mut dyn Rng) -> Result<BridgeKey> {
        BridgeKey::assemble(suite, random_key(suite, rng)?)
    }

    /// The key with this secret, and its public key.
    fn assemble(suite: Suite, slot_secret: Zeroizing<[u8; KEY_BYTES]>) -> Result<BridgeKey> {
        let slot_public = suite.slot_public(&slot_secret)?;
        Ok(BridgeKey { suite, slot_secret, slot_public })
    }

    /// The public key of the proxy's slot: what the owner needs to write a slot for it ([`Suite::slot_public_bytes`] long).
    #[must_use]
    pub fn slot_public(&self) -> Vec<u8> {
        self.slot_public.clone()
    }

    /// The public key of the slot of this secret under the newest suite ([`Suite::DEFAULT`]): what the proxy announces and what an
    /// owner seals to. The secret is the same 32 bytes in every suite, so a key that was made under suite 1 is announced under
    /// suite 3 with no new key: the files it holds open as before, and the new ones are sealed to this public key.
    ///
    /// # Errors
    ///
    /// `sdt-crypto` when `azlin-crypto` refuses to make the key pair (it does not, for a secret of 32 bytes).
    pub fn announced_public(&self) -> Result<Vec<u8>> {
        if self.suite == Suite::DEFAULT {
            Ok(self.slot_public.clone())
        } else {
            Suite::DEFAULT.slot_public(&self.slot_secret)
        }
    }

    /// The text of the key file.
    #[must_use]
    pub fn to_text(&self) -> Zeroizing<String> {
        let mut text = Zeroizing::new(String::new());
        text.push_str(BRIDGE_HEADER);
        text.push('\n');
        text.push_str(&format!("suite {}\n", self.suite.id()));
        text.push_str(&format!("slot {}\n", hex(&*self.slot_secret)));
        text
    }

    /// Reads the text of a key file.
    ///
    /// # Errors
    ///
    /// As [`OwnerKeys::from_text`].
    pub fn from_text(text: &str) -> Result<BridgeKey> {
        let mut lines = Lines::new(text, BRIDGE_HEADER)?;
        let suite = lines.suite()?;
        let slot_secret = lines.key("slot")?;
        lines.end()?;
        BridgeKey::assemble(suite, slot_secret)
    }
}

/// The public key of a slot as text, for a person and for a file that carries it (`BRIDGE_PUBLIC=`).
#[must_use]
pub fn public_text(public: &[u8]) -> String {
    hex(public)
}

/// The most digits that the text of a public key has: those of the largest of the suites (3,330 for suite 3). A caller that cuts
/// a line to a length takes this one, never a number of its own.
#[must_use]
pub fn public_digits_max() -> usize {
    [Suite::V1, Suite::V3].into_iter().map(|suite| 2 * suite.slot_public_bytes()).max().unwrap_or(0)
}

/// The public key from its text: lower-case hexadecimal digits, as many as the public key of one of the suites has
/// (64 for suite 1, 3,330 for suite 3).
///
/// # Errors
///
/// `sdt-key-file` when the text is not that.
pub fn public_from_text(text: &str) -> Result<Vec<u8>> {
    let sizes = format!("{} for suite 1, {} for suite 3", 2 * Suite::V1.slot_public_bytes(), 2 * Suite::V3.slot_public_bytes());
    let bytes = unhex_vec(text.trim()).ok_or_else(|| SdtError::key("sdt-key-file", format!("a public key is lower-case hexadecimal digits ({sizes})")))?;
    if Suite::of_public_len(bytes.len()).is_none() {
        return Err(SdtError::key("sdt-key-file", format!("a public key of {} digits is the key of no suite this build knows ({sizes})", 2 * bytes.len())));
    }
    Ok(bytes)
}

struct Lines<'a> {
    rest: std::str::Lines<'a>,
    number: usize,
}

impl<'a> Lines<'a> {
    fn new(text: &'a str, header: &str) -> Result<Lines<'a>> {
        if text.len() > MAX_KEY_FILE_BYTES {
            return Err(SdtError::key("sdt-key-file", format!("a key file is at most {MAX_KEY_FILE_BYTES} bytes; this one is {}", text.len())));
        }
        let mut rest = text.lines();
        match rest.next() {
            Some(first) if first == header => Ok(Lines { rest, number: 1 }),
            Some(first) if first.starts_with(header.split(' ').next().unwrap_or(header)) => {
                Err(SdtError::key("sdt-key-file-version", format!("the key file is of a version this build does not read (line 1 is {first:?}, this build reads {header:?})")))
            }
            _ => Err(SdtError::key("sdt-key-file", format!("this is no key file of this kind (line 1 should be {header:?})"))),
        }
    }

    fn line(&mut self, name: &str) -> Result<&'a str> {
        self.number += 1;
        let line = self.rest.next().ok_or_else(|| SdtError::key("sdt-key-file", format!("the key file ends before its line {name:?}")))?;
        let (word, value) = line.split_once(' ').ok_or_else(|| SdtError::key("sdt-key-file", format!("line {} should be {name:?} and a value", self.number)))?;
        if word != name {
            return Err(SdtError::key("sdt-key-file", format!("line {} should start with {name:?}, not {word:?}", self.number)));
        }
        Ok(value)
    }

    fn suite(&mut self) -> Result<Suite> {
        let value = self.line("suite")?;
        let id: u8 = value.parse().map_err(|_| SdtError::key("sdt-key-file", format!("line {}: the suite is a number", self.number)))?;
        Suite::from_id(id)
    }

    fn key(&mut self, name: &str) -> Result<Zeroizing<[u8; KEY_BYTES]>> {
        let value = self.line(name)?;
        unhex::<KEY_BYTES>(value).map(Zeroizing::new).ok_or_else(|| SdtError::key("sdt-key-file", format!("line {}: {name} is 64 lower-case hexadecimal digits", self.number)))
    }

    fn end(&mut self) -> Result<()> {
        match self.rest.next() {
            None => Ok(()),
            Some(_) => Err(SdtError::key("sdt-key-file", format!("line {} is one this build does not know", self.number + 1))),
        }
    }
}

#[cfg(test)]
#[path = "keys_test.rs"]
mod tests;
