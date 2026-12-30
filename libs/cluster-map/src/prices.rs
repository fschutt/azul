//! The prices of an operator, as they reach a program that shows them: the signed lists and the rows of the map keys that signed them.
//! The program knows the root key, the cluster and the lowest generation that counts ([`PriceAnchor`]), from its build for Azlin and
//! from the operator's card for everybody else. So the operator replaces his map key and no app needs an update.
//!
//! ```text
//! the build or the card    g1:<name of the root key>:eu1
//! the answer               the row of map key 2 with the root's word, and list 7 signed by map key 2
//! kept by the app          g2:<name of map key 2>
//! ```
//!
//! What a signature covers is the caller's part (`azlin_contract::PriceLadder::canonical`), and so is the time. Here stands who may
//! sign. An app that has seen prices by map key 2 takes none by map key 1 any more ([`SignerSeen`]): whoever found the old key on a
//! disk that was thrown away sells nothing with it.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::keys::{issuer_in, key_trust, Issuer, KeyFault, KeyRow, MapTrust, NotSigned, Purpose};
use crate::names::MapKeyId;

/// The most bytes of all signed lists of one answer with the rows of their keys. The answer to `price_list` has the same limit.
pub const MAX_SIGNED_PRICES: usize = 1024 * 1024;
/// The most rows of map keys in one answer. Two are needed on the day on which a key is replaced.
pub const MAX_PRICE_SIGNERS: usize = 8;

/// One list as the operator signed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedList {
    /// The generation of the map key that signed it.
    pub key_gen: u32,
    /// Both signatures of suite 3, base64.
    pub sig: String,
    /// The list, `azlin_contract::PriceLadder` as JSON.
    pub body: String,
}

/// What an operator says about his prices: the body of the answer to `price_list`. A token server has the same bytes in the answer of
/// `GET /v1/tiers`, in base64.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedPrices {
    /// The rows of the map keys that signed `lists`, each one once.
    pub keys: Vec<KeyRow>,
    /// First the list that new customers buy from, then those that an announced change leads to.
    pub lists: Vec<SignedList>,
}

/// Bytes that hold no signed prices, or more of them than anybody reads.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct NoPrices(String);

impl SignedPrices {
    /// `lists`, and from `rows` only the keys that signed one of them.
    #[must_use]
    pub fn of(lists: Vec<SignedList>, rows: &[KeyRow]) -> SignedPrices {
        let signed = |row: &&KeyRow| lists.iter().any(|list| list.key_gen == row.gen);
        SignedPrices {
            keys: rows.iter().filter(signed).cloned().collect(),
            lists,
        }
    }

    /// # Errors
    /// More than [`MAX_SIGNED_PRICES`] bytes or [`MAX_PRICE_SIGNERS`] rows, which nobody would read.
    pub fn to_bytes(&self) -> Result<Vec<u8>, NoPrices> {
        let bytes = serde_json::to_vec(self).map_err(|e| NoPrices(e.to_string()))?;
        self.fits(bytes.len())?;
        Ok(bytes)
    }

    /// # Errors
    /// Too long, cut, or something else.
    pub fn from_bytes(bytes: &[u8]) -> Result<SignedPrices, NoPrices> {
        if bytes.len() > MAX_SIGNED_PRICES {
            return Err(too_long(bytes.len()));
        }
        let prices: SignedPrices =
            serde_json::from_slice(bytes).map_err(|e| NoPrices(format!("no signed prices: {e}")))?;
        prices.fits(bytes.len())?;
        Ok(prices)
    }

    fn fits(&self, bytes: usize) -> Result<(), NoPrices> {
        if bytes > MAX_SIGNED_PRICES {
            return Err(too_long(bytes));
        }
        if self.keys.len() > MAX_PRICE_SIGNERS {
            return Err(NoPrices(format!(
                "{} map keys for one answer, and {MAX_PRICE_SIGNERS} are read",
                self.keys.len()
            )));
        }
        Ok(())
    }
}

fn too_long(bytes: usize) -> NoPrices {
    NoPrices(format!(
        "signed prices of {bytes} bytes, and {MAX_SIGNED_PRICES} are read"
    ))
}

/// What an app knows about a seller before it asks him for prices: his root key, the cluster, and the lowest generation of a map key
/// that still counts. Written `g<N>:<name of the root key>:<name of the cluster>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriceAnchor {
    pub issuer: Issuer,
    /// A build or a card that was made after a theft names the generation that replaced the stolen key. So the thief gets nowhere, not
    /// even on a computer that has never seen a price.
    pub lowest: u32,
}

/// A text that is no [`PriceAnchor`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "who signs the prices is written as g<N>:<name of the root key>:<name of the cluster>, where map keys below generation N do not count"
)]
pub struct NotAnAnchor;

impl PriceAnchor {
    /// # Errors
    /// Any other text.
    pub fn parse(text: &str) -> Result<PriceAnchor, NotAnAnchor> {
        let (lowest, issuer) = numbered(text).ok_or(NotAnAnchor)?;
        Ok(PriceAnchor {
            issuer: issuer_in(issuer).ok_or(NotAnAnchor)?,
            lowest,
        })
    }
}

impl fmt::Display for PriceAnchor {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Issuer { root, cluster } = self.issuer;
        write!(out, "g{}:{root}:{cluster}", self.lowest)
    }
}

/// The number and the rest of `g<N>:<rest>`. A number is written in one way only: `g07` and `g+7` are none.
fn numbered(text: &str) -> Option<(u32, &str)> {
    let (number, rest) = text.trim().strip_prefix('g')?.split_once(':')?;
    let read: u32 = number.parse().ok()?;
    (read.to_string() == number).then_some((read, rest))
}

/// The map key by which an app was shown prices last, for one [`Issuer`]. The app keeps it where the seller cannot change it. Written
/// `g<N>:<name of the map key>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignerSeen {
    pub gen: u32,
    pub key: MapKeyId,
}

/// A text that is no [`SignerSeen`]. The app shows no price then: "never seen one" is another answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the map key that signed the last prices is written as g<N>:<name of the map key>")]
pub struct NotASigner;

impl SignerSeen {
    /// # Errors
    /// Any other text.
    pub fn parse(text: &str) -> Result<SignerSeen, NotASigner> {
        let (gen, key) = numbered(text).ok_or(NotASigner)?;
        Ok(SignerSeen {
            gen,
            key: MapKeyId::parse(key).map_err(|_| NotASigner)?,
        })
    }
}

impl fmt::Display for SignerSeen {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "g{}:{}", self.gen, self.key)
    }
}

/// Why a list is not the operator's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NotHisList {
    /// The answer brings no row of the key.
    #[error("map key {gen} signed them, and the answer does not bring that key")]
    NoRow { gen: u32 },
    /// The root key does not vouch for the key of this row.
    #[error("map key {gen} signed them: {why}")]
    NotVouched { gen: u32, why: KeyFault },
    /// The app has seen another key under this number before.
    #[error("map key {gen} signed them, and it is not the map key {gen} that was seen here before")]
    OtherKey { gen: u32 },
    /// Below the lowest number of the build or the card, or below a key whose prices were shown here, or a day after its successor.
    #[error("map key {gen} signed them, which was replaced")]
    Replaced { gen: u32 },
    #[error("the root key does not let map key {gen} sign prices")]
    NotItsUse { gen: u32 },
    #[error("the signature of map key {gen} does not hold")]
    BadSignature { gen: u32 },
}

/// The keys of one answer. Every list of the answer is checked with it, and only when all of them are right the caller keeps
/// [`Signers::seen`].
#[derive(Debug, Clone)]
pub struct Signers {
    trust: MapTrust,
    lowest: u32,
    before: Option<SignerSeen>,
    lowest_used: Option<SignerSeen>,
}

impl Signers {
    /// The keys in `rows`, for an app that starts from `anchor` and was shown prices by `before` last.
    #[must_use]
    pub fn new(anchor: &PriceAnchor, before: Option<SignerSeen>, rows: &[KeyRow]) -> Signers {
        Signers {
            trust: key_trust(Some(&anchor.issuer), &[], rows),
            lowest: before.map_or(anchor.lowest, |seen| seen.gen.max(anchor.lowest)),
            before,
            lowest_used: None,
        }
    }

    /// Whether the map key of generation `gen` signed `message`, a price list, and still signs at `now`.
    ///
    /// # Errors
    /// Why it does not count.
    pub fn check(
        &mut self,
        gen: u32,
        message: &[u8],
        signature: &str,
        now: i64,
    ) -> Result<(), NotHisList> {
        let Some(pin) = self.trust.pin(gen) else {
            let refused = self.trust.refused().iter().find(|row| row.gen == gen);
            return Err(match refused {
                Some(row) => NotHisList::NotVouched { gen, why: row.why },
                None => NotHisList::NoRow { gen },
            });
        };
        let signer = SignerSeen {
            gen,
            key: pin.key.map_key_id(),
        };
        if self
            .before
            .is_some_and(|before| before.gen == gen && before.key != signer.key)
        {
            return Err(NotHisList::OtherKey { gen });
        }
        if gen < self.lowest || !self.trust.accepts(gen, now) {
            return Err(NotHisList::Replaced { gen });
        }
        pin.verify(Purpose::Prices, message, signature)
            .map_err(|why| match why {
                NotSigned::NotItsUse => NotHisList::NotItsUse { gen },
                NotSigned::BadSignature => NotHisList::BadSignature { gen },
            })?;
        if self.lowest_used.is_none_or(|used| gen < used.gen) {
            self.lowest_used = Some(signer);
        }
        Ok(())
    }

    /// What to keep once the whole answer was right; `None` when no list was checked.
    ///
    /// It is the lowest generation that signed a list of this answer, never a lower one than before. Example: list 7 is signed by map
    /// key 1 and the announced list 8 by map key 2 already. Kept is 1, because with 2 the same answer would be refused a minute later.
    /// As soon as the operator has signed list 7 again, 2 is kept, and map key 1 is over on this computer.
    #[must_use]
    pub fn seen(&self) -> Option<SignerSeen> {
        self.lowest_used
    }
}

#[cfg(test)]
#[path = "prices_test.rs"]
mod tests;
