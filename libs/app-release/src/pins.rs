//! What a build believes without asking anybody: the SHA-384 of the root key, with the number of that key and its suite.
//!
//! ```text
//! 1:3:<96 hex digits>
//! ```
//!
//! The digits are the SHA-384 of the public key bundle as bytes, so they can be checked with any tool:
//! `xxd -r -p root.hex | shasum -a 384`. A build may hold two of them, the root of today and the next one.

use azul_crypto::{hash::sha384, ids::SuiteId, sig::VerifyKeys};

use crate::text;

/// One root key that a build believes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RootPin {
    /// Which root it is: 1 for the first, one more for each that follows.
    pub number: u64,
    /// The suite of its signatures.
    pub suite: u16,
    /// The SHA-384 of the public key bundle.
    pub sha384: [u8; 48],
}

impl RootPin {
    /// Reads `number:suite:digits`.
    ///
    /// # Errors
    ///
    /// Why the text is no pin.
    pub fn parse(entry: &str) -> Result<RootPin, String> {
        let wrong =
            || format!("{entry:?} is no root key: it is number:suite:SHA-384 of the public key");
        let mut parts = entry.split(':');
        let (Some(number), Some(suite), Some(digits), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(wrong());
        };
        let number = text::number(number).filter(|n| *n > 0).ok_or_else(wrong)?;
        let suite = text::number(suite)
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or_else(wrong)?;
        let sha384 = text::sha384_from_hex(digits).ok_or_else(wrong)?;
        Ok(RootPin {
            number,
            suite,
            sha384,
        })
    }

    /// The pin of the public key `keys` as root number `number`.
    #[must_use]
    pub fn of(number: u64, keys: &VerifyKeys) -> RootPin {
        RootPin {
            number,
            suite: keys.suite.0,
            sha384: sha384(&keys.to_bytes()),
        }
    }

    /// Whether `keys` is the key that this pin names.
    #[must_use]
    pub fn is(&self, keys: &VerifyKeys) -> bool {
        SuiteId(self.suite) == keys.suite && sha384(&keys.to_bytes()) == self.sha384
    }
}

impl std::fmt::Display for RootPin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}:{}:{}",
            self.number,
            self.suite,
            text::hex(&self.sha384)
        )
    }
}

/// Everything a build brings with it: its root keys, and the lowest number of a release key that it still takes.
///
/// There is no empty value. A build without a root key has no `Trust`, and what needs one cannot be called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trust {
    pins: Vec<RootPin>,
    key_floor: u64,
}

impl Trust {
    /// Reads one or more pins, separated by commas or white space. A wrong entry spoils the whole list: a slip in the second key must
    /// not leave the first one standing alone.
    ///
    /// # Errors
    ///
    /// An empty list, an entry that is no pin, two entries with one number.
    pub fn parse(list: &str, key_floor: u64) -> Result<Trust, String> {
        let pins = list
            .split([',', ' ', '\t', '\r', '\n'])
            .filter(|entry| !entry.is_empty())
            .map(RootPin::parse)
            .collect::<Result<Vec<_>, _>>()?;
        if pins.is_empty() {
            return Err(String::from("there is no root key in it"));
        }
        for (i, pin) in pins.iter().enumerate() {
            if pins[..i].iter().any(|other| other.number == pin.number) {
                return Err(format!("root key {} is in the list twice", pin.number));
            }
        }
        Ok(Trust { pins, key_floor })
    }

    /// The root keys.
    #[must_use]
    pub fn pins(&self) -> &[RootPin] {
        &self.pins
    }

    /// The lowest number of a release key that counts for this build.
    #[must_use]
    pub const fn key_floor(&self) -> u64 {
        self.key_floor
    }
}

#[cfg(test)]
#[path = "pins_test.rs"]
mod tests;
