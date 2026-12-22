//! The two finite fields of a QR code's error correction: GF(2^4) for its format, GF(2^8) for its data.

use core::ops::{Add, Div, Mul};

/// An element of GF(2^`BITS`) with the reducing polynomial `POLY`. 2 generates every element but 0 in both fields here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gf<const BITS: u32, const POLY: u16>(pub u8);

/// With x^4 + x + 1.
pub type Gf16 = Gf<4, 0b1_0011>;
/// With x^8 + x^4 + x^3 + x^2 + 1.
pub type Gf256 = Gf<8, 0b1_0001_1101>;

impl<const BITS: u32, const POLY: u16> Gf<BITS, POLY> {
    pub const ZERO: Self = Self(0);
    pub const ONE: Self = Self(1);
    pub const GENERATOR: Self = Self(2);

    pub fn pow(self, mut exponent: usize) -> Self {
        let (mut base, mut result) = (self, Self::ONE);
        while exponent > 0 {
            if exponent & 1 == 1 {
                result = result * base;
            }
            base = base * base;
            exponent >>= 1;
        }
        result
    }
}

impl<const BITS: u32, const POLY: u16> Add for Gf<BITS, POLY> {
    type Output = Self;

    #[allow(clippy::suspicious_arithmetic_impl)] // adding is xor in a field of characteristic 2
    fn add(self, other: Self) -> Self {
        Self(self.0 ^ other.0)
    }
}

impl<const BITS: u32, const POLY: u16> Mul for Gf<BITS, POLY> {
    type Output = Self;

    fn mul(self, other: Self) -> Self {
        let (mut a, mut product) = (u16::from(self.0), 0_u16);
        for bit in 0..BITS {
            if other.0 >> bit & 1 == 1 {
                product ^= a;
            }
            a <<= 1;
            if a >> BITS & 1 == 1 {
                a ^= POLY;
            }
        }
        Self(product.to_le_bytes()[0])
    }
}

impl<const BITS: u32, const POLY: u16> Div for Gf<BITS, POLY> {
    type Output = Self;

    /// By 0 it is 0: nobody divides by it, and it must not end the program.
    #[allow(clippy::suspicious_arithmetic_impl)] // x^(2^n - 2) is the inverse of x
    fn div(self, other: Self) -> Self {
        self * other.pow((1 << BITS) - 2)
    }
}

#[cfg(test)]
mod tests {
    use super::{Gf, Gf16, Gf256};

    fn is_a_field<const BITS: u32, const POLY: u16>() {
        let all = || (0..1_u16 << BITS).map(|v| Gf::<BITS, POLY>(v.to_le_bytes()[0]));
        for a in all().skip(1) {
            assert_eq!(all().skip(1).filter(|b| a * *b == Gf::ONE).count(), 1, "{a:?} has one inverse");
            assert_eq!(Gf::ONE / a * a, Gf::ONE);
            assert_eq!(a * Gf::ZERO, Gf::ZERO);
        }
        let mut seen: Vec<u8> = (0..(1_usize << BITS) - 1).map(|i| Gf::<BITS, POLY>::GENERATOR.pow(i).0).collect();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), (1 << BITS) - 1, "2 makes every element but 0");
    }

    #[test]
    fn both_are_fields_and_two_generates_them() {
        is_a_field::<4, 0b1_0011>();
        is_a_field::<8, 0b1_0001_1101>();
        assert_eq!(Gf256 { 0: 0x80 } * Gf256::GENERATOR, Gf256 { 0: 0x1d });
        assert_eq!(Gf16 { 0: 8 } * Gf16::GENERATOR, Gf16 { 0: 3 });
        assert_eq!(Gf256 { 0: 7 } / Gf256::ZERO, Gf256::ZERO, "no panic");
    }
}
