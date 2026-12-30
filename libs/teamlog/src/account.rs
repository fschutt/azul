//! The number of an account (planning/architecture.md section 5.9, the first entry of the log).
//!
//! Example: somebody knows the number of the account that Anna is about to open, and sends its first entry
//! before she does. With a number that is only drawn he would be its owner. So the number is a hash over the
//! key of the first device and 16 random bytes. The first entry shows both, and whoever takes a first entry
//! computes the number again: another key gives another number.

use core::fmt;

use azlin_regbase::SignerPublic;
use azlin_seams::{hash48, AccountId, Entropy, EntropyError};

/// The domain of the hash that a number of an account is made from.
///
/// Implements planning/architecture.md section 2.5 (each hash has a domain of its own).
///
/// Caller: `account_number`.
pub const ACCOUNT_DOMAIN: &str = "azlin-account-v1";

/// The 16 random bytes in the first entry of an account. They are public.
///
/// Implements planning/architecture.md section 5.9.
///
/// Caller: `Op::Genesis`, `account_number`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AccountRandom([u8; AccountRandom::LEN]);

impl AccountRandom {
    /// The number of bytes.
    pub const LEN: usize = 16;

    /// These bytes.
    pub const fn from_bytes(bytes: [u8; AccountRandom::LEN]) -> AccountRandom {
        AccountRandom(bytes)
    }

    /// The bytes.
    pub const fn as_bytes(&self) -> &[u8; AccountRandom::LEN] {
        &self.0
    }

    /// Draws new ones.
    ///
    /// # Errors
    ///
    /// The source of random bytes gave none.
    pub fn draw(ent: &mut dyn Entropy) -> Result<AccountRandom, EntropyError> {
        let mut bytes = [0; AccountRandom::LEN];
        ent.fill(&mut bytes)?;
        Ok(AccountRandom(bytes))
    }
}

impl fmt::Debug for AccountRandom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AccountRandom(")?;
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))?;
        f.write_str(")")
    }
}

/// The number of the account whose first entry this device signs: the first 16 bytes of SHA-384 over
/// [`ACCOUNT_DOMAIN`], the key of the device (its suite in two bytes, then its public keys) and `random`.
///
/// 16 bytes are enough: they have to hold only from the moment in which the number is drawn to the first
/// entry. From then on the hash of the first entry is what everybody remembers of the account.
///
/// Implements planning/architecture.md section 5.9 (`genesis`).
///
/// Caller: `admit` (every node and every device that takes a first entry), the device that opens an account.
pub fn account_number(first_device: &SignerPublic, random: &AccountRandom) -> AccountId {
    let hash = hash48(
        ACCOUNT_DOMAIN,
        &[&first_device.to_bytes(), random.as_bytes()],
    );
    let mut number = [0; AccountId::LEN];
    for (to, from) in number.iter_mut().zip(hash.as_bytes()) {
        *to = *from;
    }
    AccountId::from_bytes(number)
}
