//! ARCH27 RF10 (class K11): a [`Secret`] never reaches a text sink by accident.

use serde::{Deserialize, Serialize};

use crate::secret::Secret;

/// Fails to compile when `$t` implements `$trait` (the `assert_not_impl_any` construction: with
/// the impl, the `_` below has two candidates and cannot be inferred).
macro_rules! assert_not_impl {
    ($t:ty, $trait:path) => {
        const _: fn() = || {
            trait AmbiguousIfImpl<A> {
                fn some_item() {}
            }
            impl<T: ?Sized> AmbiguousIfImpl<()> for T {}
            #[allow(dead_code)]
            struct Invalid;
            impl<T: ?Sized + $trait> AmbiguousIfImpl<Invalid> for T {}
            let _ = <$t as AmbiguousIfImpl<_>>::some_item;
        };
    };
}

// No `{}` of a secret, and no serializing one without `secret::exposed`.
assert_not_impl!(Secret<String>, std::fmt::Display);
assert_not_impl!(Secret<String>, serde::Serialize);
assert_not_impl!(Secret<[u8; 32]>, std::fmt::Display);
assert_not_impl!(Secret<[u8; 32]>, serde::Serialize);

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct Holder {
    name: String,
    token: Secret<String>,
    #[serde(default)]
    password: Option<Secret<String>>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Written {
    name: String,
    #[serde(serialize_with = "crate::secret::exposed")]
    token: Secret<String>,
    #[serde(
        default,
        serialize_with = "crate::secret::exposed",
        skip_serializing_if = "Option::is_none"
    )]
    password: Option<Secret<String>>,
    #[serde(default, serialize_with = "crate::secret::exposed")]
    keys: Vec<Secret<String>>,
}

const TOKEN: &str = "eyJhbGciOiJFZERTQSJ9.s3cr3t-never-in-a-log";
const PASSWORD: &str = "hunter2-never-in-a-log";

/// The derived `Debug` of a struct that holds secrets shows the struct and none of its secrets:
/// what reaches a log through `{:?}` (`tracing`, `dbg!`, an error's `Debug`).
#[test]
fn k11_debug_of_a_struct_holding_secrets_shows_none_of_them() {
    let h: Holder = serde_json::from_str(&format!(
        "{{\"name\":\"n1\",\"token\":\"{TOKEN}\",\"password\":\"{PASSWORD}\"}}"
    ))
    .unwrap();
    // the values are there (deserialized transparently) ...
    assert_eq!(h.token.expose(), TOKEN);
    assert_eq!(
        h.password.as_ref().map(|p| p.expose().as_str()),
        Some(PASSWORD)
    );
    // ... and no Debug shows them
    for shown in [
        format!("{h:?}"),
        format!("{h:#?}"),
        format!("{:?}", h.token),
    ] {
        assert!(!shown.contains(TOKEN), "{shown}");
        assert!(!shown.contains("s3cr3t"), "{shown}");
        assert!(!shown.contains(PASSWORD), "{shown}");
        assert!(shown.contains("<redacted>"), "{shown}");
    }
    assert!(
        format!("{h:?}").contains("n1"),
        "the rest of the struct shows"
    );
}

/// Serializing needs the explicit `secret::exposed`, and with it the value is written as it was
/// read: a node.toml or a request body round-trips.
#[test]
fn k11_a_secret_is_written_only_through_exposed_and_round_trips() {
    let w = Written {
        name: "n1".into(),
        token: Secret::from(TOKEN),
        password: Some(PASSWORD.into()),
        keys: vec!["k1".into(), "k2".into()],
    };
    let json = serde_json::to_string(&w).unwrap();
    assert!(json.contains(TOKEN), "{json}");
    assert!(json.contains(PASSWORD), "{json}");
    let back: Written = serde_json::from_str(&json).unwrap();
    assert_eq!(back.token, w.token);
    assert_eq!(back.password, w.password);
    assert_eq!(back.keys, w.keys);
    let toml = toml::to_string(&w).unwrap();
    let back: Written = toml::from_str(&toml).unwrap();
    assert_eq!(back.token.expose(), TOKEN);
    let none = Written {
        password: None,
        ..back
    };
    assert!(!serde_json::to_string(&none).unwrap().contains("password"));
}

/// Equality is on the value (in constant time) and a clone is equal; an unequal length or byte is
/// unequal.
#[test]
fn k11_secrets_compare_by_value() {
    let a = Secret::from("abc");
    assert_eq!(a, a.clone());
    assert_ne!(a, Secret::from("abd"));
    assert_ne!(a, Secret::from("abcd"));
    assert_ne!(a, Secret::from(""));
    assert!(Secret::<String>::default().is_empty());
    let k = Secret::new([7u8; 32]);
    assert_eq!(k, Secret::new([7u8; 32]));
    assert_ne!(k, Secret::new([8u8; 32]));
    assert_eq!(format!("{k:?}"), "<redacted>");
}
