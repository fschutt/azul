//! C9 and rule R18: a copy of a pointer has the bytes of the original. A version of a file is the hash
//! of its pointer's bytes, and a signed entry of the space's log lists that hash. So a program that does
//! not understand a field of a newer one keeps it, or the copy is a version that nobody signed for.

mod pointer_common;

use azlin_cbor::Value;
use azlin_content::pointer::{Decoded, PointerV2, UnknownFields};
use pointer_common::*;

fn read(bytes: &[u8]) -> Box<PointerV2> {
    match PointerV2::from_cbor(bytes, &OBJECT).expect("decodes") {
        Decoded::Current(p) => p,
        Decoded::Newer(v) => panic!("newer {v}"),
    }
}

fn written(p: &PointerV2) -> Vec<u8> {
    p.to_cbor().expect("writes").to_vec()
}

#[test]
fn c9_a_copy_preserves_unknown_fields() {
    // A pointer that a newer minor version wrote: field 40 is a text and field 50 a map. The bytes come
    // from the reference encoder, not from the writer under test.
    let mut newer = full();
    newer.unknown = UnknownFields::from_entries(vec![
        (
            40,
            Value::Text("a field this build has never heard of".to_string()),
        ),
        (
            50,
            Value::Map(
                azlin_cbor::Map::from_entries(vec![(Value::Uint(1), Value::Bytes(vec![1, 2, 3]))])
                    .expect("a map"),
            ),
        ),
    ])
    .expect("keys");
    let bytes = reference_encode(&newer);
    let q = read(&bytes);
    assert_eq!(q.unknown.len(), 2);
    // Written again byte for byte, also through a copy.
    assert_eq!(written(&q), bytes);
    let copy = q.duplicate();
    assert_eq!(written(&copy), bytes);
    assert!(copy == *q);
    // Why a copy must keep them: one that forgets them is another version.
    let mut forgetful = q.duplicate();
    forgetful.unknown = UnknownFields::none();
    assert_ne!(written(&forgetful), bytes);
}

#[test]
fn c9_a_copy_keeps_the_must_understand_list() {
    // Rule R18: a structure that is copied or written again keeps `crit`.
    let mut p = full();
    p.crit = vec![2, 7];
    let bytes = written(&p);
    assert_eq!(bytes, reference_encode(&p));
    let q = read(&bytes);
    assert_eq!(q.crit, vec![2, 7]);
    assert_eq!(written(&q), bytes);
    let copy = q.duplicate();
    assert_eq!(copy.crit, vec![2, 7]);
    assert_eq!(written(&copy), bytes);
    // A copy that wrote the structure without `crit` is another version.
    let mut dropped = q.duplicate();
    dropped.crit = Vec::new();
    assert_ne!(written(&dropped), bytes);
}
