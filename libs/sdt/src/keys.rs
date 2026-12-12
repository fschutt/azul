//! The key files of azproxy: the owner's, and the proxy's. Both are small versioned texts, one `name
//! value` pair a line, read strictly: an unknown line, a repeated line, a version this build does not
//! know, or a suite it does not know is refused, never skipped. A key file names its suite by number, so
//! a later suite changes the file's `suite` line and nothing at a call site.
//!
//! The text is the owner's secret: a caller writes it to a file that only the owner can read (mode 0600)
//! and never puts it into an argument list or a log. [`OwnerKeys`] and [`BridgeKey`] wipe their bytes
//! when they are dropped and print nothing of them with `Debug`.

use std::fmt;

use azul_crypto::rng::Rng;
use zeroize::Zeroizing;

use crate::{
    error::{Result, SdtError},
    suite::{Suite, KEY_BYTES},
    text::{hex, unhex},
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
    /// New random keys under `suite`.
    ///
    /// # Errors
    ///
    /// `sdt-rng` when the random source fails.
    pub fn generate(suite: Suite, rng: &mut dyn Rng) -> Result<OwnerKeys> {
        Ok(OwnerKeys { suite, root: random_key(suite, rng)?, slot_secret: random_key(suite, rng)?, signing_seed: random_key(suite, rng)? })
    }

    /// The public key of the owner's slot.
    #[must_use]
    pub fn slot_public(&self) -> [u8; KEY_BYTES] {
        self.suite.slot_public(&self.slot_secret)
    }

    /// The public key that checks the owner's signatures.
    #[must_use]
    pub fn signer_public(&self) -> [u8; KEY_BYTES] {
        self.suite.signer_public(&self.signing_seed)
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
        Ok(OwnerKeys { suite, root, slot_secret, signing_seed })
    }
}

impl BridgeKey {
    /// A new random key under `suite`.
    ///
    /// # Errors
    ///
    /// `sdt-rng` when the random source fails.
    pub fn generate(suite: Suite, rng: &mut dyn Rng) -> Result<BridgeKey> {
        Ok(BridgeKey { suite, slot_secret: random_key(suite, rng)? })
    }

    /// The public key of the proxy's slot: what the owner needs to write a slot for it.
    #[must_use]
    pub fn slot_public(&self) -> [u8; KEY_BYTES] {
        self.suite.slot_public(&self.slot_secret)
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
        Ok(BridgeKey { suite, slot_secret })
    }
}

/// The public key of a slot as text, for a person and for a file that carries it (`BRIDGE_PUBLIC=`).
#[must_use]
pub fn public_text(public: &[u8; KEY_BYTES]) -> String {
    hex(public)
}

/// The public key from its text.
///
/// # Errors
///
/// `sdt-key-file` when the text is not 64 lower-case hexadecimal digits.
pub fn public_from_text(text: &str) -> Result<[u8; KEY_BYTES]> {
    unhex::<KEY_BYTES>(text.trim()).ok_or_else(|| SdtError::key("sdt-key-file", "a public key is 64 lower-case hexadecimal digits"))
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
