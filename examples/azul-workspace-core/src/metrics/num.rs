//! A number that can be compared with `==` and `Eq`: a threshold in a panel or a rule, which the
//! saved workspace holds (and the workspace is compared as a whole). A value that is not finite
//! is never made: [`Num::new`] refuses it, and a saved file cannot hold one.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A finite number, kept to twelve significant digits. That is more than a reading of a server is
/// worth, and it is what a text file gives back exactly: the saved workspace holds the number and
/// is compared as a whole, so a number that came back one step off would be a change.
#[derive(Clone, Copy)]
pub struct Num(f64);

impl Num {
    /// The number, or `None` for NaN and the infinities.
    #[must_use]
    pub fn new(v: f64) -> Option<Num> {
        if !v.is_finite() {
            return None;
        }
        let kept = format!("{v:.11e}").parse::<f64>().unwrap_or(v);
        Some(Num(kept))
    }

    /// The number; a value that is not finite becomes 0.
    #[must_use]
    pub fn of(v: f64) -> Num {
        Num::new(v).unwrap_or(Num(0.0))
    }

    /// The value.
    #[must_use]
    pub fn get(self) -> f64 {
        self.0
    }
}

impl PartialEq for Num {
    fn eq(&self, other: &Num) -> bool {
        // -0.0 and 0.0 are the same threshold
        (self.0 + 0.0).to_bits() == (other.0 + 0.0).to_bits()
    }
}

impl Eq for Num {}

impl fmt::Debug for Num {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl Serialize for Num {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(self.0)
    }
}

impl<'de> Deserialize<'de> for Num {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Num, D::Error> {
        let v = f64::deserialize(deserializer)?;
        Num::new(v).ok_or_else(|| serde::de::Error::custom("a number that is not finite"))
    }
}
