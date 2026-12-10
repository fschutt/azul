//! The digest of a direct call's two endpoint ids, which the safety words of version 2 are made
//! from (CRYPTO-43d). The ids are made-up hex strings.

use super::*;

const ADA: &str = "1f2e3d4c5b6a79881f2e3d4c5b6a79881f2e3d4c5b6a79881f2e3d4c5b6a7988";
const BEN: &str = "a0b1c2d3e4f5a6b7a0b1c2d3e4f5a6b7a0b1c2d3e4f5a6b7a0b1c2d3e4f5a6b7";
/// SHA-384 of `azmeet/v2/direct-call\n`, ADA, `\n`, BEN, `\n`: computed with Python's hashlib.
const ADA_BEN: &str = "8e0751985ca3bab5173594edb4cb5d5064ef01d357dd6d6d574243815e749655b8a45a5629f64fa53366f9548814f35d";

#[test]
fn the_digest_of_two_ids_is_the_sha384_of_the_label_and_both_ids() {
    assert_eq!(hex(&direct_call_digest(ADA, BEN)), ADA_BEN);
    assert_eq!(direct_call_digest(ADA, BEN).len(), 48);
}

#[test]
fn both_sides_get_the_same_digest_whoever_called_and_in_any_case() {
    assert_eq!(direct_call_digest(ADA, BEN), direct_call_digest(BEN, ADA));
    assert_eq!(direct_call_digest(&ADA.to_uppercase(), BEN), direct_call_digest(ADA, BEN));
    assert_eq!(direct_call_digest(ADA, &BEN.to_uppercase()), direct_call_digest(ADA, BEN));
}

#[test]
fn another_id_gives_another_digest() {
    assert_ne!(direct_call_digest(ADA, BEN), direct_call_digest(ADA, &BEN.replace('a', "b")));
    assert_ne!(direct_call_digest(ADA, BEN), direct_call_digest(ADA, ADA));
    assert_ne!(direct_call_digest(ADA, BEN), direct_call_digest(BEN, BEN));
}
