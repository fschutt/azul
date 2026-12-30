//! The room that the custom properties of one element have together.

use alloc::{format, string::String, vec::Vec};

use super::{CustomPropertyMap, MAX_SUBSTITUTED_LEN};
use crate::limits::ContentLimits;

/// `--b0: var(--a)`, `--b1: var(--a)`, ...: 20 letters each, and each as long as `--a`. A sheet of
/// 1 MB would have taken 3 GB for every element.
///
/// Mutation: only the length of a single value looked at.
#[test]
fn many_copies_of_a_long_value_do_not_add_up_without_end() {
    let room = ContentLimits::standard().css_variable_bytes;
    let long = "x".repeat(MAX_SUBSTITUTED_LEN);
    let names: Vec<String> = (0..1_000).map(|i| format!("b{i:03}")).collect();
    let mut own = Vec::from([("a", long.as_str()), ("z", "short")]);
    own.extend(names.iter().map(|name| (name.as_str(), "var(--a)")));
    let map = CustomPropertyMap::cascade(&CustomPropertyMap::new(), &own);
    let bytes: usize = map.iter().map(|(_, value)| value.len()).sum();
    assert!(bytes <= room, "{bytes}");
    assert_eq!(map.get("b000"), Some(long.as_str()), "the first ones stand");
    assert_eq!(map.get("b999"), None);
    // The room was a whole number of long values and is full; what an element inherits is not
    // counted again.
    let child = CustomPropertyMap::cascade(&map, &[("z", "short"), ("y", "var(--a)")]);
    assert_eq!(child.get("z"), Some("short"));
    assert_eq!(child.get("y"), Some(long.as_str()));
}
