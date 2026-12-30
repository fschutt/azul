//! The small values that both sides exchange. In JSON, bytes are written as hexadecimal digits.

use std::fmt;

use azul_crypto::{
    error::RngError,
    hash::sha384,
    rng::Rng,
    vectors::{decode_hex, encode_hex},
};
use serde::{de::Error as _, Deserialize, Deserializer, Serialize, Serializer};

macro_rules! fixed_bytes {
    ($(#[$doc:meta])* $name:ident, $size:literal) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        pub struct $name(pub [u8; $size]);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&encode_hex(&self.0))
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({self})", stringify!($name))
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
                to.collect_str(self)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(from: D) -> Result<$name, D::Error> {
                let text = String::deserialize(from)?;
                let read = decode_hex(&text).and_then(|found| <[u8; $size]>::try_from(found).ok());
                read.map($name).ok_or_else(|| D::Error::custom(concat!(stringify!($name), " with another length or other letters")))
            }
        }
    };
}

fixed_bytes!(
    /// Which machine an order is for: random bytes that the program on the machine drew when it was claimed. The name or the address of a server
    /// would not do, because both stay the same when the server is set up again.
    ServerId,
    32
);

fixed_bytes!(
    /// The SHA-384 of a file.
    Digest,
    48
);

/// The version of a program, for example `1.4.2`. A later one is greater.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Release([u32; 3]);

impl Release {
    /// Reads three numbers with dots between them, as `CARGO_PKG_VERSION` has them. Anything else is `None`, and in a constant it does not compile.
    #[must_use]
    pub const fn read(text: &str) -> Option<Release> {
        let bytes = text.as_bytes();
        let mut parts = [0_u32; 3];
        let (mut part, mut digits, mut at) = (0, 0, 0);
        while at < bytes.len() {
            match bytes[at] {
                // nine digits always fit into 32 bits
                digit @ b'0'..=b'9' if digits < 9 => {
                    parts[part] = parts[part] * 10 + (digit - b'0') as u32;
                    digits += 1;
                }
                b'.' if digits > 0 && part < 2 => {
                    part += 1;
                    digits = 0;
                }
                _ => return None,
            }
            at += 1;
        }
        if part == 2 && digits > 0 { Some(Release(parts)) } else { None }
    }
}

impl fmt::Display for Release {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [first, second, third] = self.0;
        write!(f, "{first}.{second}.{third}")
    }
}

impl fmt::Debug for Release {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Release({self})")
    }
}

impl Serialize for Release {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Release {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Release, D::Error> {
        Release::read(&String::deserialize(from)?).ok_or_else(|| D::Error::custom("a version is three numbers with dots between them"))
    }
}

impl ServerId {
    /// # Errors
    ///
    /// The system gives no random bytes.
    pub fn draw(rng: &mut dyn Rng) -> Result<ServerId, RngError> {
        let mut bytes = [0; 32];
        rng.fill(&mut bytes)?;
        Ok(ServerId(bytes))
    }
}

impl Digest {
    #[must_use]
    pub fn of(bytes: &[u8]) -> Digest {
        Digest(sha384(bytes))
    }
}

/// Bytes of any length, for example a public key.
#[derive(Clone, PartialEq, Eq)]
pub struct HexBytes(pub Vec<u8>);

impl fmt::Debug for HexBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HexBytes({} bytes)", self.0.len())
    }
}

impl Serialize for HexBytes {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&encode_hex(&self.0))
    }
}

impl<'de> Deserialize<'de> for HexBytes {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<HexBytes, D::Error> {
        let text = String::deserialize(from)?;
        decode_hex(&text).map(HexBytes).ok_or_else(|| D::Error::custom("not hexadecimal"))
    }
}

/// The place of an order in the row of all orders to one machine. The first order has the number 1.
///
/// It is a counter and no time: the clocks of two computers differ, and an order from a computer whose clock is ahead by a year would shut out all
/// others for that year. A machine has one counter for all keys. So an order that somebody signed before their key was taken out stays used up when the
/// key is let in again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Number(u64);

impl Number {
    /// Before the first order.
    pub const NONE: Number = Number(0);
    /// How far above the last one a number may be. A computer counts on by one for each order, also for those that never arrive.
    pub const AHEAD_MOST: u64 = 1 << 20;

    #[must_use]
    pub const fn new(number: u64) -> Number {
        Number(number)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    /// Whether an app that counts can have come from `last` to this one.
    #[must_use]
    pub const fn is_near(self, last: Number) -> bool {
        self.0 <= last.0.saturating_add(Number::AHEAD_MOST)
    }

    /// The highest one from which an app that counts still comes to a number that a machine with this last one takes.
    #[must_use]
    pub const fn furthest(self) -> Number {
        Number(self.0.saturating_add(Number::AHEAD_MOST - 1))
    }

    /// The one after this. `None` at the end of all numbers, which only a machine that lies about its last number can reach.
    #[must_use]
    pub const fn next(self) -> Option<Number> {
        match self.0.checked_add(1) {
            Some(number) => Some(Number(number)),
            None => None,
        }
    }
}

impl fmt::Display for Number {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}
