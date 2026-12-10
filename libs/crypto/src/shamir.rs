//! Shamir's secret sharing over GF(256): a secret split into `count` shares of which any
//! `threshold` give it back, and fewer say nothing about it.
//!
//! Each byte of the secret is the constant term of its own random polynomial of degree
//! `threshold - 1`. A share is the polynomials' values at its index `x` (1 to 255; index 0 would
//! be the secret itself). The wire form of a share is the `x` byte and then the `y` bytes, one for
//! each byte of the secret.
//!
//! The field is the AES one (FIPS-197 section 4, the polynomial `x^8 + x^4 + x^3 + x + 1`,
//! `0x11B`). Products are made bit by bit with masks and inverses as `a^254`: no table is indexed
//! by a secret and no branch depends on one.
//!
//! The coefficients are ONE draw from the [`Rng`]: `threshold - 1` bytes for each byte of the
//! secret in turn, the lowest power first. This is the layout of `azlin-storage` `crypto/shamir.rs`
//! and of `azlin-keys` `recovery/shamir.rs`, so one known answer holds for all three. The two older
//! copies move onto this module later (ledger row of the crypto audit).
//!
//! [`combine`] does not know the threshold. Fewer shares than the threshold give other bytes, not
//! an error. The caller checks the result against something it knows (a key id, an AEAD tag).
//!
//! Limits: a secret has at most [`MAX_SECRET_BYTES`] bytes, a split has 2 to [`MAX_SHARES`] shares,
//! and a wrong value is an error that names the field. Nothing panics.

use core::fmt;

use zeroize::Zeroizing;

use crate::ct::ct_eq;
use crate::error::CryptoError;
use crate::limits::cap;
use crate::rng::Rng;

/// The most shares of one split: the index is a byte other than 0.
pub const MAX_SHARES: u8 = 255;

/// The smallest threshold: one share alone would be the secret.
pub const MIN_THRESHOLD: u8 = 2;

/// The longest secret one split takes, in bytes.
pub const MAX_SECRET_BYTES: usize = 4096;

/// One share: its index `x` and the polynomials' values there. Wiped when dropped. It prints its
/// index and length, never its bytes.
pub struct Share {
    /// The index, 1 to 255.
    pub x: u8,
    /// One byte for each byte of the secret.
    pub y: Zeroizing<Vec<u8>>,
}

impl fmt::Debug for Share {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Share(x = {}, {} bytes)", self.x, self.y.len())
    }
}

impl PartialEq for Share {
    fn eq(&self, other: &Self) -> bool {
        self.x == other.x && ct_eq(&self.y, &other.y)
    }
}

impl Eq for Share {}

impl Share {
    /// A second owner of the same share. The only way to copy one.
    #[must_use]
    pub fn duplicate(&self) -> Share {
        Share { x: self.x, y: Zeroizing::new(self.y.to_vec()) }
    }

    /// The wire form: the `x` byte, then the `y` bytes.
    #[must_use]
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::<u8>::with_capacity(1 + self.y.len()));
        out.push(self.x);
        out.extend_from_slice(&self.y);
        out
    }

    /// Reads the wire form.
    ///
    /// # Errors
    ///
    /// `Malformed("shamir-share-length")` for no `y` byte, `Malformed("shamir-share-index")` for
    /// index 0, `TooLarge` over [`MAX_SECRET_BYTES`] plus the index byte.
    pub fn from_bytes(bytes: &[u8]) -> Result<Share, CryptoError> {
        cap("shamir-share", bytes.len(), MAX_SECRET_BYTES + 1)?;
        let (x, y) = bytes.split_first().ok_or(CryptoError::Malformed("shamir-share-length"))?;
        if y.is_empty() {
            return Err(CryptoError::Malformed("shamir-share-length"));
        }
        if *x == 0 {
            return Err(CryptoError::Malformed("shamir-share-index"));
        }
        Ok(Share { x: *x, y: Zeroizing::new(y.to_vec()) })
    }
}

/// The product of `a` and `b` in GF(256) (the AES polynomial), without a branch on either.
#[must_use]
pub fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut product = 0u8;
    for _ in 0..8 {
        product ^= a & 0u8.wrapping_sub(b & 1);
        let carry = 0u8.wrapping_sub(a >> 7);
        a = (a << 1) ^ (0x1B & carry);
        b >>= 1;
    }
    product
}

/// The inverse of `a` in GF(256): `a^254` (0 for 0). Square and multiply over a public exponent.
#[must_use]
pub fn gf_inv(a: u8) -> u8 {
    let mut result = 1u8;
    let mut power = a;
    for bit in 0..8u32 {
        if (254u32 >> bit) & 1 == 1 {
            result = gf_mul(result, power);
        }
        power = gf_mul(power, power);
    }
    result
}

fn check_split(threshold: u8, count: u8) -> Result<(), CryptoError> {
    if count < MIN_THRESHOLD {
        return Err(CryptoError::CostOutOfRange {
            what: "shamir-count",
            value: u64::from(count),
            min: u64::from(MIN_THRESHOLD),
            max: u64::from(MAX_SHARES),
        });
    }
    if !(MIN_THRESHOLD..=count).contains(&threshold) {
        return Err(CryptoError::CostOutOfRange {
            what: "shamir-threshold",
            value: u64::from(threshold),
            min: u64::from(MIN_THRESHOLD),
            max: u64::from(count),
        });
    }
    Ok(())
}

/// Splits `secret` into `count` shares of which any `threshold` give it back. The shares are at
/// `x = 1, 2, ... count`. The coefficients are one draw of `secret.len() * (threshold - 1)` bytes
/// from `rng`; when the draw fails no share exists.
///
/// # Errors
///
/// `CostOutOfRange` naming `shamir-count` (under 2) or `shamir-threshold` (under 2 or over the
/// count), `Malformed("shamir-secret-empty")`, `TooLarge` over [`MAX_SECRET_BYTES`], `Rng`.
pub fn split(secret: &[u8], threshold: u8, count: u8, rng: &mut dyn Rng) -> Result<Vec<Share>, CryptoError> {
    check_split(threshold, count)?;
    if secret.is_empty() {
        return Err(CryptoError::Malformed("shamir-secret-empty"));
    }
    cap("shamir-secret", secret.len(), MAX_SECRET_BYTES)?;
    let degree = usize::from(threshold - 1);
    let mut coefficients = Zeroizing::new(vec![0u8; secret.len() * degree]);
    rng.fill(&mut coefficients)?;
    let mut shares = Vec::with_capacity(usize::from(count));
    for x in 1..=count {
        let mut y = Zeroizing::new(Vec::<u8>::with_capacity(secret.len()));
        for (constant, own) in secret.iter().zip(coefficients.chunks_exact(degree)) {
            // Horner's rule from the highest power down to the first, then one more factor x.
            let tail = own.iter().rev().fold(0u8, |acc, &c| gf_mul(acc, x) ^ c);
            y.push(gf_mul(tail, x) ^ *constant);
        }
        shares.push(Share { x, y });
    }
    Ok(shares)
}

/// The secret of `shares` (at least the split's threshold of them, all of one split): Lagrange's
/// interpolation at 0 over every share given. Fewer shares than the threshold give other bytes.
///
/// # Errors
///
/// `Malformed` for no share (`shamir-no-share`), a share at index 0 (`shamir-share-index`), two
/// shares at one index (`shamir-share-repeated`) or shares of different lengths
/// (`shamir-share-length`); `TooLarge` for more than [`MAX_SHARES`] shares or a share over
/// [`MAX_SECRET_BYTES`].
pub fn combine(shares: &[Share]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    let Some(first) = shares.first() else {
        return Err(CryptoError::Malformed("shamir-no-share"));
    };
    cap("shamir-shares", shares.len(), usize::from(MAX_SHARES))?;
    let len = first.y.len();
    if len == 0 {
        return Err(CryptoError::Malformed("shamir-share-length"));
    }
    cap("shamir-share", len, MAX_SECRET_BYTES)?;
    for (i, share) in shares.iter().enumerate() {
        if share.x == 0 {
            return Err(CryptoError::Malformed("shamir-share-index"));
        }
        if share.y.len() != len {
            return Err(CryptoError::Malformed("shamir-share-length"));
        }
        if shares.iter().take(i).any(|other| other.x == share.x) {
            return Err(CryptoError::Malformed("shamir-share-repeated"));
        }
    }
    let mut secret = Zeroizing::new(vec![0u8; len]);
    for share in shares {
        // The Lagrange basis polynomial of this share at 0: the product of x_j / (x_i + x_j).
        let (numerator, denominator) = shares
            .iter()
            .filter(|other| other.x != share.x)
            .fold((1u8, 1u8), |(n, d), other| (gf_mul(n, other.x), gf_mul(d, share.x ^ other.x)));
        let weight = gf_mul(numerator, gf_inv(denominator));
        for (out, &y) in secret.iter_mut().zip(share.y.iter()) {
            *out ^= gf_mul(y, weight);
        }
    }
    Ok(secret)
}

#[cfg(test)]
#[path = "shamir_test.rs"]
mod shamir_test;
