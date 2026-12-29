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
/// It is a counter and no time: the clocks of two computers of the owner differ, and an order from a computer whose clock is ahead by a year would
/// shut out all others for that year.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Number(u64);

impl Number {
    /// Before the first order.
    pub const NONE: Number = Number(0);

    #[must_use]
    pub const fn new(number: u64) -> Number {
        Number(number)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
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
