//! The payments key as three texts, any two of which give it back.
//!
//! The payments key signs what a customer has paid for. It lies on the machine of the payments service. When that machine is lost, two of
//! the three shares (the phone, a file in the safe, a sheet at another place) give the same key back, so the map stays as it is and no
//! customer loses a paid month. One share alone says nothing about the key.
//!
//! **New shares do not end old ones.** Two shares of an older set still give the key back. Whoever has lost two shares needs a new key and
//! a map that ends the old one ([`crate::identity`]).

use azlin_proto::placement::names::SignerId;
use azlin_proto::placement::sign::PublicKeys;
use azlin_proto::shamir;
use azul_crypto::registry::SUITE_STRONG_1024;
use azul_crypto::sig::SigningKeys;
use azul_crypto::Rng;
use zeroize::Zeroizing;

use crate::kit::public_of;

const NEEDED: u8 = 2;
const MADE: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ShareError {
    #[error("it takes two shares to get the key back")]
    TooFew,
    /// Counted from 1, in the order in which they were given.
    #[error("share {nr} has a typing error, or is no share of a payments key")]
    Mistyped { nr: usize },
    #[error("share {nr} is given twice")]
    Twice { nr: usize },
    #[error("share {nr} is of another key than the one that the map names")]
    OtherKey { nr: usize },
    /// Each of them is right, and they do not belong together.
    #[error("these shares are of two different sets and do not give the key back: take two that were made on the same day")]
    TwoSets,
    #[error("the shares could not be made")]
    NotMade,
}

/// One share as text. It is wiped when it goes, and `{:?}` does not show it.
pub struct ShareText(Zeroizing<String>);

impl ShareText {
    /// The text for the sheet, the file or the phone.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for ShareText {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("ShareText(..)")
    }
}

/// Three shares of `key`. Before they are handed out, every two of them have given the key back once.
///
/// # Errors
/// The random source fails, or two shares do not give the key back.
pub fn split(key: &SigningKeys, rng: &mut dyn Rng) -> Result<[ShareText; 3], ShareError> {
    let public = public_of(key).map_err(|_| ShareError::NotMade)?;
    let name = public.signer_id().to_string();
    let mut drawn = Ok(());
    let made = shamir::split(&key.to_bytes(), NEEDED, MADE, |out| {
        if drawn.is_ok() {
            drawn = rng.fill(out);
        }
    });
    // without random bytes each share would be the key itself
    drawn.map_err(|_| ShareError::NotMade)?;
    let made = made.map_err(|_| ShareError::NotMade)?;
    let texts: Vec<ShareText> = made
        .iter()
        .map(|share| ShareText(shamir::encode(&name, share, MADE, NEEDED)))
        .collect();
    let texts: [ShareText; 3] = texts.try_into().map_err(|_| ShareError::NotMade)?;
    let [a, b, c] = &texts;
    for (one, other) in [(a, b), (a, c), (b, c)] {
        combine(&[one.expose(), other.expose()], &public).map_err(|_| ShareError::NotMade)?;
    }
    Ok(texts)
}

/// The payments key out of two or three shares. `expected` is the key that the signed map names: only that one comes back.
///
/// # Errors
/// Which share is wrong, or that they do not belong together. A wrong key is never returned.
pub fn combine(shares: &[&str], expected: &PublicKeys) -> Result<SigningKeys, ShareError> {
    let name = expected.signer_id();
    let mut read: Vec<shamir::Share> = Vec::new();
    for (at, text) in shares.iter().enumerate() {
        let nr = at + 1;
        let (of, share, made, needed) =
            shamir::decode(text).map_err(|_| ShareError::Mistyped { nr })?;
        let of = SignerId::parse(&of).map_err(|_| ShareError::Mistyped { nr })?;
        if (made, needed) != (MADE, NEEDED) {
            return Err(ShareError::Mistyped { nr });
        }
        if of != name {
            return Err(ShareError::OtherKey { nr });
        }
        if read.iter().any(|before| before.x == share.x) {
            return Err(ShareError::Twice { nr });
        }
        read.push(share);
    }
    if read.len() < usize::from(NEEDED) {
        return Err(ShareError::TooFew);
    }
    let given: Vec<&shamir::Share> = read.iter().collect();
    let secret = shamir::combine(&given).map_err(|_| ShareError::TwoSets)?;
    let key =
        SigningKeys::from_bytes(SUITE_STRONG_1024, &secret).map_err(|_| ShareError::TwoSets)?;
    if public_of(&key).is_ok_and(|public| public == *expected) {
        Ok(key)
    } else {
        Err(ShareError::TwoSets)
    }
}

#[cfg(test)]
#[path = "shares_test.rs"]
mod tests;
