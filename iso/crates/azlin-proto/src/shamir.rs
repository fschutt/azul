//! Shamir's secret sharing over GF(256): the release key's 2-of-3 backup (KEYVAULT25 6.7). Each
//! byte of the secret is the constant term of its own random polynomial of degree `threshold - 1`;
//! share `x` holds every polynomial's value at `x`. Any `threshold` shares give the secret back by
//! Lagrange interpolation at 0; fewer give every secret with the same probability.
//!
//! Written here rather than taken from a crate: `sharks` draws its coefficients from 1..=255
//! (RUSTSEC-2024-0398), which leaks the secret when it is shared again and again, and a re-split
//! (a new phone, a lost share) shares the same key again. The field arithmetic is a few lines and
//! runs without tables or branches on secret data, so its time does not depend on the bytes.

use zeroize::{Zeroize, Zeroizing};

/// Multiplication in GF(2^8) modulo x^8 + x^4 + x^3 + x + 1 (the AES field), without branches or
/// table lookups on the operands.
pub fn gf_mul(a: u8, b: u8) -> u8 {
    let (mut a, mut b, mut p) = (a, b, 0u8);
    for _ in 0..8 {
        p ^= a & 0u8.wrapping_sub(b & 1);
        let carry = 0u8.wrapping_sub(a >> 7);
        a = (a << 1) ^ (0x1b & carry);
        b >>= 1;
    }
    p
}

/// The inverse in GF(2^8): a^254 (0 for 0, which never occurs: share indexes are distinct and
/// nonzero).
pub fn gf_inv(a: u8) -> u8 {
    let mut r = 1u8;
    let mut sq = a;
    for _ in 0..7 {
        sq = gf_mul(sq, sq);
        r = gf_mul(r, sq);
    }
    r
}

/// One share: its x coordinate (1..=255) and the secret's bytes as seen there.
#[derive(Clone, PartialEq, Eq)]
pub struct Share {
    pub x: u8,
    pub y: Vec<u8>,
}

impl std::fmt::Debug for Share {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // a share is secret material: never in a log
        write!(f, "Share {{ x: {}, {} bytes }}", self.x, self.y.len())
    }
}

impl Drop for Share {
    fn drop(&mut self) {
        self.y.zeroize();
    }
}

/// Splits `secret` into `n` shares of which any `threshold` rebuild it. `random` gives fresh,
/// uniform bytes (all 256 values, zero included) for the coefficients; a new split draws new
/// ones, so two splits of the same secret share nothing but the secret.
pub fn split(
    secret: &[u8],
    threshold: u8,
    n: u8,
    mut random: impl FnMut(&mut [u8]),
) -> Result<Vec<Share>, String> {
    if threshold < 2 || threshold > n {
        return Err(format!(
            "{threshold} of {n}: the threshold is at least 2 and at most the share count"
        ));
    }
    if secret.is_empty() {
        return Err("nothing to split".into());
    }
    let degree = usize::from(threshold - 1);
    // coefficient j of byte i's polynomial at coeffs[i * degree + j - 1]
    let mut coeffs = Zeroizing::new(vec![0u8; secret.len() * degree]);
    random(&mut coeffs);
    let mut shares = Vec::with_capacity(usize::from(n));
    for x in 1..=n {
        let mut y = vec![0u8; secret.len()];
        for (i, s) in secret.iter().enumerate() {
            // Horner: ((c_d x + c_{d-1}) x + ...) x + s
            let mut acc = 0u8;
            for j in (0..degree).rev() {
                acc = gf_mul(acc, x) ^ coeffs[i * degree + j];
            }
            y[i] = gf_mul(acc, x) ^ s;
        }
        shares.push(Share { x, y });
    }
    Ok(shares)
}

/// The secret from `shares` (at least the threshold of the split, each x once, all the same
/// length). With fewer than the threshold the result is a wrong secret: the caller checks it
/// against what it must be (the release key's public half).
pub fn combine(shares: &[&Share]) -> Result<Zeroizing<Vec<u8>>, String> {
    check_shares(shares)?;
    Ok(interpolate(shares, 0))
}

/// The share at `x` of the split `shares` come from (at least its threshold of them, as for
/// [`combine`]): the same polynomials' values at `x`, so it rebuilds the secret with any share of
/// that split. A new phone's share A is made this way from B and C: a new split would leave the
/// shares already kept on a polynomial no longer in use, so that only B and C rebuilt the key.
pub fn share_at(shares: &[&Share], x: u8) -> Result<Share, String> {
    if x == 0 {
        return Err("share 0 is the secret itself".into());
    }
    check_shares(shares)?;
    let y = interpolate(shares, x);
    Ok(Share { x, y: y.to_vec() })
}

/// At least two shares, each x once and nonzero, all the same length.
fn check_shares(shares: &[&Share]) -> Result<(), String> {
    let first = shares.first().ok_or("no shares")?;
    if shares.len() < 2 {
        return Err("one share rebuilds nothing".into());
    }
    for (i, s) in shares.iter().enumerate() {
        if s.x == 0 || s.y.len() != first.y.len() {
            return Err("shares of different splits".into());
        }
        if shares[..i].iter().any(|o| o.x == s.x) {
            return Err(format!("share {} given twice", s.x));
        }
    }
    Ok(())
}

/// The polynomials through `shares` at `at` (0: the secret), by Lagrange interpolation.
fn interpolate(shares: &[&Share], at: u8) -> Zeroizing<Vec<u8>> {
    let len = shares.first().map_or(0, |s| s.y.len());
    let mut out = Zeroizing::new(vec![0u8; len]);
    for (i, si) in shares.iter().enumerate() {
        // the Lagrange basis at `at`: prod over j != i of (at - x_j) / (x_i - x_j), and minus
        // is xor
        let mut num = 1u8;
        let mut den = 1u8;
        for (j, sj) in shares.iter().enumerate() {
            if i != j {
                num = gf_mul(num, at ^ sj.x);
                den = gf_mul(den, sj.x ^ si.x);
            }
        }
        let l = gf_mul(num, gf_inv(den));
        for (b, y) in out.iter_mut().zip(si.y.iter()) {
            *b ^= gf_mul(*y, l);
        }
    }
    out
}

/// A share as text, for a sealed file (share B) or a printed sheet (share C):
/// `azlin-share-v1 <key id> <x>/<n> <threshold> <hex> <check>`, the check the first 8 hex digits
/// of the SHA-256 of what comes before it, so a mistyped share is caught before it is combined.
pub fn encode(key_id: &str, share: &Share, n: u8, threshold: u8) -> Zeroizing<String> {
    let body = Zeroizing::new(format!(
        "azlin-share-v1 {key_id} {}/{n} {threshold} {}",
        share.x,
        crate::hex(&share.y)
    ));
    let check = &crate::hex(&crate::sha256(body.as_bytes()))[..8];
    Zeroizing::new(format!("{} {check}", body.as_str()))
}

/// A share's text back: `(key id, share, n, threshold)`. Spaces and line breaks inside the hex,
/// as a printed sheet groups it, are allowed.
pub fn decode(text: &str) -> Result<(String, Share, u8, u8), String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.first() != Some(&"azlin-share-v1") || words.len() < 6 {
        return Err("not an azlin-share-v1 share".into());
    }
    let (key_id, xn, threshold) = (words[1], words[2], words[3]);
    let check = words[words.len() - 1];
    let hex: String = words[4..words.len() - 1].concat();
    let body = Zeroizing::new(format!("azlin-share-v1 {key_id} {xn} {threshold} {hex}"));
    if &crate::hex(&crate::sha256(body.as_bytes()))[..8] != check {
        return Err(
            "the share's check digits do not match: a typing error, or another share".into(),
        );
    }
    let (x, n) = xn.split_once('/').ok_or("<x>/<n>")?;
    let x: u8 = x.parse().map_err(|_| "x")?;
    let n: u8 = n.parse().map_err(|_| "n")?;
    let threshold: u8 = threshold.parse().map_err(|_| "threshold")?;
    let y = crate::hex_decode(&hex).ok_or("the share's bytes are not hex")?;
    if x == 0 || x > n {
        return Err(format!("share {x} of {n}"));
    }
    Ok((key_id.to_string(), Share { x, y }, n, threshold))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A deterministic stand-in for the system's randomness: SHA-256 of a running counter. (A
    /// byte-wide linear congruence repeats after 32 bytes, so two 32-byte splits drew the same
    /// coefficients.)
    fn counter_random(seed: u8) -> impl FnMut(&mut [u8]) {
        let mut n: u64 = u64::from(seed) << 32;
        move |buf: &mut [u8]| {
            for chunk in buf.chunks_mut(32) {
                n += 1;
                let block = crate::sha256(&n.to_le_bytes());
                chunk.copy_from_slice(&block[..chunk.len()]);
            }
        }
    }

    /// Known answers of the AES field (FIPS-197 4.2: {57} x {83} = {c1}, {57} x {13} = {fe}).
    #[test]
    fn the_field_multiplies_as_fips_197_says() {
        assert_eq!(gf_mul(0x57, 0x83), 0xc1);
        assert_eq!(gf_mul(0x57, 0x13), 0xfe);
        assert_eq!(gf_mul(0x57, 0x02), 0xae);
        assert_eq!(gf_mul(0, 0xff), 0);
        for a in 1..=255u8 {
            assert_eq!(gf_mul(a, gf_inv(a)), 1, "{a}");
            assert_eq!(gf_mul(a, 1), a);
        }
    }

    /// A known-answer split: with the coefficient 0x02 for the secret byte 0x53, shares 1, 2, 3
    /// are 0x53^0x02, 0x53^0x04, 0x53^0x06.
    #[test]
    fn a_known_split_gives_known_shares() {
        let shares = split(&[0x53], 2, 3, |b: &mut [u8]| b.fill(0x02)).unwrap();
        let ys: Vec<u8> = shares.iter().map(|s| s.y[0]).collect();
        assert_eq!(ys, [0x51, 0x57, 0x55]);
        assert_eq!(
            combine(&[&shares[0], &shares[2]]).unwrap().as_slice(),
            [0x53]
        );
    }

    #[test]
    fn every_two_of_three_shares_rebuild_the_seed() {
        let seed: Vec<u8> = (0..32u8)
            .map(|i| i.wrapping_mul(97).wrapping_add(13))
            .collect();
        let shares = split(&seed, 2, 3, counter_random(5)).unwrap();
        for (a, b) in [(0, 1), (0, 2), (1, 2), (1, 0), (2, 0), (2, 1)] {
            assert_eq!(
                combine(&[&shares[a], &shares[b]]).unwrap().as_slice(),
                seed.as_slice(),
                "{a} {b}"
            );
        }
        assert_eq!(
            combine(&[&shares[0], &shares[1], &shares[2]])
                .unwrap()
                .as_slice(),
            seed.as_slice()
        );
    }

    /// One share alone says nothing about the seed: every byte value of the secret is consistent
    /// with it under exactly one coefficient, so each of the 256 secrets is equally likely.
    #[test]
    fn one_release_share_alone_reconstructs_nothing() {
        let shares = split(&[0x00], 2, 3, |b: &mut [u8]| b.fill(0x9a)).unwrap();
        assert!(combine(&[&shares[0]]).is_err());
        let y = shares[1].y[0]; // x = 2
        let mut secrets_seen = [0u32; 256];
        for c in 0..=255u8 {
            // the secret that coefficient c would make share 2 show y
            let s = y ^ gf_mul(c, 2);
            secrets_seen[usize::from(s)] += 1;
        }
        assert!(
            secrets_seen.iter().all(|n| *n == 1),
            "each secret exactly once"
        );
        // and the zero coefficient is drawn too (the sharks bias left it out)
        let zero = split(&[0x42], 2, 3, |b: &mut [u8]| b.fill(0)).unwrap();
        assert!(zero.iter().all(|s| s.y[0] == 0x42));
    }

    #[test]
    fn a_second_split_of_the_same_seed_draws_fresh_coefficients() {
        let seed = [7u8; 32];
        let mut fresh = counter_random(1);
        let a = split(&seed, 2, 3, &mut fresh).unwrap();
        let b = split(&seed, 2, 3, &mut fresh).unwrap();
        assert_ne!(a[0].y, b[0].y, "new shares, not the old ones again");
        // mixing shares of two splits gives a wrong seed
        assert_ne!(
            combine(&[&a[0], &b[1]]).unwrap().as_slice(),
            seed.as_slice()
        );
        assert_eq!(
            combine(&[&b[0], &b[1]]).unwrap().as_slice(),
            seed.as_slice()
        );
    }

    #[test]
    fn a_share_reads_back_and_a_mistyped_one_is_caught() {
        let shares = split(&[1, 2, 3, 4], 2, 3, counter_random(9)).unwrap();
        let text = encode("5c1e0a77", &shares[1], 3, 2);
        assert!(text.starts_with("azlin-share-v1 5c1e0a77 2/3 2 "));
        let (kid, back, n, t) = decode(&text).unwrap();
        assert_eq!(
            (kid.as_str(), back.clone(), n, t),
            ("5c1e0a77", shares[1].clone(), 3, 2)
        );
        // a sheet groups the hex in blocks over lines
        let words: Vec<&str> = text.split(' ').collect();
        let hex = words[4];
        let grouped = format!(
            "{} {} {}\n{} {}",
            words[0..4].join(" "),
            &hex[..4],
            &hex[4..],
            "",
            words[5]
        );
        assert_eq!(decode(&grouped).unwrap().1, shares[1]);
        let typo = text.replacen("2/3", "3/3", 1);
        assert!(decode(&typo).is_err());
        assert!(
            !format!("{:?}", shares[0]).contains(&crate::hex(&shares[0].y)),
            "never in a log"
        );
    }

    /// TESTREVIEW27 (relkey.rs:729): share A made from B and C lies on their polynomials, so it
    /// rebuilds the seed with either; a fresh split's A would not.
    #[test]
    fn a_share_made_from_two_others_is_the_splits_own() {
        let seed: Vec<u8> = (0..32u8).map(|i| i.wrapping_mul(31) ^ 0x5a).collect();
        let shares = split(&seed, 2, 3, counter_random(3)).unwrap();
        let a = share_at(&[&shares[1], &shares[2]], 1).unwrap();
        assert_eq!(a, shares[0], "the split's own share 1");
        for other in [&shares[1], &shares[2]] {
            assert_eq!(combine(&[&a, other]).unwrap().as_slice(), seed.as_slice());
        }
        // from A and C, B comes back the same way
        assert_eq!(share_at(&[&a, &shares[2]], 2).unwrap(), shares[1]);
        assert!(share_at(&[&shares[1], &shares[2]], 0).is_err());
        assert!(
            share_at(&[&shares[1]], 1).is_err(),
            "one share gives no other"
        );
    }

    #[test]
    fn a_split_needs_a_threshold_of_two_or_more_and_no_more_than_the_shares() {
        assert!(split(&[1], 1, 3, counter_random(0)).is_err());
        assert!(split(&[1], 4, 3, counter_random(0)).is_err());
        assert!(split(&[], 2, 3, counter_random(0)).is_err());
        let s = split(&[1], 2, 3, counter_random(0)).unwrap();
        assert!(combine(&[&s[0], &s[0]]).is_err(), "the same share twice");
    }
}
