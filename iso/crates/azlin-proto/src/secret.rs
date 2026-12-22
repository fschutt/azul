//! [`Secret`]: a token, a seed, a password or a key, held so that it never reaches a text sink by
//! accident (ARCH27 RF10, class K11: secrets reaching logs, errors and status documents).
//!
//! - `Debug` prints `<redacted>`, never the value, so a derived `Debug` of a struct that holds one
//!   (a config, a request) is safe to log. There is no `Display`: `format!("{}", s)` does not
//!   compile.
//! - It is not `Serialize`: a struct that holds one and must be written (the node's own node.toml,
//!   a request whose body is the secret) names the field with
//!   `#[serde(serialize_with = "azlin_proto::secret::exposed")]`, the explicit call. Any other
//!   serialization of such a struct (a status document, a JSON log line) does not compile.
//! - `Deserialize` is transparent: a file or a request reads it as the plain value.
//! - [`Secret::expose`] is the one way to read it, so every use of a secret is a grep away.
//! - The value is wiped when it is dropped (`zeroize`), and `==` compares in constant time.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use zeroize::Zeroize;

/// A secret value of type `T` (`String`, `Vec<u8>`, `[u8; 32]`). See the module documentation.
pub struct Secret<T: Zeroize>(T);

impl<T: Zeroize> Secret<T> {
    pub fn new(value: T) -> Secret<T> {
        Secret(value)
    }

    /// The value, for the one place that needs it (a MAC, a request header, a file the secret
    /// belongs in). Never pass it to a log, an error or a document.
    pub fn expose(&self) -> &T {
        &self.0
    }

    /// The value, to change in place (a key filled from the random source).
    pub fn expose_mut(&mut self) -> &mut T {
        &mut self.0
    }

    /// A copy of the value, for an API that takes it by value; the copy is the caller's to keep
    /// short-lived.
    pub fn expose_owned(&self) -> T
    where
        T: Clone,
    {
        self.0.clone()
    }
}

impl Secret<String> {
    /// Whether the secret is the empty string (an unset value in a config file).
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<T: Zeroize> Drop for Secret<T> {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl<T: Zeroize> From<T> for Secret<T> {
    fn from(value: T) -> Secret<T> {
        Secret(value)
    }
}

impl From<&str> for Secret<String> {
    fn from(value: &str) -> Secret<String> {
        Secret(value.to_string())
    }
}

impl<T: Zeroize + Clone> Clone for Secret<T> {
    fn clone(&self) -> Secret<T> {
        Secret(self.0.clone())
    }
}

impl<T: Zeroize + Default> Default for Secret<T> {
    fn default() -> Secret<T> {
        Secret(T::default())
    }
}

impl<T: Zeroize> std::fmt::Debug for Secret<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

/// In constant time: the time an unequal comparison takes says nothing of where it differs.
impl<T: Zeroize + AsRef<[u8]>> PartialEq for Secret<T> {
    fn eq(&self, other: &Secret<T>) -> bool {
        use subtle::ConstantTimeEq;
        let (a, b) = (self.0.as_ref(), other.0.as_ref());
        a.len() == b.len() && bool::from(a.ct_eq(b))
    }
}

impl<T: Zeroize + AsRef<[u8]>> Eq for Secret<T> {}

impl<'de, T: Zeroize + Deserialize<'de>> Deserialize<'de> for Secret<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Secret<T>, D::Error> {
        T::deserialize(d).map(Secret)
    }
}

/// A field that holds secrets and is written as their values: [`Secret`], an `Option`, a `Vec`
/// or a map of them. Only [`exposed`] uses it.
pub trait Expose {
    fn serialize_exposed<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error>;
}

impl<T: Zeroize + Serialize> Expose for Secret<T> {
    fn serialize_exposed<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(s)
    }
}

impl<V: Expose> Expose for Option<V> {
    fn serialize_exposed<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Some(v) => s.serialize_some(&Exposed(v)),
            None => s.serialize_none(),
        }
    }
}

impl<V: Expose> Expose for Vec<V> {
    fn serialize_exposed<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(self.iter().map(Exposed))
    }
}

impl<K: Serialize, V: Expose> Expose for std::collections::BTreeMap<K, V> {
    fn serialize_exposed<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_map(self.iter().map(|(k, v)| (k, Exposed(v))))
    }
}

/// A secret seen through [`Expose`], for serde.
struct Exposed<'a, V: ?Sized>(&'a V);

impl<V: Expose + ?Sized> Serialize for Exposed<'_, V> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize_exposed(s)
    }
}

/// `#[serde(serialize_with = "azlin_proto::secret::exposed")]`: the field's secrets are written as
/// their values. The explicit call a struct that holds a [`Secret`] needs to be serialized at all.
pub fn exposed<V: Expose + ?Sized, S: Serializer>(v: &V, s: S) -> Result<S::Ok, S::Error> {
    v.serialize_exposed(s)
}
