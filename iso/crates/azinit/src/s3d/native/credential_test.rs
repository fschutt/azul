//! The keys in node.toml. What a credential has to be is in session_test.rs.

use super::super::test_bed::{Authority, NOW};
use super::*;

fn anchor(bytes: Vec<u8>) -> KeyAnchor {
    KeyAnchor {
        key: AnchorKey::new(bytes).unwrap(),
        from: UnixSecs::new(NOW as i64),
        until: None,
    }
}

/// RED when a key that is none is left out: the node then starts, refuses everybody, and nothing says why.
#[test]
fn a_key_that_is_none_is_named() {
    let good = Authority::new().anchors();
    assert!(Judge::new(&good).is_ok());
    let key = good.identity[0].key.as_bytes().to_vec();
    let cut = key[..key.len() - 1].to_vec();
    let anchors = AnchorsToml {
        payments: vec![anchor(key), anchor(cut)],
        ..good
    };
    let why = Judge::new(&anchors).unwrap_err();
    let NoAnchors::Key { list, number, .. } = &why else {
        panic!("{why}");
    };
    assert_eq!((*list, *number), ("payments", 2));
    let said = why.to_string();
    assert!(said.contains("key 2 of `payments`"), "{said}");
}
